//! A view over everything that a window shows, such as the one for signing in. What is
//! behind it stays as it is and comes back, and nothing reaches it meanwhile.
use super::*;

/// What someone wants to do with their accounts. The app does it, since the shell knows
/// no server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountRequest {
    /// Sign in to another server.
    Add,
    /// Sign out of the server that this window shows. Ask about [`Shell::work_on`]
    /// and [`Shell::unsent_on`] first.
    SignOut,
    /// Delete the account at that server, after the same question.
    Delete,
}
impl EventEmitter<AccountRequest> for Shell {}

pub(super) struct Cover {
    view: AnyView,
}

/// Covers the panes of one server, and not the way to others.
pub(super) struct StandIn {
    pub view: AnyView,
    pub focus: FocusHandle,
}

/// Whoever is choosing a word with an input method has chosen the one that stands there. Call it
/// before the app writes down what people have typed, because it ends.
pub fn end_word(cx: &mut App) {
    input::end_word(cx);
}

impl Shell {
    /// Leaves the sample, for an app that connects to servers. Until someone is signed in
    /// there is nothing to show, so cover the window.
    pub fn leave_sample(&mut self, cx: &mut Context<Self>) {
        self.change_call(|call| *call = CallState::default(), cx);
        let nobody = self.set_profile(profile::Profile::nobody(), cx);
        debug_assert!(nobody.is_ok());
    }

    /// What to draw a cover with.
    pub fn cover_colors(&self) -> &'static t::Palette {
        self.colors()
    }

    /// The server that this window shows. `None` while nobody is signed in.
    pub fn shown_server(&self, cx: &App) -> Option<SharedString> {
        let server = self.profile.read(cx).at(self.server)?;
        Some(server.id.clone())
    }

    /// Shows another server, unless nobody is signed in to it.
    pub fn show_server_of(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(slot) = self.server_index(id, cx) {
            self.switch_server(slot, w, cx);
        }
    }

    /// Covers the window with a view, whose `focus` gets the keyboard, or shows what was
    /// behind it again.
    pub fn set_cover(
        &mut self,
        cover: Option<(AnyView, FocusHandle)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had = self.cover.is_some();
        match cover {
            Some((view, focus)) => {
                self.set_popup(None, w);
                w.set_window_title("Aulora");
                w.focus(&focus, cx);
                self.cover = Some(Cover { view });
            }
            None => {
                self.cover = None;
                // Names the window and gives the keyboard back in the next frame.
                self.arrived |= had;
            }
        }
        cx.notify();
    }

    /// Shows this page in the place of all panes of a server, such as while someone has to sign
    /// in there again. `focus` gets the keyboard. The tabs stay as they are and come back with
    /// `None`, and nobody sees or changes them meanwhile. The search, the features of the rail and
    /// an open menu are away as long, because they name tabs or open others.
    pub fn set_stand_in(
        &mut self,
        server: &SharedString,
        page: Option<(AnyView, FocusHandle)>,
        cx: &mut Context<Self>,
    ) {
        match page {
            Some((view, focus)) => {
                self.stand_ins
                    .insert(server.clone(), StandIn { view, focus });
            }
            None => {
                self.stand_ins.remove(server);
            }
        }
        // The next frame gives the keyboard to what is there then.
        self.arrived |= self.shown_server(cx).as_ref() == Some(server);
        cx.notify();
    }

    pub fn has_stand_in(&self, server: &SharedString) -> bool {
        self.stand_ins.contains_key(server)
    }

    /// The one for the server that this window shows.
    pub(super) fn stands_in(&self, cx: &App) -> Option<&StandIn> {
        self.stand_ins.get(&self.shown_server(cx)?)
    }

    /// Lays a view over the top right corner of this window, such as for someone who calls. It
    /// moves nothing, takes no focus, and stays over a cover too. Draw nothing in it while
    /// there is nothing to say.
    pub fn set_float(&mut self, view: Option<AnyView>, cx: &mut Context<Self>) {
        self.float = view;
        cx.notify();
    }

    pub(super) fn floating(&self) -> Option<Div> {
        let view = self.float.clone()?;
        let place = div().absolute().top(s(14)).right(s(6)).max_w(s(96));
        Some(place.child(view))
    }

    pub fn has_cover(&self) -> bool {
        self.cover.is_some()
    }

    pub(super) fn cover_page(&self, w: &mut Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        col()
            .id("aulora")
            .role(Role::Application)
            .aria_label("Aulora")
            .size_full()
            .bg(c(colors.bg))
            .text_color(c(colors.text))
            .font_family(t::BODY)
            .text_size(fs(FontSize::Ui))
            .line_height(d(20.))
            .capture_key_down(cx.listener(Self::talk_down))
            .capture_key_up(cx.listener(Self::talk_up))
            .capture_any_mouse_down(|_, _, cx| input::end_word(cx))
            .on_key_down(cx.listener(Self::key))
            .child(self.bare_chrome(w, cx))
            .children(
                self.cover
                    .as_ref()
                    .map(|cover| div().flex_1().min_h_0().child(cover.view.clone())),
            )
            .children(self.floating())
            .child(self.live_region(w, cx))
            .when_some(self.feedback.toast, |x, message| {
                x.child(Self::toast(colors, message))
            })
    }

    /// Only what is about the window or the app. Everything else would change something
    /// that nobody sees.
    pub(super) fn run_covered(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            // On macOS this closes whatever is in front.
            "close-tab" if cfg!(target_os = "macos") => cx.emit(CloseRequested),
            "quit" | "close-window" | "minimize" | "zoom-window" | "full-screen"
            | "text-larger" | "text-smaller" | "text-reset" => return self.run(id, w, cx),
            // Someone can add a server during a call, and the microphone can't wait for that.
            "mute" | "deafen" | "leave-call" if self.call_state(cx).active => {
                self.call_command(id, cx);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn cover_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chord = commands::keys::chord(key, m);
        let command = chord.and_then(|it| settings::Settings::get(cx).keymap().command(&it));
        let done = match (command, key) {
            (Some(id), _) => self.run_covered(id, w, cx),
            (None, "tab") if m == Modifiers::shift() => {
                w.focus_prev(cx);
                true
            }
            (None, "tab") if m == Modifiers::default() => {
                w.focus_next(cx);
                true
            }
            _ => false,
        };
        if done {
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{press, shell, tree};
    use core::prelude::v1::test;

    struct Page(FocusHandle);
    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("page")
                .track_focus(&self.0)
                .role(Role::Group)
                .aria_label("Nobody is here")
        }
    }
    fn cover(v: &mut VisualTestContext, s: &Entity<Shell>) {
        v.update(|w, cx| {
            let page = cx.new(|cx| Page(cx.focus_handle()));
            let focus = page.read(cx).0.clone();
            s.update(cx, |s, cx| s.set_cover(Some((page.into(), focus)), w, cx));
        });
        v.run_until_parked();
    }

    #[test]
    fn nothing_behind_a_cover_can_be_seen_or_changed() {
        let (mut v, s) = shell();
        let before = v.update(|_, cx| s.read(cx).snapshot(cx));
        cover(&mut v, &s);
        let page = tree(&mut v).to_string();
        assert!(page.contains("Nobody is here") && !page.contains("design-review"));
        for key in ["ctrl-t", "ctrl-k", "ctrl-w", "alt-1", "ctrl-!"] {
            press(&mut v, key);
        }
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                for id in ["settings", "next-tab", "move-tab", "new-tab"] {
                    s.run_command(id, w, cx);
                }
                assert!(s.popup.is_none() && s.has_cover());
                assert!(!s.menu_state(cx).tab_open);
            })
        });
        assert_eq!(v.update(|_, cx| s.read(cx).snapshot(cx)), before);
        v.update(|w, cx| s.update(cx, |s, cx| s.set_cover(None, w, cx)));
        v.run_until_parked();
        let page = tree(&mut v);
        assert!(page.to_string().contains("design-review"));
        // The keyboard is back, too.
        press(&mut v, "ctrl-t");
        v.update(|_, cx| assert!(s.read(cx).popup.is_some()));
    }

    #[test]
    fn a_page_stands_in_for_the_tabs_of_one_server() {
        let (mut v, s) = shell();
        // The rail names the place of a call, which can be that of another server.
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                s.change_call(|call| *call = CallState::default(), cx);
            });
        });
        let before = v.update(|_, cx| s.read(cx).snapshot(cx));
        let server = v.update(|_, cx| s.read(cx).shown_server(cx).unwrap());
        let stands_in = |v: &mut VisualTestContext| {
            v.update(|_, cx| {
                let page = cx.new(|cx| Page(cx.focus_handle()));
                let focus = page.read(cx).0.clone();
                s.update(cx, |s, cx| {
                    s.set_stand_in(&server, Some((page.into(), focus)), cx);
                });
            });
            v.run_until_parked();
        };
        let text = |v: &mut VisualTestContext| tree(v).to_string();
        // Somebody is just looking for something.
        v.update(|w, cx| s.update(cx, |s, cx| s.run_command("search", w, cx)));
        v.simulate_input("design");
        v.run_until_parked();
        assert!(text(&mut v).contains("Search results"));
        stands_in(&mut v);
        let page = text(&mut v);
        assert!(page.contains("Nobody is here") && !page.contains("design-review"));
        for closed in ["Search results", "Chat & Calls"] {
            assert!(!page.contains(closed), "{closed}: {page}");
        }
        // Nobody closes or moves a tab that they don't see.
        for key in ["ctrl-w", "ctrl-t", "ctrl-tab", "ctrl-k"] {
            press(&mut v, key);
        }
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                for id in ["close-tab", "next-tab", "new-tab", "split-right"] {
                    s.run_command(id, w, cx);
                }
                assert!(s.popup.is_none() && !s.menu_state(cx).tab_open);
                assert!(s.in_front(w, cx).is_empty());
            });
        });
        assert_eq!(v.update(|_, cx| s.read(cx).snapshot(cx)), before);
        // Another server is as usual, and one key away.
        v.update(|w, cx| s.update(cx, |s, cx| s.run_command("server-2", w, cx)));
        v.run_until_parked();
        assert!(!text(&mut v).contains("Nobody is here"));
        v.update(|w, cx| s.update(cx, |s, cx| s.run_command("server-1", w, cx)));
        v.run_until_parked();
        assert!(text(&mut v).contains("Nobody is here"));
        v.update(|_, cx| s.update(cx, |s, cx| s.set_stand_in(&server, None, cx)));
        v.run_until_parked();
        let page = text(&mut v);
        assert!(!page.contains("Nobody is here") && page.contains("design-review"));
        assert!(page.contains("Chat & Calls") && !page.contains("Search results"));
        // A list of what could be opened goes as well.
        v.update(|w, cx| s.update(cx, |s, cx| s.run_command("jump", w, cx)));
        v.run_until_parked();
        assert!(v.update(|_, cx| s.read(cx).popup.is_some()));
        stands_in(&mut v);
        assert!(v.update(|_, cx| s.read(cx).popup.is_none()));
        assert!(!text(&mut v).contains("design-review"));
    }

    #[test]
    fn someone_who_signs_in_finds_what_the_window_had() {
        let live = |id: &'static str, name: &'static str| profile::Server {
            id: id.into(),
            name: name.into(),
            live: true,
            ..profile::Profile::default().servers[0].clone()
        };
        let set = |v: &mut VisualTestContext, s: &Entity<Shell>, servers| {
            let mut profile = profile::Profile::nobody();
            profile.servers = servers;
            v.update(|_, cx| s.update(cx, |s, cx| s.set_profile(profile, cx).unwrap()));
            v.run_until_parked();
        };
        let (mut v, s) = shell();
        v.update(|_, cx| s.update(cx, |s, cx| s.leave_sample(cx)));
        v.run_until_parked();
        let saved = "v1 b true\na 0.5 0 L 0 0 2 6:false::: 10:false:::\n\
                     b 0.5 1 L 1 0 2 10:false::: 10:false:::";
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                assert_eq!(s.shown_server(cx), None);
                assert!(!s.call_state(cx).active);
                assert!(s.restore_layout(saved, w, cx));
                // An app that ends before anyone signs in loses nothing.
                assert_eq!(s.snapshot(cx).unwrap(), saved);
            })
        });
        assert!(!tree(&mut v).to_string().contains("Ridgeline"));
        set(&mut v, &s, vec![live("a", "Alder"), live("b", "Birch")]);
        v.update(|_, cx| {
            let s = s.read(cx);
            assert_eq!(s.shown_server(cx).unwrap(), "b", "as before");
            assert_eq!(s.workspace.current().tabs().len(), 2);
            assert!(s.absent.is_empty());
        });
        // Signing out of all of them leaves nothing for the next start.
        set(&mut v, &s, vec![]);
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                assert_eq!(s.shown_server(cx), None);
                let saved = s.snapshot(cx).unwrap();
                assert_eq!(saved, "v1 - true");
                assert!(s.restore_layout(&saved, w, cx));
            })
        });
        set(&mut v, &s, vec![live("a", "Alder")]);
        v.update(|_, cx| assert_eq!(s.read(cx).shown_server(cx).unwrap(), "a"));
        assert!(tree(&mut v).to_string().contains("Alder"));
    }

    #[test]
    fn each_server_shows_its_own_account() {
        let (mut v, s) = shell();
        let mut profile = profile::Profile::default();
        profile.servers[1].account = Some(profile::Account {
            name: "Ada Birch".into(),
            presence: profile::Presence::Away,
        });
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.set_profile(profile, cx).unwrap();
                assert_eq!(s.account(cx).name, "Eli Rowan");
                s.switch_server(1, w, cx);
                assert_eq!(s.account(cx).name, "Ada Birch");
            })
        });
        v.run_until_parked();
        let page = tree(&mut v).to_string();
        assert!(page.contains("Ada Birch, Away") && !page.contains("Eli Rowan, "));
    }
}
