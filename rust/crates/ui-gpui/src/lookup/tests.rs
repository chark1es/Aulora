use super::*;
use crate::tests::shell;
use core::prelude::v1::test;

fn keys(v: &mut VisualTestContext, keys: &str) {
    let keys = if cfg!(target_os = "macos") {
        keys.replace("ctrl-", "cmd-").replace("f3", "cmd-g")
    } else {
        keys.to_owned()
    };
    v.simulate_keystrokes(&keys);
    v.run_until_parked();
}

fn position(v: &mut VisualTestContext, shell: &Entity<Shell>, tab: Tab) -> (usize, usize, usize) {
    v.update(|w, cx| {
        let shell = shell.read(cx);
        let find = &shell.views.finds[&tab];
        assert!(find.field.focus_handle(cx).is_focused(w));
        let matches = find.matches.as_ref().unwrap();
        (matches.current(), matches.position(), matches.len())
    })
}

#[test]
fn find_wraps_inside_one_pane_and_restores_focus_and_query() {
    let (mut v, shell) = shell();
    keys(&mut v, "ctrl-f m a p s");
    let (_, last, count) = position(&mut v, &shell, DESIGN);
    assert_eq!(last, count);
    assert!(count > 1);
    keys(&mut v, "enter");
    let (row, first, _) = position(&mut v, &shell, DESIGN);
    assert_eq!(first, 1);
    v.update(|_, cx| shell.update(cx, |s, cx| s.reader_message(false, cx)));
    v.run_until_parked();
    assert_eq!(position(&mut v, &shell, DESIGN), (row + 1, 1, count));
    keys(&mut v, "shift-enter");
    assert_eq!(position(&mut v, &shell, DESIGN).1, count);
    keys(&mut v, "escape");
    v.update(|w, cx| {
        let shell = shell.read(cx);
        assert!(shell.input.focus_handle(cx).is_focused(w));
        assert!(shell.find_query(DESIGN).is_none());
    });
    keys(&mut v, "ctrl-f");
    assert_eq!(position(&mut v, &shell, DESIGN).1, count);
    keys(&mut v, "p d f");
    assert_eq!(position(&mut v, &shell, DESIGN).0, 997);
    keys(&mut v, "f6 ctrl-f m a p");
    assert_eq!(position(&mut v, &shell, ROADMAP), (0, 1, 4));
    keys(&mut v, "f3");
    assert_eq!(position(&mut v, &shell, ROADMAP), (3, 2, 4));
    v.update(|_, cx| assert_eq!(shell.read(cx).find_query(DESIGN), Some("pdf")));
}

#[test]
fn title_bar_search_opens_old_messages_and_preserves_a_draft() {
    let (mut v, shell) = shell();
    v.update(|w, cx| shell.update(cx, |s, cx| s.navigate(GENERAL, w, cx)));
    keys(&mut v, "d r a f t ctrl-shift-f p a c k i n g enter");
    assert_eq!(position(&mut v, &shell, DESIGN), (0, 1, 1));
    keys(&mut v, "escape");
    v.update(|w, cx| {
        let s = shell.read(cx);
        let composer = s.editor(DESIGN);
        assert_eq!(composer.read(cx).content.as_ref(), "draft");
        assert!(composer.focus_handle(cx).is_focused(w));
        assert!(!s.snapshot(cx).unwrap().contains("packing"));
    });
}

#[test]
fn local_history_and_search_are_scoped_to_the_server() {
    let (mut v, shell) = shell();
    v.update(|w, cx| shell.update(cx, |s, cx| s.navigate(Tab(12), w, cx)));
    keys(&mut v, "z e b r a enter");
    v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            let hit = s.conversation_result(Tab(12), "zebra").unwrap();
            assert_eq!(hit.matches, 1);
            s.switch_server(1, w, cx);
            assert!(s.conversation_result(Tab(12), "zebra").is_none());
            assert_eq!(
                s.conversation_result(GENERAL, "packing").unwrap().matches,
                1
            );
        })
    });
}

#[test]
fn changing_work_results_keep_the_selected_record_and_follow_its_server() {
    let (mut v, shell) = shell();
    keys(&mut v, "ctrl-shift-f z e b r a");
    let boards = v.update(|_, cx| shell.read(cx).boards.clone());
    let add = |v: &mut VisualTestContext, title: &str| {
        v.update(|_, cx| {
            boards.update(cx, |boards, cx| {
                cx.notify();
                boards[0].add(aulora_board::Column::Todo, title).unwrap()
            })
        })
    };
    let first = add(&mut v, "Zebra crossing");
    v.run_until_parked();
    add(&mut v, "Zebra stripes");
    v.run_until_parked();
    keys(&mut v, "enter");
    assert_eq!(
        crate::tests::focused(&mut v),
        format!("board.1.card.{}", first.0)
    );
    v.update(|w, cx| shell.update(cx, |s, cx| s.switch_server(1, w, cx)));
    keys(&mut v, "ctrl-shift-f z e b r a");
    v.update(|_, cx| assert!(shell.read(cx).lookup.rows.is_empty()));
}

#[test]
fn work_search_reveals_note_past_meeting_and_roadmap_passage() {
    let (mut v, shell) = shell();
    keys(&mut v, "ctrl-shift-f j a c k e t enter");
    assert_eq!(crate::tests::focused(&mut v), "notes.3.10.text");
    keys(&mut v, "ctrl-shift-f r e u s e enter");
    v.update(|_, cx| {
        let s = shell.read(cx);
        let tab = s.workspace.current().active();
        assert_eq!(s.views.routes[&tab], MEETINGS);
        let view = &s.views.schedules[&tab];
        assert!(view.past);
        let entry = s.schedules.read(cx)[0].entry(view.open.unwrap()).unwrap();
        assert!(entry.notes.contains("reuse"));
    });
    keys(&mut v, "ctrl-shift-f s i g n a l enter");
    assert_eq!(position(&mut v, &shell, ROADMAP), (3, 1, 1));
}

#[test]
fn calendar_search_does_not_change_the_date_of_a_pending_event() {
    let (mut v, shell) = shell();
    let original = v.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.visit(CALENDAR, false, false, false, w, cx);
            let tab = s.workspace.current().active();
            let view = s.views.schedules.get_mut(&tab).unwrap();
            // Even a closed form with only the time changed has a draft.
            view.fields()[3].update(cx, |f, cx| f.restore("14:00".into(), cx));
            tab
        })
    });
    keys(&mut v, "ctrl-shift-f c h a r g e enter");
    v.update(|_, cx| {
        let s = shell.read(cx);
        let view = &s.views.schedules[&original];
        assert_eq!(view.day, aulora_schedule::TODAY);
        assert_eq!(view.fields()[3].read(cx).content.as_ref(), "14:00");
        let found = &s.views.schedules[&s.workspace.current().active()];
        let entry = s.schedules.read(cx)[0].entry(found.open.unwrap()).unwrap();
        assert!(entry.title.contains("charge"));
        assert_eq!(found.day, entry.date);
    });
}

#[test]
fn find_and_search_follow_an_edited_message() {
    for route in [GENERAL, DESIGN] {
        let (mut v, shell) = shell();
        v.update(|w, cx| shell.update(cx, |s, cx| s.navigate(route, w, cx)));
        keys(&mut v, "z e b r a enter ctrl-f z e b r a");
        let tab = v.update(|_, cx| shell.read(cx).workspace.current().active());
        assert_eq!(position(&mut v, &shell, tab).2, 1);
        for (text, count) in [("Stripes", 0), ("Zebra zebra", 1)] {
            v.update(|w, cx| {
                shell.update(cx, |s, cx| {
                    let key = (0, route);
                    let index = s.views.local_history[&key].messages().len() - 1;
                    s.start_edit(tab, key, index, w, cx);
                    let field = s.edit_fields(tab).last().unwrap().clone();
                    field.update(cx, |f, cx| f.restore(text.into(), cx));
                    s.save_edit(tab, key, w, cx);
                })
            });
            v.run_until_parked();
            v.update(|_, cx| {
                let s = shell.read(cx);
                let found = s.views.finds[&tab].matches.as_ref();
                assert_eq!(found.map_or(0, Matches::len), count);
                let result = s.conversation_result(route, "zebra");
                assert_eq!(result.map_or(0, |row| row.matches), count);
            });
        }
    }
}

/// What the title bar's search finds.
fn found(s: &mut Shell, phrase: &str, w: &mut Window, cx: &mut Context<Shell>) -> Vec<String> {
    let phrase = SharedString::from(phrase.to_owned());
    s.search.update(cx, |f, cx| f.restore(phrase, cx));
    w.focus(&s.search.focus_handle(cx), cx);
    s.refresh_lookup(w, cx);
    let rows = s.lookup.rows.iter();
    rows.map(|row| format!("{}: {}", row.target.label(), row.preview))
        .collect()
}

#[test]
fn search_and_jump_offer_no_samples_on_a_live_server() {
    let (mut v, s) = shell();
    let phrases = ["map", "trail", "general", "roadmap", "launch", "offline"];
    let old = v.update(|w, cx| {
        s.update(cx, |s, cx| {
            for phrase in phrases {
                assert!(!found(s, phrase, w, cx).is_empty(), "{phrase}");
            }
            // A result from just before the server went live.
            found(s, "map", w, cx);
            let old: Vec<_> = s.lookup.rows.iter().map(|row| row.target).collect();
            assert!(old.iter().any(|it| matches!(it, Destination::Card(_))));
            assert!(old.iter().any(|it| matches!(it, Destination::Note(_))));
            assert!(old.iter().any(|it| matches!(it, Destination::Schedule(..))));
            let mut profile = profile::Profile::default();
            profile.servers[0].live = true;
            s.set_profile(profile, cx).unwrap();
            old
        })
    });
    v.run_until_parked();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            for target in old {
                s.reveal_result(target, w, cx);
            }
            for phrase in phrases {
                assert_eq!(found(s, phrase, w, cx), [""; 0], "{phrase}");
            }
        })
    });
    keys(&mut v, "escape ctrl-k");
    for phrase in ["", "g e n e r a l"] {
        if !phrase.is_empty() {
            keys(&mut v, phrase);
        }
        let page = crate::tests::tree(&mut v);
        let nodes = crate::tests::manifest::controls(&page);
        let offered = nodes.iter().filter(|it| it.0.starts_with("option."));
        let offered: Vec<_> = offered.map(|it| it.1["label"].as_str().unwrap()).collect();
        for sample in ["Theo Park", "design-review", "Launch board", "general"] {
            assert!(!offered.contains(&sample), "{sample} after {phrase:?}");
        }
    }
}

/// Types a phrase and draws, without waiting for the results.
fn ask(v: &mut VisualTestContext, s: &Entity<Shell>, phrase: &'static str) {
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.search.update(cx, |f, cx| f.restore(phrase.into(), cx));
            s.refresh_lookup(w, cx);
        })
    });
}

/// Enter during a long search is for the phrase and the field it was pressed in.
#[test]
fn an_early_enter_never_opens_the_answer_to_something_else() {
    let (mut v, s) = crate::chat::long::long_shell(chat::LONG);
    let before = v.update(|_, cx| s.read(cx).open_tabs());
    v.update(|w, _| w.activate_window());
    v.run_until_parked();
    for change in [
        "another phrase",
        "no phrase",
        "another place",
        "another window",
    ] {
        v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
        ask(&mut v, &s, "elevation comparison");
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                assert!(s.lookup.searching(), "{change}");
                assert!(s.lookup_key("enter", Modifiers::default(), w, cx));
            })
        });
        match change {
            "another phrase" => ask(&mut v, &s, "loop"),
            "no phrase" => ask(&mut v, &s, ""),
            "another window" => v.deactivate_window(),
            _ => v.update(|w, cx| w.focus(&s.read(cx).input.focus_handle(cx), cx)),
        }
        v.run_until_parked();
        v.update(|w, cx| {
            let s = s.read(cx);
            assert!(!s.lookup.searching() && !s.lookup.open, "{change}");
            assert_eq!(s.open_tabs(), before, "{change}");
            assert!(s.find_query(DESIGN).is_none(), "{change}");
            let searching = s.search.focus_handle(cx).is_focused(w);
            assert_eq!(searching, change != "another place");
        });
    }
    // Coming back looks again, for the phrase that is still there.
    v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
    v.run_until_parked();
    v.update(|_, cx| {
        let rows = &s.read(cx).lookup.rows;
        assert!(rows[0].preview.to_lowercase().contains("elevation"));
    });
}

#[test]
fn results_of_the_last_search_do_not_answer_the_next() {
    let (mut v, s) = crate::chat::long::long_shell(chat::LONG);
    v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
    ask(&mut v, &s, "loop");
    v.run_until_parked();
    let old = v.update(|_, cx| s.read(cx).lookup.rows[0].target);
    let press = |v: &mut VisualTestContext| {
        v.update(|w, cx| s.update(cx, |s, cx| s.press_result(old, w, cx)));
        v.update(|_, cx| s.read(cx).lookup.query.is_empty())
    };
    // Typed, but not drawn yet, and then while it goes on.
    v.update(|_, cx| {
        let field = s.read(cx).search.clone();
        field.update(cx, |f, cx| f.restore("elevation".into(), cx));
        assert!(s.read(cx).is_outdated(cx));
    });
    assert!(!press(&mut v));
    ask(&mut v, &s, "elevation comparison");
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            assert!(s.lookup.searching() && !s.lookup.rows.is_empty());
            s.press_result(old, w, cx);
            assert!(!s.lookup.query.is_empty(), "it opened");
        })
    });
    // A server that goes live meanwhile has none of this.
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let mut profile = profile::Profile::default();
            profile.servers[0].live = true;
            s.set_profile(profile, cx).unwrap();
        })
    });
    v.run_until_parked();
    v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
    v.run_until_parked();
    v.update(|_, cx| {
        let lookup = &s.read(cx).lookup;
        assert!(!lookup.searching() && lookup.rows.is_empty());
    });
}

/// The copy of a long conversation is the part of a search that a frame waits
/// for.
#[test]
fn a_key_press_copies_no_messages_again() {
    let (mut v, s) = crate::chat::long::long_shell(chat::LONG);
    v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
    let copied = |v: &mut VisualTestContext| v.update(|_, cx| s.read(cx).copies.copied);
    ask(&mut v, &s, "l");
    let once = copied(&mut v);
    assert!(once >= chat::LONG);
    for phrase in ["lo", "loo", "loop"] {
        ask(&mut v, &s, phrase);
        v.run_until_parked();
    }
    assert_eq!(copied(&mut v), once);
    // A new message is found, too.
    v.update(|_, cx| s.update(cx, |s, cx| s.reader_message(true, cx)));
    v.run_until_parked();
    let changed = v.update(|_, cx| s.read(cx).design_len());
    assert_eq!(copied(&mut v), once + changed, "only that conversation");
    // Neither does a search that begins again, nor Find beside it.
    keys(&mut v, "escape");
    v.update(|w, cx| w.focus(&s.read(cx).search.focus_handle(cx), cx));
    ask(&mut v, &s, "loop");
    v.run_until_parked();
    v.update(|w, cx| s.update(cx, |s, cx| s.open_find(Some("loop".into()), w, cx)));
    v.run_until_parked();
    assert_eq!(copied(&mut v), once + changed);
}
