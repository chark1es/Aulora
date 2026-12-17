use super::*;
use aulora_sync::{Live, Update};
use std::time::Duration;

pub(crate) struct Connection {
    client: Live,
    keys: Vec<(String, String)>,
    frame: usize,
    diagnostic: bool,
}

impl Connection {
    pub(crate) fn open(cx: &mut Context<Shell>) -> Option<Self> {
        let client = Live::open()?;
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
        Some(Self {
            client,
            keys: vec![],
            frame: 0,
            diagnostic,
        })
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
    pub(super) fn send_design(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let field = self.editor(tab).clone();
        let input = field.read(cx);
        if input.marked_range.is_some() || input.content.trim().is_empty() {
            return;
        }
        if self
            .live
            .as_ref()
            .is_some_and(|l| l.client.submit(input.content.to_string()))
        {
            field.update(cx, |f, cx| f.restore("".into(), cx));
        } else {
            self.announce("Message could not be queued", cx);
        }
    }

    fn poll_live(&mut self, cx: &mut Context<Self>) {
        trace::poll_live();
        while let Some(update) = self.live.as_mut().and_then(|l| l.client.next_update()) {
            match update {
                Update::Reset(rows) => {
                    self.clear_live(cx);
                    for row in rows {
                        self.insert_live(row, cx)
                    }
                }
                Update::Insert(row) => self.insert_live(row, cx),
                Update::Failed => {
                    self.announce("Message rejected. Check the session or operation ID.", cx)
                }
                Update::Denied => {
                    self.clear_live(cx);
                    self.announce("Access denied", cx);
                }
            }
        }
    }

    fn clear_live(&mut self, cx: &mut Context<Self>) {
        self.live.as_mut().unwrap().keys.clear();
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
        if live.keys.contains(&key) {
            return;
        }
        let index = self.messages.len();
        if live.client.measure {
            eprintln!("insert,{},{index},{}", key.1, row.seq)
        }
        live.keys.push(key);
        let msg = Message {
            id: index + 2000,
            author,
            time: "Live ".into(),
            body: row.body.into(),
            attachment: false,
            reactions: false,
        };
        for (&tab, view) in &mut self.views.timelines {
            view.insert(tab, index, &msg, cx);
            view.list.scroll_to_end();
        }
        self.messages.push(msg);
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
