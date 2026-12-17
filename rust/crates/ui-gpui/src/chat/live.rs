use super::*;
use aulora_sync::{Live, State, Update};
use std::{collections::HashMap, time::Duration};

mod delivery;
#[cfg(test)]
mod tests;
pub(super) use delivery::Link;

pub(crate) struct Connection {
    client: Live,
    keys: Vec<(String, String)>,
    frame: usize,
    diagnostic: bool,
    link: Link,
    pending: HashMap<String, (usize, State)>,
    saving: Option<delivery::Saving>,
    uncertain: bool,
    stalled: bool,
}

impl Connection {
    pub(crate) fn open(cx: &mut Context<Shell>) -> Option<Self> {
        Live::open().map(|client| Self::start(client, cx))
    }
    fn start(client: Live, cx: &mut Context<Shell>) -> Self {
        let diagnostic = client.measure && std::env::var_os("M0B_XVFB").is_some();
        #[cfg(target_os = "linux")]
        if diagnostic {
            std::thread::spawn(read_screen);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if this.update(cx, |this, cx| this.poll_live(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            client,
            keys: vec![],
            frame: 0,
            diagnostic,
            link: Link::Connecting,
            pending: HashMap::new(),
            saving: None,
            uncertain: false,
            stalled: false,
        }
    }
    fn draft(&self, id: &str, index: usize) -> Option<State> {
        let &(row, state) = self.pending.get(id)?;
        (row == index).then_some(state)
    }
    pub(crate) fn frame(&mut self, w: &mut Window) -> Option<Div> {
        if !self.client.measure {
            return None;
        }
        self.frame += 1;
        if !self.diagnostic {
            trace::live_frame(w, self.frame - 1);
            return None;
        }
        // Xvfb has no compositor feedback. Encode this frame in the same swap
        // as the rows, then sample the visible root pixels independently.
        let bits = 0xa50000 | self.frame;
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
                })),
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
    fn poll_live(&mut self, cx: &mut Context<Self>) {
        trace::poll_live();
        while let Some(update) = self.live.as_mut().and_then(|l| l.client.next_update()) {
            match update {
                Update::Saved(row, old) => self.saved(row, old, cx),
                Update::SaveUncertain => {
                    self.live.as_mut().unwrap().uncertain = true;
                    self.announce(delivery::RETRYING_SAVE, cx);
                    self.feedback.toast = None; // The composer already shows this status.
                }
                Update::SaveFailed => self.save_failed(cx),
                Update::Reset(rows) => self.reset_live(rows, cx),
                Update::Insert(row) => self.insert_live(row, cx),
                Update::Status(id, state) => self.status_live(&id, Some(state), cx),
                Update::Acknowledged(id) => self.status_live(&id, None, cx),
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
                    self.live.as_mut().unwrap().stalled = false;
                    self.set_link(if online { Link::Online } else { Link::Offline }, cx)
                }
            }
        }
    }

    fn storage_stalled(&mut self, stalled: bool, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        live.stalled = stalled;
        if !stalled && !live.uncertain && self.feedback.announcement == delivery::RETRYING_SAVE {
            self.feedback.announcement = "";
        }
        let pending: Vec<_> = live.pending.values().map(|&(index, _)| index).collect();
        for index in pending {
            self.relabel(index);
        }
        if stalled {
            self.announce(delivery::RETRYING_SAVE, cx);
            self.feedback.toast = None;
        }
        cx.notify();
    }
    fn reset_live(&mut self, rows: Vec<aulora_sync::Row>, cx: &mut Context<Self>) {
        // Rebuild the tail while retaining each local draft and its recovery state.
        let waiting = self.pending_rows();
        self.clear_live(cx);
        for row in rows {
            self.insert_live(row, cx);
        }
        for (row, state) in waiting {
            let id = row.id.clone();
            self.insert_live(row, cx);
            self.status_live(&id, Some(state), cx);
        }
    }

    fn clear_live(&mut self, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        live.keys.clear();
        live.pending.clear();

        self.messages.clear();
        for (&tab, view) in &mut self.views.timelines {
            *view = Timeline::new(tab, &[], cx);
        }
        cx.notify();
    }

    fn insert_live(&mut self, row: aulora_sync::Row, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let author = usize::from(row.author == "theo");
        let key = (row.author, row.id);
        // A conflict can put a different body under the same author and ID.
        // Keep the rejected draft distinct from that historical message.
        if let Some(index) = live
            .keys
            .iter()
            .zip(&self.messages)
            .position(|(k, msg)| *k == key && msg.body.as_ref() == row.body)
        {
            // The confirmed copy replaces the optimistic row in place.
            if row.seq > 0 && live.draft(&key.1, index).is_some() {
                live.pending.remove(&key.1);
                self.relabel(index);
                cx.notify();
            }
            return;
        }
        let index = self.messages.len();
        if row.seq == 0 && key.0 == live.client.author {
            live.pending.insert(key.1.clone(), (index, State::Queued));
        }
        if live.client.measure {
            eprintln!("insert,{},{index},{}", key.1, row.seq)
        }
        live.keys.push(key);
        let msg = Message {
            id: index + 2000,
            author,
            // M0b rows carry no timestamp, so the gutter stays empty.
            time: "".into(),
            body: row.body.into(),
            attachment: false,
            reactions: false,
        };
        for (&tab, view) in &mut self.views.timelines {
            view.insert(tab, index, &msg, cx);
            view.list.scroll_to_end();
        }
        self.messages.push(msg);
        self.relabel(index);
        cx.notify();
    }

    pub(super) fn visible_marker(&self, i: usize) -> Option<impl IntoElement + use<>> {
        let live = self.live.as_ref().filter(|l| l.client.measure)?;
        let frame = live.frame - usize::from(!live.diagnostic);
        let id = live.keys.get(i.checked_sub(2000)?)?.1.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    if w.content_mask().bounds.intersects(&bounds) {
                        eprintln!("visible,1,1,{frame},{id}");
                    }
                },
            )
            .absolute()
            .size_full(),
        )
    }
}
