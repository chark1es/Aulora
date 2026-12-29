//! A person's own picture behind them in calls. It is kept on this computer only, beside the
//! other choices for calls, with the limits that 1.x and the browser have.
use super::{Calling, page::CallsView};
use aulora_local_files::picture;
use aulora_media::{
    settings::{BackgroundEffect, BlurStrength},
    video::{I420Frame, covers::OWN},
};
use aulora_ui_gpui::diagnostics::{Level, record};
use gpui::{Context, PathPromptOptions};
use std::{
    fs::{self, File},
    io::{self, Write as _},
    path::{Path, PathBuf},
};

/// Its longest side.
const SIDE: u32 = 1_280;
/// In a browser it is a text of at most 1.2 million letters, four for three bytes.
const LARGEST: usize = 900_000;

const UNREADABLE: &str = "This picture can’t be read. Choose a PNG, JPEG, GIF or WebP.";
const DETAILED: &str = "That picture is too detailed. Choose another one.";
const NO_ROOM: &str = "The picture can’t be kept on this computer.";

fn frame(bytes: &[u8]) -> Option<I420Frame> {
    let (width, height, rgb) = picture::pixels(bytes)?;
    let mut frame = I420Frame::default();
    frame
        .read_rgb(width, height, &rgb, 3, [0, 1, 2])
        .then_some(frame)
}

/// A full disk leaves the one before.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let beside = file.with_extension("new");
    let mut new = File::create(&beside)?;
    new.write_all(bytes)?;
    new.sync_all()?;
    drop(new);
    fs::rename(&beside, file)
}

/// Keeps what is needed of a chosen picture.
fn take(chosen: &Path, file: &Path) -> Result<I420Frame, &'static str> {
    let bytes = picture::redrawn(chosen, SIDE).ok_or(UNREADABLE)?;
    if bytes.len() > LARGEST {
        return Err(DETAILED);
    }
    let frame = frame(&bytes).ok_or(UNREADABLE)?;
    write(file, &bytes).map_err(|error| {
        record(Level::Warning, "calls", format!("own picture: {error}"));
        NO_ROOM
    })?;
    Ok(frame)
}

impl Calling {
    fn cover_file(&self) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        Some(file.with_file_name("calls-background.jpg"))
    }

    pub(super) fn has_cover(&self) -> bool {
        self.cover.is_there()
    }

    pub(super) fn cover_problem(&self) -> Option<&'static str> {
        self.cover_problem
    }

    /// Reads the one from an earlier run. Until then, and if it is gone, the room is blurred.
    pub(super) fn load_cover(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.cover_file() else {
            return;
        };
        let read = cx
            .background_executor()
            .spawn(async move { frame(&fs::read(file).ok()?) });
        cx.spawn(async move |this, cx| {
            let Some(found) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                // Somebody can have been quicker.
                if !this.cover.is_there() {
                    this.cover.set(Some(found));
                    this.apply(this.settings(cx).clone(), cx);
                }
            });
        })
        .detach();
    }

    /// Puts this picture behind the person.
    fn take_cover(&mut self, chosen: PathBuf, cx: &mut Context<Self>) {
        self.cover_problem = None;
        let Some(file) = self.cover_file() else {
            self.cover_problem = Some(NO_ROOM);
            cx.notify();
            return;
        };
        let taken = cx
            .background_executor()
            .spawn(async move { take(&chosen, &file) });
        cx.spawn(async move |this, cx| {
            let taken = taken.await;
            let _ = this.update(cx, |this, cx| match taken {
                Ok(frame) => {
                    this.cover.set(Some(frame));
                    this.set(
                        |all| {
                            all.background_effect = BackgroundEffect::Image;
                            all.background_image = OWN.into();
                            all.background_shown = false;
                        },
                        cx,
                    );
                }
                Err(why) => {
                    this.cover_problem = Some(why);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Forgets it. If it was behind the person, their room is blurred, and never shown.
    pub(super) fn forget_cover(&mut self, cx: &mut Context<Self>) {
        self.cover_problem = None;
        if let Some(file) = self.cover_file()
            && let Err(error) = fs::remove_file(file)
            && error.kind() != io::ErrorKind::NotFound
        {
            record(Level::Warning, "calls", format!("own picture: {error}"));
            self.cover_problem = Some("The picture can’t be removed from this computer.");
            cx.notify();
            return;
        }
        self.cover.set(None);
        let now = self.settings(cx);
        let is_used =
            now.background_effect == BackgroundEffect::Image && now.background_image == OWN;
        if is_used {
            self.set(
                |all| {
                    all.background_effect = BackgroundEffect::Blur;
                    all.background_blur = BlurStrength::Strong;
                    all.background_shown = false;
                },
                cx,
            );
        }
        cx.notify();
    }
}

impl CallsView {
    /// Asks for a picture of the person's own.
    pub(super) fn choose_cover(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.take_cover(path, cx));
            });
        })
        .detach();
    }
}
