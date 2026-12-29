//! A feature as a later package would write it, in one place, against the
//! whole shell.
use super::*;
use crate::tests::{focused, press, shell, tree};
use core::prelude::v1::test;
use std::cell::{Cell, RefCell};

thread_local! {
    /// How often a route's restart policy was asked for.
    static ASKED: Cell<usize> = const { Cell::new(0) };
    /// The server and the phrase that someone looked for.
    static SOUGHT: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}

/// Stands in for a feature with live data. It replaces the sample Board.
struct Boards {
    id: &'static str,
    opened: Rc<Cell<usize>>,
    dirty: Rc<Cell<bool>>,
}
impl Feature for Boards {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: self.id,
            name: "Live boards",
            glyph: "board",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Live boards".into()),
            Some("card" | "preview" | "scratch" | "channel") => Some("Loading…".into()),
            Some(_) => None,
        }
    }
    fn results(&self) -> Option<Route> {
        "board/card/found".parse().ok()
    }
    fn search(&self, server: &str, phrase: &str, _: &mut App) {
        SOUGHT.with_borrow_mut(|sought| sought.push(format!("{server}: {phrase}")));
    }
    fn restore(&self, route: &Route) -> Restore {
        ASKED.set(ASKED.get() + 1);
        match route.kind() {
            Some("preview") => Restore::Home,
            Some("scratch") => Restore::Discard,
            _ => Restore::Reopen,
        }
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        self.opened.set(self.opened.get() + 1);
        Rc::new(BoardScreen {
            view: cx.new(|cx| BoardView {
                focus: cx.focus_handle().tab_stop(true),
                name: route.to_string().into(),
                host,
                place: None,
                draft: None,
            }),
            dirty: self.dirty.clone(),
        })
    }
}
struct BoardScreen {
    view: Entity<BoardView>,
    dirty: Rc<Cell<bool>>,
}
struct BoardView {
    focus: FocusHandle,
    name: SharedString,
    host: Host,
    place: Option<String>,
    draft: Option<SharedString>,
}
impl Render for BoardView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let host = self.host.clone();
        div()
            .id("live-board")
            .stable(host.control_id("live-board"))
            .track_focus(&self.focus)
            .role(Role::Button)
            .aria_label(self.name.clone())
            .size_full()
            .on_click(move |_, w, cx| {
                host.open(&"board/card/9".parse().unwrap(), Place::OtherPane, w, cx)
            })
    }
}
impl Screen for BoardScreen {
    fn revision(&self, _: &App) -> u64 {
        u64::from(self.dirty.get())
    }
    fn view(&self) -> AnyView {
        self.view.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus.clone()
    }
    fn anchor(&self, cx: &App) -> Option<String> {
        self.view.read(cx).place.clone()
    }
    fn within(&self, cx: &App) -> Option<Vec<String>> {
        let place = self.view.read(cx).place.clone();
        // Stands in for something that covers the board.
        (place.as_deref() != Some("covered")).then(|| place.into_iter().collect())
    }
    fn show(&self, anchor: &str, cx: &mut App) {
        self.view
            .update(cx, |view, _| view.place = Some(anchor.to_owned()));
    }
    fn draft(&self, cx: &App) -> Option<SharedString> {
        self.view.read(cx).draft.clone()
    }
    fn restore_draft(&self, draft: &SharedString, cx: &mut App) {
        self.view
            .update(cx, |view, _| view.draft = Some(draft.clone()));
    }
    fn unsaved(&self, cx: &App) -> bool {
        self.dirty.get() || self.draft(cx).is_some_and(|draft| !draft.is_empty())
    }
}

struct Rig {
    v: VisualTestContext,
    s: Entity<Shell>,
    opened: Rc<Cell<usize>>,
    dirty: Rc<Cell<bool>>,
}
fn rig() -> Rig {
    let (v, s) = shell();
    let (opened, dirty) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    register(Boards {
        id: "board",
        opened: opened.clone(),
        dirty: dirty.clone(),
    });
    Rig {
        v,
        s,
        opened,
        dirty,
    }
}
impl Rig {
    fn follow(&mut self, link: &str) -> Result<(), LinkError> {
        let link = link.parse().unwrap();
        let s = self.s.clone();
        let result = self
            .v
            .update(|w, cx| s.update(cx, |s, cx| s.follow_link(&link, w, cx)));
        self.v.run_until_parked();
        result
    }
    fn active(&mut self) -> Tab {
        let s = self.s.clone();
        self.v
            .update(|_, cx| s.read(cx).workspace.current().active())
    }
    /// What the active tab's screen was opened with.
    fn host(&mut self) -> Host {
        let s = self.s.clone();
        self.v.update(|_, cx| {
            let shell = s.read(cx);
            let tab = shell.workspace.current().active();
            Host {
                shell: s.downgrade(),
                server: shell.server,
                tab,
                mount: shell.views.mounts[&tab],
            }
        })
    }
    /// The name the active tab's screen gives itself.
    fn screen(&mut self) -> String {
        let id = format!("live-board.view.{}", self.active().0);
        let page = tree(&mut self.v);
        let nodes = crate::tests::manifest::controls(&page);
        nodes[id.as_str()]["label"].as_str().unwrap().to_owned()
    }
    fn title(&mut self) -> String {
        let tab = self.active();
        let page = tree(&mut self.v);
        let id = format!("tab.{}", tab.0);
        let nodes = crate::tests::manifest::controls(&page);
        nodes[id.as_str()]["label"].as_str().unwrap().to_owned()
    }
}

#[test]
fn only_what_someone_sees_is_in_front() {
    let mut rig = rig();
    rig.v.update(|w, _| w.activate_window());
    rig.v.run_until_parked();
    rig.follow("aulora://open/RS/board/card/7?at=item-3")
        .unwrap();
    let s = rig.s.clone();
    let seen = |rig: &mut Rig| rig.v.update(|w, cx| s.read(cx).in_front(w, cx));
    let card = Seen {
        server: "RS".into(),
        route: "board/card/7".parse().unwrap(),
        within: vec!["item-3".into()],
    };
    // The sample workspace has a file in the pane beside it.
    let file = Seen {
        server: "RS".into(),
        route: "drive/file/q3-roadmap".parse().unwrap(),
        within: vec![],
    };
    assert_eq!(seen(&mut rig), [card.clone(), file]);
    // There is only room for the pane that someone works in, so nobody sees the file.
    rig.v.simulate_resize(size(px(640.), px(676.)));
    rig.v.run_until_parked();
    assert_eq!(seen(&mut rig), [card]);
    rig.follow("aulora://open/RS/board/card/7?at=covered")
        .unwrap();
    assert!(seen(&mut rig).is_empty());
    rig.follow("aulora://open/RS/board/card/7?at=item-3")
        .unwrap();
    rig.v.deactivate_window();
    assert!(seen(&mut rig).is_empty(), "they work somewhere else");
}

#[test]
fn a_registered_feature_takes_over_its_rail_tile() {
    let mut rig = rig();
    press(
        &mut rig.v,
        if cfg!(target_os = "macos") {
            "alt-cmd-3"
        } else {
            "ctrl-3"
        },
    );
    // The sample board's tab stays, as it is a different destination.
    assert_eq!(rig.active(), BOARD);
    let s = rig.s.clone();
    rig.v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.command(Command::Close(BOARD), w, cx);
            s.visit(BOARD, true, false, false, w, cx);
        })
    });
    rig.v.run_until_parked();
    let id = format!("live-board.view.{}", rig.active().0);
    assert_eq!(focused(&mut rig.v), id);
    assert_eq!(rig.title(), "Live boards");
    let page = tree(&mut rig.v);
    let nodes = crate::tests::manifest::controls(&page);
    assert_eq!(nodes["Board"]["selected"], true);
    assert_eq!(rig.opened.get(), 1);
}

#[test]
fn a_registered_feature_replaces_its_sample_in_search() {
    let mut rig = rig();
    let s = rig.s.clone();
    let mut names = |phrase: &'static str| -> String {
        rig.v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.search.update(cx, |f, cx| f.restore(phrase.into(), cx));
                w.focus(&s.search.focus_handle(cx), cx);
                cx.notify();
            })
        });
        rig.v.run_until_parked();
        let page = tree(&mut rig.v);
        let nodes = crate::tests::manifest::controls(&page);
        let results = nodes
            .iter()
            .filter(|it| it.0.starts_with("conversation-result."));
        results
            .map(|(_, node)| node["label"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let live = names("live boards");
    assert!(live.starts_with("Live boards"), "{live}");
    // The sample's own title and one of its cards.
    let launch = names("launch");
    assert!(!launch.contains("Launch board"), "{launch}");
}

#[test]
fn the_windows_search_hands_its_phrase_to_a_feature() {
    let mut rig = rig();
    let s = rig.s.clone();
    let look = |rig: &mut Rig| {
        rig.v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.search
                    .update(cx, |f, cx| f.restore(" Quiet harbour ".into(), cx));
                w.focus(&s.search.focus_handle(cx), cx);
                cx.notify();
            })
        });
        rig.v.run_until_parked();
        tree(&mut rig.v).to_string()
    };
    // The sample has its own.
    assert!(!look(&mut rig).contains("“Quiet harbour”"));
    let mut profile = profile::Profile::default();
    profile.servers[0].live = true;
    rig.v
        .update(|_, cx| s.update(cx, |s, cx| s.set_profile(profile, cx).unwrap()));
    rig.v.run_until_parked();
    assert!(look(&mut rig).contains("“Quiet harbour”"));
    press(&mut rig.v, "enter");
    let sought = SOUGHT.with_borrow_mut(std::mem::take);
    assert_eq!(sought, ["RS: Quiet harbour"]);
    assert_eq!(rig.screen(), "board/card/found");
    let left = rig
        .v
        .update(|_, cx| s.read(cx).search.read(cx).content.clone());
    assert!(left.is_empty());
}

#[test]
fn a_screen_can_open_a_place_in_another_one() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let host = rig.host();
    let to = "board/card/9".parse().unwrap();
    rig.v
        .update(|w, cx| host.open_at(&to, "comment-3", Place::NewTab, w, cx));
    rig.v.run_until_parked();
    assert_eq!(rig.screen(), "board/card/9");
    let (s, tab) = (rig.s.clone(), rig.active());
    rig.v.update(|_, cx| {
        let place = s.read(cx).screen_anchor(tab, cx);
        assert_eq!(place.as_deref(), Some("comment-3"));
    });
}

#[test]
fn links_reuse_a_tab_and_open_the_place_they_name() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7?at=comment-2")
        .unwrap();
    let first = rig.active();
    rig.follow("aulora://open/RS/chat/channel/general").unwrap();
    assert_ne!(rig.active(), first);
    rig.follow("aulora://open/RS/board/card/7?at=comment-5")
        .unwrap();
    assert_eq!((rig.active(), rig.opened.get()), (first, 1));
    let s = rig.s.clone();
    rig.v.update(|_, cx| {
        let s = s.read(cx);
        assert_eq!(s.screen_anchor(first, cx).as_deref(), Some("comment-5"));
        assert!(s.shows(&"aulora://open/RS/board/card/7".parse().unwrap(), cx));
        assert!(!s.shows(&"aulora://open/RS/board/card/8".parse().unwrap(), cx));
        assert!(!s.shows(&"aulora://open/NB/board/card/7".parse().unwrap(), cx));
    });
    // On another server the same object is another destination.
    rig.follow("aulora://open/NB/board/card/7").unwrap();
    assert_eq!(rig.opened.get(), 2);
    rig.v.update(|_, cx| assert_eq!(s.read(cx).server, 1));
}

#[test]
fn a_link_that_cannot_open_says_why_and_changes_nothing() {
    let mut rig = rig();
    let before = rig.active();
    for (link, error) in [
        ("aulora://open/XX/board/card/7", LinkError::UnknownServer),
        ("aulora://open/RS/board/secret/7", LinkError::UnknownRoute),
        ("aulora://open/RS/teleport", LinkError::UnknownRoute),
    ] {
        assert_eq!(rig.follow(link), Err(error), "{link}");
        assert_eq!(rig.active(), before);
        let s = rig.s.clone();
        rig.v
            .update(|_, cx| assert!(!s.read(cx).feedback.announcement.is_empty()));
    }
}

#[test]
fn a_restart_follows_each_routes_policy() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/preview/tmp").unwrap();
    rig.follow("aulora://open/RS/board/card/7?at=comment-2")
        .unwrap();
    let s = rig.s.clone();
    let saved = rig.v.update(|_, cx| s.read(cx).snapshot(cx).unwrap());
    assert!(saved.contains(" board/card/7:false:::comment-2"), "{saved}");
    assert!(saved.contains(" board:false:::"), "{saved}");
    assert!(!saved.contains("preview"), "{saved}");

    let mut next = self::rig();
    let s = next.s.clone();
    next.v.update(|w, cx| {
        s.update(cx, |s, cx| assert!(s.restore_layout(&saved, w, cx)));
        let s = s.read(cx);
        assert_eq!(s.snapshot(cx).unwrap(), saved);
    });

    // A version without the feature still opens the window.
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| assert!(s.restore_layout(&saved, w, cx)));
        let s = s.read(cx);
        let active = s.workspace.current().active();
        assert_eq!(s.views.routes[&active], INBOX);
    });
}

/// Its IDs are names, and it doesn't say what a restart does with them.
struct Names;
impl Feature for Names {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "names",
            name: "Names",
            glyph: "side",
        }
    }
    fn title(&self, _: &Route) -> Option<SharedString> {
        Some("Names".into())
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let opened = Rc::default();
        let dirty = Rc::default();
        let id = "names";
        Boards { id, opened, dirty }.open(route, host, cx)
    }
}

#[test]
fn a_name_in_a_route_stays_out_of_the_file() {
    let mut rig = rig();
    register(Names);
    let secret = "names/repository/ridge-line~maps_2.0";
    for place in [&format!("{secret}?at=ridge-line"), "names"] {
        rig.follow(&format!("aulora://open/RS/{place}")).unwrap();
    }
    let (s, tab) = (rig.s.clone(), rig.active());
    let saved = rig.v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let at = |s: &str| resolve(&s.parse().unwrap()).unwrap();
            let history = (vec![at("names"), at(secret)], vec![at(secret)]);
            s.views.history.insert(tab, history);
            s.snapshot(cx).unwrap()
        })
    });
    assert!(!saved.contains("ridge"), "{saved}");
    assert!(saved.contains(" names:false:"), "{saved}");
    // A window of this app still gets the page itself.
    let whole = rig.v.update(|_, cx| s.read(cx).window_layout(cx).unwrap());
    assert!(whole.contains(secret), "{whole}");
}

/// Asks its host for everything as soon as the shell opens it.
struct Curious {
    found: Rc<RefCell<Vec<String>>>,
    /// Also for what nobody can know then.
    too_much: bool,
}
impl Feature for Curious {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "curious",
            name: "Curious",
            glyph: "side",
        }
    }
    fn title(&self, _: &Route) -> Option<SharedString> {
        Some("Curious".into())
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        if self.too_much {
            host.is_shown(cx);
        }
        let light = std::ptr::eq(host.colors(cx), Scheme::Light.palette());
        let link = host.link(route, None, cx).unwrap();
        let server = host.server(cx).unwrap();
        self.found
            .borrow_mut()
            .push(format!("{server} {link} {light}"));
        host.set_title("Named at once", cx);
        host.announce("Opened", cx);
        let opened = Rc::default();
        let dirty = Rc::default();
        let id = "curious";
        Boards { id, opened, dirty }.open(route, host, cx)
    }
}

#[test]
fn a_feature_can_ask_its_host_while_it_is_opened() {
    let mut rig = rig();
    let found = Rc::new(RefCell::new(vec![]));
    register(Curious {
        found: found.clone(),
        too_much: false,
    });
    rig.follow("aulora://open/NB/curious").unwrap();
    assert_eq!(*found.borrow(), ["NB aulora://open/NB/curious false"]);
    // These come right after it.
    let tab = rig.active();
    let s = rig.s.clone();
    rig.v.update(|_, cx| {
        let s = s.read(cx);
        assert_eq!(s.tab_title(tab), "Named at once");
        assert_eq!(s.feedback.announcement, "Opened");
        assert_eq!(s.server, 1);
    });
    LENT.with_borrow(|all| assert!(all.is_empty()));
}

#[test]
#[should_panic(expected = "curious in Feature::open asks its host for whether it is shown")]
fn what_nobody_can_know_then_names_the_feature() {
    let mut rig = rig();
    register(Curious {
        found: Rc::default(),
        too_much: true,
    });
    let _ = rig.follow("aulora://open/NB/curious");
}

#[test]
fn a_discarded_tab_leaves_the_rest_of_its_window_alone() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    rig.follow("aulora://open/RS/board/scratch/tmp?at=comment-2")
        .unwrap();
    let (s, tab) = (rig.s.clone(), rig.active());
    let route = |s: &str| resolve(&s.parse().unwrap()).unwrap();
    let saved = rig.v.update(|_, cx| {
        s.update(cx, |s, cx| {
            // A restart brings neither the tab back nor the way to it.
            let history = (vec![route("board/scratch/old")], vec![route("board")]);
            s.views.history.insert(tab, history);
            s.snapshot(cx).unwrap()
        })
    });
    assert!(saved.contains(" 10:false:::"), "{saved}");
    assert!(
        !saved.contains("scratch") && !saved.contains("comment"),
        "{saved}"
    );
    let mut next = self::rig();
    let s = next.s.clone();
    next.v.update(|w, cx| {
        s.update(cx, |s, cx| {
            assert!(s.restore_layout(&saved, w, cx));
            assert!(s.shows(&"aulora://open/RS/board/card/7".parse().unwrap(), cx));
        })
    });
}

#[test]
fn a_window_with_too_much_for_a_file_keeps_what_was_used_last() {
    let mut rig = rig();
    let s = rig.s.clone();
    let card = |n: u64| resolve(&format!("board/card/{n:0>128}").parse().unwrap()).unwrap();
    let saved = rig.v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.switch_server(1, w, cx);
            s.switch_server(0, w, cx);
            for n in 0..70 {
                let tab = s.allocate(card(n), cx);
                s.workspace.activate(CHAT, tab);
                let long = vec![card(n); restore::MAX_HISTORY];
                s.views.history.insert(tab, (long.clone(), long));
                s.mru.insert(0, tab);
            }
            s.snapshot(cx).unwrap()
        })
    });
    assert!(saved.len() <= MAX_LAYOUT, "{}", saved.len());

    let mut next = self::rig();
    let s = next.s.clone();
    next.v.update(|w, cx| {
        s.update(cx, |s, cx| {
            assert!(s.restore_layout(&saved, w, cx));
            assert_eq!(s.columns(1400.).count, 2, "both panes stay");
            assert!(s.sessions.contains_key(&1), "and the other server");
            let leaf = s.workspace.current();
            assert_eq!(s.views.routes[&leaf.active()], card(69));
            let open: Vec<_> = leaf.tabs().iter().map(|tab| s.views.routes[tab]).collect();
            assert!(open.contains(&card(20)), "used later than");
            assert!(!open.contains(&card(0)), "this one");
            // One tab each in the other pane and on the other server.
            assert_eq!(open.len(), 62);
        })
    });
}

#[test]
fn a_long_history_costs_no_more_to_save_than_a_short_one() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let (s, tab) = (rig.s.clone(), rig.active());
    rig.v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let route = s.views.routes[&tab];
            s.views
                .history
                .insert(tab, (vec![route; 50_000], vec![route; 50_000]));
            ASKED.set(0);
            let saved = s.snapshot(cx).unwrap();
            assert_eq!(saved.matches("board/card/7").count(), 33);
            assert!(ASKED.get() < 50, "{}", ASKED.get());
        })
    });
}

/// A restart's policy is for restarts. A tab that moves is still in use.
#[test]
fn a_moved_tab_keeps_its_object_and_draft_whatever_a_restart_does() {
    for kind in ["card", "preview", "scratch"] {
        let mut rig = rig();
        rig.follow(&format!("aulora://open/RS/board/{kind}/7?at=comment-2"))
            .unwrap();
        let (source, tab) = (rig.s.clone(), rig.active());
        let moved = Rc::new(RefCell::new(None));
        let slot = moved.clone();
        rig.v.update(|_, cx| {
            cx.subscribe(&source, move |_, request: &MoveToWindow, _| {
                slot.replace(Some(request.clone()));
            })
            .detach();
            source.update(cx, |s, cx| {
                s.views.screens[&tab].restore_draft(&"half a thought".into(), cx);
                s.join_desktop(None, cx);
                s.move_to_window(cx);
            })
        });
        rig.v.run_until_parked();
        let request = moved.take().unwrap();
        // The new window. The registry belongs to the thread, as in the app.
        let window = rig.v.cx.open_window(size(px(1440.), px(900.)), Shell::new);
        window
            .update(&mut rig.v.cx, |s, w, cx| {
                assert!(s.restore_layout(&request.layout, w, cx));
                assert!(s.receive_move(&request, cx), "{kind}");
                let tab = s.workspace.current().active();
                let route = route_of(s.views.routes[&tab]).unwrap();
                assert_eq!(route.to_string(), format!("board/{kind}/7"));
                assert_eq!(s.screen_anchor(tab, cx).as_deref(), Some("comment-2"));
                let draft = s.views.screens[&tab].draft(cx);
                assert_eq!(draft.as_deref(), Some("half a thought"));
                // Anything else is refused, so the source keeps its tab.
                s.navigate(INBOX, w, cx);
                assert!(!s.receive_move(&request, cx), "{kind}");
            })
            .unwrap();
    }
}

#[test]
fn unsaved_work_keeps_its_tab_open_and_travels_with_it() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let tab = rig.active();
    rig.dirty.set(true);
    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    press(&mut rig.v, close);
    rig.v.simulate_prompt_answer("Keep editing");
    rig.v.run_until_parked();
    assert_eq!(rig.active(), tab);
    rig.dirty.set(false);
    let s = rig.s.clone();
    rig.v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let screen = s.views.screens[&tab].clone();
            screen.restore_draft(&"half a thought".into(), cx);
            let form = s.form(tab, cx).unwrap();
            screen.restore_draft(&"".into(), cx);
            s.apply_form(tab, &form, cx);
            assert_eq!(screen.draft(cx).as_deref(), Some("half a thought"));
        })
    });
    // A draft is unsaved work unless the screen says otherwise.
    press(&mut rig.v, close);
    assert_eq!(rig.active(), tab);
    rig.v.simulate_prompt_answer("Discard");
    rig.v.run_until_parked();
    assert_ne!(rig.active(), tab);
}

/// The tab has gone on to another screen by the time of the answer.
#[test]
fn an_answer_about_one_screen_leaves_the_next_alone() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let tab = rig.active();
    rig.dirty.set(true);
    let s = rig.s.clone();
    rig.v
        .update(|w, cx| s.update(cx, |s, cx| s.command(Command::Close(tab), w, cx)));
    rig.v.update(|_, cx| {
        s.update(cx, |s, cx| {
            // What any way of changing the route does.
            let route = s.views.routes[&tab];
            let screen = s.open_screen(route, tab, cx).unwrap();
            s.views.screens.insert(tab, screen);
        })
    });
    rig.v.simulate_prompt_answer("Discard");
    rig.v.run_until_parked();
    assert_eq!(rig.active(), tab);
    assert!(!rig.v.has_pending_prompt());
}

#[test]
fn a_screen_opens_other_destinations_and_renames_its_tab() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let s = rig.s.clone();
    let host = rig.host();
    rig.v.update(|_, cx| {
        host.set_title("Print the maps", cx);
        assert_eq!(host.server(cx).as_deref(), Some("RS"));
        let route = "board/card/7".parse().unwrap();
        let link = host.link(&route, None, cx).unwrap().to_string();
        assert_eq!(link, "aulora://open/RS/board/card/7");
    });
    rig.v.run_until_parked();
    assert_eq!(rig.title(), "Print the maps");
    let from = rig.v.update(|_, cx| s.read(cx).workspace.focused());
    press(&mut rig.v, "enter");
    let to = rig.v.update(|_, cx| s.read(cx).workspace.focused());
    assert_ne!(from, to);
    assert_eq!(rig.title(), "Loading…");
}

#[test]
fn a_title_stays_with_its_own_tab_and_server() {
    let mut rig = rig();
    register(Boards {
        id: "chat",
        opened: rig.opened.clone(),
        dirty: rig.dirty.clone(),
    });
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let first = rig.host();
    rig.follow("aulora://open/NB/board/card/7").unwrap();
    let second = rig.host();
    rig.v
        .update(|_, cx| first.set_title("Ridgeline's plans", cx));
    rig.v.run_until_parked();
    // The same ID names another card on the other server.
    assert_eq!(rig.title(), "Loading…");
    rig.v.update(|_, cx| second.set_title("Harbor map", cx));
    rig.v.run_until_parked();
    assert_eq!(rig.title(), "Harbor map");
    // An answer for a screen that its tab has left changes nothing.
    rig.follow("aulora://open/NB/chat/channel/one").unwrap();
    let left = rig.host();
    rig.follow("aulora://open/NB/chat/channel/two").unwrap();
    assert_eq!(rig.host().tab, left.tab);
    let s = rig.s.clone();
    rig.v.update(|w, cx| {
        left.set_title("one", cx);
        left.close(w, cx);
    });
    rig.v.run_until_parked();
    assert_eq!(rig.title(), "Loading…");
    rig.v.update(|_, cx| {
        let views = &s.read(cx).views;
        assert!(views.routes.contains_key(&left.tab));
        assert_eq!(views.titles.len(), 2);
    });
}

/// Away and back shows the same object in the same tab, but on a new screen.
#[test]
fn a_screen_that_was_left_cannot_touch_the_one_that_came_back() {
    let mut rig = rig();
    register(Boards {
        id: "chat",
        opened: rig.opened.clone(),
        dirty: rig.dirty.clone(),
    });
    rig.follow("aulora://open/RS/chat/channel/one").unwrap();
    let old = rig.host();
    rig.follow("aulora://open/RS/chat/channel/two").unwrap();
    let s = rig.s.clone();
    rig.v
        .update(|w, cx| s.update(cx, |s, cx| s.history(false, w, cx)));
    rig.v.run_until_parked();
    let new = rig.host();
    assert_eq!(
        (new.tab, rig.screen()),
        (old.tab, "chat/channel/one".into())
    );
    let (tabs, elsewhere) = (rig.v.update(|_, cx| s.read(cx).open_tabs()), "board/card/7");
    rig.v.update(|w, cx| {
        let screen = s.read(cx).views.screens[&new.tab].clone();
        screen.restore_draft(&"half a thought".into(), cx);
        // Answers to what the first screen had asked for.
        old.set_title("one", cx);
        old.open(&elsewhere.parse().unwrap(), Place::NewTab, w, cx);
        old.close(w, cx);
    });
    rig.v.run_until_parked();
    assert_eq!(rig.title(), "Loading…");
    rig.v.update(|_, cx| {
        let s = s.read(cx);
        assert_eq!(s.open_tabs(), tabs);
        let draft = s.views.screens[&new.tab].draft(cx);
        assert_eq!(draft.as_deref(), Some("half a thought"));
    });
    // Its own screen still can.
    rig.v.update(|w, cx| {
        new.set_title("one", cx);
        new.close(w, cx);
    });
    rig.v.run_until_parked();
    rig.v
        .update(|_, cx| assert!(s.read(cx).workspace.root().owner(new.tab).is_none()));
}

#[test]
fn every_sample_destination_has_a_route_that_leads_back_to_it() {
    let (_v, _s) = shell();
    for n in 0..SAMPLES.len() as u64 {
        let route = route_of(Tab(n)).unwrap();
        assert_eq!(resolve(&route), Some(Tab(n)), "{route}");
        assert_eq!(title_of(Tab(n)), navigation::title(Tab(n)));
        assert_eq!(current(Tab(n)), Tab(n));
    }
}

#[test]
fn only_web_and_mail_links_leave_the_app() {
    for url in [
        "https://example.com/a",
        "HTTP://example.com",
        "mailto:a@example.com",
    ] {
        assert!(external(url), "{url}");
    }
    for url in [
        "file:///etc/passwd",
        "javascript:x",
        "smb://x",
        "https:/\n/x",
        "example.com",
        "",
        "file://host/share/a.exe",
        r"\\host\share\a.exe",
        "//host/share/a.exe",
        r"C:\Windows\System32\calc.exe",
        "tel:+491234",
        "ms-msdt:/id",
        "aulora://open/x",
        r"https:\\host\share",
        "https:example.com",
        "https:///example.com",
        "https://example.com/\"--flag",
    ] {
        assert!(!external(url), "{url}");
    }
}

/// Reads the code of the desktop. Whoever adds another opener uses `open_external`.
#[test]
fn nothing_goes_around_the_last_gate() {
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && path.file_name().is_none_or(|name| name != "target") {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for folder in ["..", "../../apps/desktop/src"] {
        sources(&here.join(folder), &mut files);
    }
    // Written in two parts, so that this line isn't one of them.
    let opener = concat!(".open_", "url(");
    let mut uses = vec![];
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        uses.extend(text.matches(opener).map(|_| file.clone()));
    }
    assert_eq!(uses.len(), 1, "{uses:?}");
    assert!(uses[0].ends_with("ui-gpui/src/features.rs"), "{uses:?}");
}

#[test]
fn a_registered_chat_moves_between_conversations_in_one_tab() {
    let mut rig = rig();
    register(Boards {
        id: "chat",
        opened: rig.opened.clone(),
        dirty: rig.dirty.clone(),
    });
    let s = rig.s.clone();
    // The first live conversation takes the sample's place in the tab.
    rig.follow("aulora://open/RS/chat/channel/one").unwrap();
    let tab = rig.active();
    assert_eq!(rig.screen(), "chat/channel/one");
    rig.follow("aulora://open/RS/chat/channel/two").unwrap();
    assert_eq!(
        (rig.active(), rig.screen()),
        (tab, "chat/channel/two".into())
    );
    let back = if cfg!(target_os = "macos") {
        "cmd-["
    } else {
        "alt-left"
    };
    press(&mut rig.v, back);
    assert_eq!(
        (rig.active(), rig.screen()),
        (tab, "chat/channel/one".into())
    );
    // Going forward would replace the screen, and the work in it.
    rig.dirty.set(true);
    let forward = if cfg!(target_os = "macos") {
        "cmd-]"
    } else {
        "alt-right"
    };
    press(&mut rig.v, forward);
    assert_eq!(rig.screen(), "chat/channel/one");
    rig.v.simulate_prompt_answer("Keep editing");
    rig.v.run_until_parked();
    assert_eq!(rig.screen(), "chat/channel/one");
    press(&mut rig.v, forward);
    rig.v.simulate_prompt_answer("Discard");
    rig.v.run_until_parked();
    assert_eq!(rig.screen(), "chat/channel/two");
    // Unsaved work stays where it is, and the next one gets its own tab.
    rig.follow("aulora://open/RS/chat/channel/three").unwrap();
    assert_ne!(rig.active(), tab);
    rig.v
        .update(|_, cx| assert!(s.read(cx).workspace.root().owner(tab).is_some()));
}

/// Closing the last tab leaves an empty window, and the tab's place in it.
#[test]
fn an_answer_for_the_last_closed_tab_finds_nothing() {
    let mut rig = rig();
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let host = rig.host();
    let s = rig.s.clone();
    let tabs = rig.v.update(|_, cx| s.read(cx).open_tabs());
    rig.v.update(|w, cx| {
        s.update(cx, |s, cx| {
            for (_, tab) in tabs {
                s.command(Command::Discard(tab), w, cx);
            }
            assert!(s.detached);
        })
    });
    rig.v.run_until_parked();
    let snapshot = |rig: &mut Rig| {
        let s = rig.s.clone();
        rig.v.update(|_, cx| {
            let s = s.read(cx);
            (
                s.detached,
                s.open_tabs(),
                s.snapshot(cx),
                s.views.titles.len(),
            )
        })
    };
    let before = snapshot(&mut rig);
    rig.v.update(|w, cx| {
        host.set_title("Too late", cx);
        host.open(&"board/card/9".parse().unwrap(), Place::NewTab, w, cx);
        host.close(w, cx);
    });
    rig.v.run_until_parked();
    assert_eq!(snapshot(&mut rig), before);
    // The window still works, with a screen of its own.
    rig.follow("aulora://open/RS/board/card/7").unwrap();
    let host = rig.host();
    rig.v.update(|_, cx| host.set_title("In time", cx));
    rig.v.run_until_parked();
    assert_eq!(rig.title(), "In time");
}
