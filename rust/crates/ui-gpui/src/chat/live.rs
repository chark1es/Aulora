use super::*;
use aulora_sync::{Live, State, Update};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

mod arrivals;
mod delivery;
mod jump;
mod mark;
mod reading;
mod reconcile;
#[cfg(target_os = "linux")]
mod scheduler;
mod status;
#[cfg(test)]
mod tests;
pub(super) use delivery::Link;
pub(crate) use mark::CANNOT_MARK;

/// How many updates one turn applies. Each turn leads to at most one frame, so
/// messages that arrive together are drawn together, and a long backlog can't
/// keep the window from drawing. The queue holds 128, and the worker waits for
/// room in it, so what doesn't fit into a turn is late and never lost.
pub(super) const BATCH: usize = 64;

pub(crate) struct Connection {
    client: Live,
    entries: Vec<reconcile::Entry>,
    /// Operation IDs this device saved, including retries and drafts the
    /// journal restored. Their Ack and echo never advance the read watermark.
    ours_from_this_device: HashSet<String>,
    /// Every operation ID in `entries`, and perhaps some no longer there, so
    /// that a new one needs no search through the whole conversation.
    known: HashSet<String>,
    next_id: usize,
    head: Option<i64>,
    reads: HashMap<drafts::DraftKey, reading::Reading>,
    collapsed: bool,
    // OS window focus. Messages count as read only while it is held.
    active: bool,
    /// The last frame drew the conversation while it could be read.
    drawn_active: bool,
    frame: usize,
    diagnostic: bool,
    link: Link,
    saving: Option<delivery::Saving>,
    uncertain: bool,
    stalled: bool,
    blocked: bool,
    stall_epoch: u64,
    arrivals: status::Batch,
    /// The row an Alt+press landed on, until the button is released.
    alt_press: Option<(Tab, usize)>,
}

impl Connection {
    pub(crate) fn open(cx: &mut Context<Shell>) -> Option<Self> {
        Live::open().map(|client| Self::start(client, cx))
    }
    fn start(client: Live, cx: &mut Context<Shell>) -> Self {
        let diagnostic = client.measure && std::env::var_os("M0B_XVFB").is_some();
        if client.measure && std::env::var_os("M0B_START").is_none() {
            #[cfg(target_os = "linux")]
            scheduler::start();
            #[cfg(not(target_os = "linux"))]
            eprintln!("scheduler-unavailable,{}", std::env::consts::OS);
        }
        #[cfg(target_os = "linux")]
        if diagnostic {
            std::thread::spawn(read_screen);
        }
        // Ahead of other work on this thread, because a message that waits
        // here is a message the reader doesn't see (BACKLOG, receiver
        // rendering).
        let shell = cx.weak_entity();
        cx.spawn_with_priority(Priority::High, async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if shell.update(cx, |this, cx| this.poll_live(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            client,
            entries: vec![],
            ours_from_this_device: HashSet::new(),
            known: HashSet::new(),
            next_id: 2000,
            head: None,
            reads: HashMap::new(),
            collapsed: false,
            active: true,
            drawn_active: false,
            frame: 0,
            diagnostic,
            link: Link::Connecting,
            saving: None,
            uncertain: false,
            stalled: false,
            blocked: false,
            stall_epoch: 0,
            arrivals: Default::default(),
            alt_press: None,
        }
    }
    /// OS window focus, which reading and announcements require. The Xvfb
    /// diagnostic has no window manager to grant focus, and it models a
    /// reader watching the stream, so it always counts as focused.
    fn focused(&self, w: &Window) -> bool {
        self.diagnostic || w.is_window_active()
    }

    pub(crate) fn frame(&mut self, w: &mut Window) -> Option<Div> {
        if !self.client.measure {
            return None;
        }
        self.frame += 1;
        if self.frame == 1 {
            let size = w.viewport_size();
            eprintln!("viewport,{},{}", size.width.as_f32(), size.height.as_f32());
        }
        if !self.diagnostic {
            trace::live_frame(w, self.frame - 1);
            return None;
        }
        // Xvfb has no compositor feedback. Encode this frame in the same swap
        // as the rows, then sample the visible root pixels independently.
        let frame = self.frame;
        let bits = 0xa50000 | frame;
        Some(
            row()
                .absolute()
                .left(px(32.))
                .top(px(32.))
                .children((0..24).map(|n| {
                    div().size(px(4.)).bg(if bits & (1 << n) == 0 {
                        black()
                    } else {
                        white()
                    })
                }))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, _, _| eprintln!("paint,{frame},{}", aulora_sync::now()),
                    )
                    .absolute()
                    .size(px(1.)),
                ),
        )
    }
}

#[cfg(target_os = "linux")]
fn read_screen() {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ConnectionExt, ImageFormat},
    };
    let (display, index) = x11rb::connect(None).unwrap();
    let root = display.setup().roots[index].root;
    let mut last = 0;
    loop {
        std::thread::sleep(Duration::from_millis(4));
        let image = display
            .get_image(ImageFormat::Z_PIXMAP, root, 32, 34, 96, 1, u32::MAX)
            .unwrap()
            .reply()
            .unwrap();
        let time = aulora_sync::now();
        let mut bits = 0;
        for n in 0..24 {
            if image.data[16 * n + 8] > 128 {
                bits |= 1 << n
            }
        }
        if bits >> 16 == 0xa5 && bits != last {
            last = bits;
            eprintln!("screen,1,1,{},{time}", bits & 65535);
        }
    }
}

impl Shell {
    /// The connection, for a diagnostics report.
    pub(crate) fn sync_state(&self) -> String {
        let Some(live) = &self.live else {
            return "sample data, not connected".into();
        };
        format!(
            "{:?}, {} messages loaded, {} waiting, storage {}",
            live.link,
            live.entries.len(),
            live.waiting().count(),
            if live.stalled { "stalled" } else { "ready" },
        )
    }

    fn poll_live(&mut self, cx: &mut Context<Self>) {
        trace::poll_live();
        self.read_tail(cx);
        for _ in 0..BATCH {
            let Some(update) = self.live.as_mut().and_then(|l| l.client.next_update()) else {
                break;
            };
            match update {
                Update::Saved(row, old) => self.saved(row, old, cx),
                Update::SaveUncertain => {
                    self.live.as_mut().unwrap().uncertain = true;
                    self.announce(delivery::RETRYING_SAVE, cx);
                    self.feedback.toast = None; // The composer already shows this status.
                }
                Update::SaveFailed => self.save_failed(cx),
                Update::Reset(rows) => self.reset_live(rows, cx),
                Update::Insert(row) => self.arrival(row, cx),
                Update::Status(id, state) => self.status_live(&id, state, cx),
                Update::Acknowledged(id, seq) => self.acknowledge(&id, seq, cx),
                Update::SignInRequired => self.set_link(Link::SignInRequired, cx),
                Update::Denied | Update::PurgeFailed => {
                    self.live.as_mut().unwrap().saving = None;
                    self.purge_design(cx);
                    self.clear_live(cx);
                    let link = if matches!(update, Update::PurgeFailed) {
                        Link::PurgeFailed
                    } else {
                        Link::Denied
                    };
                    self.set_link(link, cx);
                }
                Update::StorageStalled(stalled) => self.storage_stalled(stalled, cx),
                Update::Online(online) => {
                    self.set_link(if online { Link::Online } else { Link::Offline }, cx)
                }
            }
        }
    }

    fn storage_stalled(&mut self, stalled: bool, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        if live.stalled == stalled {
            return;
        }
        live.stalled = stalled;
        live.blocked = false;
        live.stall_epoch += 1;
        let epoch = live.stall_epoch;
        let level = if stalled {
            diagnostics::Level::Warning
        } else {
            diagnostics::Level::Info
        };
        let state = if stalled { "stalled" } else { "recovered" };
        diagnostics::record(level, "storage", state);
        let pending: Vec<_> = live
            .waiting()
            .filter_map(|(index, state)| (state != State::Failed).then_some(index))
            .collect();
        for &index in &pending {
            self.relabel(index);
        }
        if stalled {
            self.announce(delivery::STORAGE_STALLED, cx);
            self.feedback.toast = None;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(10))
                    .await;
                let _ = this.update(cx, |s, cx| s.escalate_storage(epoch, cx));
            })
            .detach();
        } else if !pending.is_empty() {
            self.announce(delivery::STORAGE_RECOVERED, cx);
        }
        cx.notify();
    }

    fn escalate_storage(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.link == Link::Online && live.stalled && live.stall_epoch == epoch {
            live.blocked = true;
            self.announce(delivery::STORAGE_BLOCKED, cx);
            self.feedback.toast = None;
            cx.notify();
        }
    }

    fn clear_live(&mut self, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        live.entries.clear();
        live.ours_from_this_device.clear();
        live.known.clear();
        live.head = None;
        live.reads.clear();
        live.arrivals = Default::default();
        live.alt_press = None;

        self.messages.clear();
        for (&tab, view) in &mut self.views.timelines {
            let mut fresh = Timeline::new(tab, view.server, &[], &[], cx);
            // The control keeps its focus handle, and removed rows keep
            // theirs until the next frame moves focus to the composer.
            fresh.latest = view.latest.clone();
            fresh.retired = std::mem::take(&mut view.retired);
            fresh
                .retired
                .extend(view.rows.drain(..).map(|row| row.focus));
            *view = fresh;
        }
        cx.notify();
    }

    /// Placed over a message body. Unread rows record a read when enough of
    /// the body paints in a displayed view of a focused window. Diagnostic
    /// builds also log every intersecting paint for the M0b presentation join.
    pub(super) fn visible_marker(
        &self,
        tab: Tab,
        index: usize,
    ) -> Option<impl IntoElement + use<>> {
        let live = self.live.as_ref()?;
        let entry = live.entries.get(index)?;
        let seq = entry.seq;
        let paint = self.reading()?.watch(seq);
        if !live.client.measure && paint.is_none() {
            return None;
        }
        let reads = live.active && self.showing_design(tab);
        let frame = live.frame.saturating_sub(usize::from(!live.diagnostic));
        let id = live.client.measure.then(|| entry.id.clone());
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    let mask = w.content_mask().bounds;
                    #[cfg(test)]
                    tests::BODIES.with_borrow_mut(|b| b.insert(seq, (bounds, mask)));
                    if mask.intersects(&bounds) {
                        if let Some(paint) = paint.filter(|_| reads && seen(bounds, mask)) {
                            paint.borrow_mut().insert(seq);
                        }
                        if let Some(id) = id {
                            eprintln!("visible,1,1,{frame},{id}");
                        }
                    }
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

/// Enough of a message body is on screen to count as read: the whole body
/// or half the viewport, whichever is less. The rule is the same at both
/// edges, so a sliver of a body's top or bottom is not read, nor is the
/// first line of a tall message. A tall message is read once it fills half
/// the viewport.
fn seen(body: Bounds<Pixels>, mask: Bounds<Pixels>) -> bool {
    let shown = body.bottom().min(mask.bottom()) - body.top().max(mask.top());
    let share = body.size.height.min(mask.size.height * 0.5);
    shown > px(0.) && shown >= share
}
