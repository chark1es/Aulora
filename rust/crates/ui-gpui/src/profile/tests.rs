use super::*;
use crate::tests::{press, shell, tree};
use core::prelude::v1::test;

fn live(id: &'static str, name: &'static str) -> Server {
    Server {
        id: id.into(),
        name: name.into(),
        monogram: "HB".into(),
        for_you: 0,
        unread: false,
        live: true,
        member: true,
        account: None,
    }
}
fn label(v: &mut VisualTestContext, id: &str) -> String {
    let page = tree(v);
    let nodes = crate::tests::manifest::controls(&page);
    nodes[id]["label"].as_str().unwrap().to_owned()
}

#[test]
fn the_frame_shows_whatever_the_profile_says() {
    let (mut v, s) = shell();
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let mut profile = Profile {
                account: Account {
                    name: "Ada Birch".into(),
                    presence: Presence::Away,
                },
                ..Default::default()
            };
            profile.servers[0].name = "Harbor Works".into();
            profile.servers[3].for_you = 120;
            profile.badges.insert(
                "github".into(),
                Badge {
                    count: 7,
                    label: "GitHub, 7 review requests".into(),
                },
            );
            s.server_list = true;
            s.set_profile(profile, cx).unwrap();
        })
    });
    v.run_until_parked();
    for (id, expected) in [
        ("account", "Ada Birch, Away. Account and status"),
        ("server", "Harbor Works, switch server"),
        ("FW", "Fieldwork, 120 mentions"),
        ("NB", "North Bay, 2 mentions"),
        ("GitHub", "GitHub, 7 review requests"),
        ("Board", "Board"),
    ] {
        assert_eq!(label(&mut v, id), expected);
    }
}

/// Quitting asks about unsent messages, and these are in no conversation any
/// more.
#[test]
fn nothing_written_in_a_sample_outlives_it() {
    let (mut v, s) = shell();
    v.update(|_, cx| s.update(cx, |s, cx| s.join_desktop(None, cx)));
    for (server, text) in [(0, "On the first"), (1, "On the second")] {
        v.update(|w, cx| {
            s.update(cx, |s, cx| {
                s.switch_server(server, w, cx);
                s.visit(GENERAL, false, false, false, w, cx);
            })
        });
        // A new field reports its changes from the next update on.
        v.run_until_parked();
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                let tab = s.workspace.current().active();
                s.set_reply(tab, Some("A quote".into()), cx);
                let field = s.editor(tab).clone();
                field.update(cx, |f, cx| f.restore(text.into(), cx));
            })
        });
        v.run_until_parked();
    }
    let go_live = |v: &mut VisualTestContext, server: usize| {
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                let mut profile = s.profile.read(cx).clone();
                profile.servers[server].live = true;
                s.set_profile(profile, cx).unwrap();
            })
        });
        v.run_until_parked();
        v.update(|_, cx| {
            let s = s.read(cx);
            assert!(s.views.drafts.keys().all(|(on, _)| *on != server));
            assert!(s.views.replies.keys().all(|(on, _)| *on != server));
            s.unsent()
        })
    };
    assert!(go_live(&mut v, 0), "the other server still has one");
    assert!(!go_live(&mut v, 1));
}

#[test]
fn a_live_server_never_shows_sample_screens() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            let mut profile = Profile::default();
            profile.servers.push(live("srv-5", "Harbor Works"));
            s.set_profile(profile, cx).unwrap();
            s.switch_server(4, w, cx);
        })
    });
    v.run_until_parked();
    for key in [1, 2, 3, 4, 5, 6, 7] {
        let held = if cfg!(target_os = "macos") {
            "alt-cmd"
        } else {
            "ctrl"
        };
        press(&mut v, &format!("{held}-{key}"));
        v.update(|_, cx| {
            let s = s.read(cx);
            let tab = s.workspace.current().active();
            assert!(s.views.screens.contains_key(&tab), "feature {key}");
        });
        let page = tree(&mut v).to_string();
        assert!(page.contains("This isn’t available on this server yet."));
        for sample in ["Theo Park", "Pack the maps", "Ridgeline field guide"] {
            assert!(!page.contains(sample), "{sample} with feature {key}");
        }
    }
    // A link can name the sample conversation, which has no timeline here.
    let link = "aulora://open/srv-5/chat/channel/design-review";
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.follow_link(&link.parse().unwrap(), w, cx).unwrap();
            let tab = s.workspace.current().active();
            assert_eq!(s.views.routes[&tab], DESIGN);
            assert!(s.views.screens.contains_key(&tab));
        })
    });
    v.run_until_parked();
    // Its tabs return after a restart, under the server's own ID.
    let saved = v.update(|_, cx| s.read(cx).snapshot(cx).unwrap());
    assert!(saved.starts_with("v1 srv-5 "), "{saved}");
    assert!(saved.contains(" 0:false:::"), "{saved}");
}

#[test]
fn a_workspace_that_someone_lost_leaves_the_file() {
    let (mut v, s) = shell();
    let set = |v: &mut VisualTestContext, member| {
        let mut profile = Profile::default();
        profile.servers[1].member = member;
        v.update(|_, cx| s.update(cx, |s, cx| s.set_profile(profile, cx).unwrap()));
        v.run_until_parked();
    };
    let layout = "v1 NB true\nRS 0.5 0 L 0 0 1 1:false:::\nNB 0.5 0 L 0 0 1 2:false:::";
    v.update(|w, cx| s.update(cx, |s, cx| assert!(s.restore_layout(layout, w, cx))));
    let saved = |v: &mut VisualTestContext| v.update(|_, cx| s.read(cx).snapshot(cx).unwrap());
    assert_eq!(saved(&mut v), layout);
    set(&mut v, false);
    let without = "v1 NB true\nRS 0.5 0 L 0 0 1 1:false:::\nNB 0.5 -";
    assert_eq!(saved(&mut v), without);
    // Another window gets everything, and it is back with the membership.
    let whole = v.update(|_, cx| s.read(cx).window_layout(cx).unwrap());
    assert_eq!(whole, layout);
    set(&mut v, true);
    assert_eq!(saved(&mut v), layout);
}

#[test]
fn a_profile_that_would_mix_up_servers_is_refused() {
    let (mut v, s) = shell();
    let set = |v: &mut VisualTestContext, change: &dyn Fn(&mut Vec<Server>)| {
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                let mut profile = Profile::default();
                change(&mut profile.servers);
                let result = s.set_profile(profile, cx);
                if result.is_err() {
                    assert_eq!(*s.profile.read(cx), Profile::default());
                }
                result
            })
        })
    };
    let refused = Err(BadProfile::ServerId);
    assert_eq!(set(&mut v, &|all| all[1].id = "a b".into()), refused);
    assert_eq!(set(&mut v, &|all| all[1].id = "RS".into()), refused);
    assert_eq!(set(&mut v, &|all| all.push(live("x", "X"))), Ok(()));
}

/// The order of the column, and what this window has on each server.
fn servers(v: &mut VisualTestContext, s: &Entity<Shell>) -> (String, Vec<(String, usize)>) {
    v.run_until_parked();
    v.update(|_, cx| {
        let s = s.read(cx);
        check_trees(s);
        let profile = s.profile.read(cx);
        let id = |slot| profile.at(slot).unwrap().id.to_string();
        let trees = s.trees().into_iter();
        let mut tabs: Vec<_> = trees
            .map(|(slot, it, ..)| (id(slot), it.root().leaves()[0].tabs().len()))
            .collect();
        tabs.sort();
        (id(s.server), tabs)
    })
}

#[test]
fn a_server_keeps_its_tabs_wherever_it_stands() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.switch_server(1, w, cx);
            s.visit(GENERAL, false, true, false, w, cx);
        })
    });
    let before = servers(&mut v, &s);
    assert_eq!(before.0, "NB");
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let mut profile = Profile::default();
            profile.servers.reverse();
            profile.servers.insert(0, live("srv-5", "Harbor Works"));
            s.set_profile(profile, cx).unwrap();
        })
    });
    assert_eq!(servers(&mut v, &s), before);
    let column = v.update(|w, cx| {
        s.update(cx, |s, cx| {
            // Mod+4 is the fourth one in the column now.
            assert_eq!(s.server_place(cx), 3);
            s.run_command("server-1", w, cx);
            assert_eq!(s.server_info(cx).id, "srv-5");
            let shown = s.profile.read(cx).shown();
            shown.map(|(_, it)| it.id.to_string()).collect::<Vec<_>>()
        })
    });
    assert_eq!(column, ["srv-5", "FW", "OT", "NB", "RS"]);
}

#[test]
fn signing_out_of_a_server_leaves_nothing_of_it_and_the_rest_alone() {
    let (mut v, s) = shell();
    v.update(|_, cx| s.update(cx, |s, cx| s.join_desktop(None, cx)));
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.switch_server(1, w, cx);
            s.visit(GENERAL, false, true, false, w, cx);
        })
    });
    v.run_until_parked();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            let tab = s.workspace.current().active();
            let field = s.editor(tab).clone();
            field.update(cx, |f, cx| f.restore("Not sent".into(), cx));
            let inbox = s.workspace.current().tabs()[0];
            assert_ne!(inbox, tab);
            s.command(Command::Close(inbox), w, cx);
            // What Find remembers about its conversations.
            s.message_changed((1, GENERAL));
            assert!(s.copies.holds(1));
        })
    });
    v.run_until_parked();
    let peer = v.cx.open_window(size(px(1440.), px(900.)), Shell::new);
    peer.update(&mut v.cx, |peer, _, cx| peer.join_desktop(Some(&s), cx))
        .unwrap();
    let without = |v: &mut VisualTestContext, id: &'static str| {
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                let mut profile = s.profile.read(cx).clone();
                profile.servers.retain(|server| server.id != id);
                s.set_profile(profile, cx).unwrap();
            })
        });
    };
    let rest = servers(&mut v, &s).1.into_iter().filter(|it| it.0 != "NB");
    let rest: Vec<_> = rest.collect();
    v.update(|_, cx| {
        let s = s.read(cx);
        assert!(s.unsaved_on("NB", cx) && !s.unsaved_on("RS", cx));
    });
    without(&mut v, "NB");
    // The window goes on with the first of the others.
    assert_eq!(servers(&mut v, &s), ("RS".into(), rest));
    v.update(|w, cx| w.draw(cx).clear(cx));
    let gone = |s: &Shell| {
        assert!(s.views.drafts.keys().all(|(slot, _)| *slot != 1));
        assert!(s.views.closed[1].is_empty() && !s.unsent());
        assert!(!s.copies.holds(1));
    };
    v.update(|w, cx| {
        gone(s.read(cx));
        assert!(!s.read(cx).snapshot(cx).unwrap().contains("NB"));
        // It is the search field of the server that is shown.
        assert!(s.read(cx).search.read(cx).placeholder.contains("Ridgeline"));
        assert!(w.focused(cx).is_some());
        // A menu from before can't lead there any more.
        s.update(cx, |s, cx| s.switch_server(1, w, cx));
        assert_eq!(s.read(cx).server, 0);
    });
    peer.update(&mut v.cx, |peer, _, _| gone(peer)).unwrap();

    // Whoever signs in again begins anew.
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.set_profile(Profile::default(), cx).unwrap();
            s.switch_server(1, w, cx);
            assert_eq!(s.workspace.root().leaves()[0].tabs().len(), 1);
        })
    });
    assert_eq!(servers(&mut v, &s).0, "NB");
}

/// A window that opens later starts with the sample's four servers.
#[test]
fn a_new_window_has_room_for_every_server_of_the_account() {
    let (mut v, first) = shell();
    v.update(|_, cx| {
        first.update(cx, |s, cx| {
            let mut profile = Profile::default();
            profile.servers.push(live("srv-5", "Harbor Works"));
            profile.servers.push(live("srv-6", "Quiet Pines"));
            s.join_desktop(None, cx);
            s.set_profile(profile, cx).unwrap();
        })
    });
    let window = v.cx.open_window(size(px(1440.), px(900.)), Shell::new);
    window
        .update(&mut v.cx, |s, w, cx| {
            s.join_desktop(Some(&first), cx);
            for server in [5, 4, 5] {
                s.switch_server(server, w, cx);
                // Both look up what is kept for each server.
                s.visit(DESIGN, false, true, false, w, cx);
                let tab = s.workspace.current().active();
                s.command(Command::Close(tab), w, cx);
                s.reopen_tab(w, cx);
                assert_eq!(s.design_len(), s.messages.len());
            }
        })
        .unwrap();
}

/// Every tab that is open somewhere has a view, and one of that server.
fn check_trees(s: &Shell) {
    let mut seen = std::collections::HashSet::new();
    for (server, workspace, ..) in s.trees() {
        for tab in workspace.root().leaves().iter().flat_map(|it| it.tabs()) {
            assert!(seen.insert(*tab), "{tab:?} is on two servers");
            assert!(s.views.tabs.contains_key(tab) && s.views.routes.contains_key(tab));
            if let Some(editor) = s.views.editors.get(tab) {
                assert_eq!(editor.draft.0, server, "{tab:?}");
            }
        }
    }
}

#[test]
fn another_server_going_live_leaves_the_one_on_screen_alone() {
    let (mut v, s) = shell();
    v.update(|w, cx| {
        s.update(cx, |s, cx| {
            s.switch_server(1, w, cx);
            s.visit(GENERAL, false, true, false, w, cx);
            s.switch_server(0, w, cx);
            check_trees(s);
        })
    });
    let shown = |v: &mut VisualTestContext| {
        v.update(|_, cx| {
            let s = s.read(cx);
            assert_eq!(s.server, 0);
            check_trees(s);
            s.workspace.snapshot(|tab| tab.0.to_string()).unwrap()
        })
    };
    let before = shown(&mut v);
    v.update(|_, cx| {
        s.update(cx, |s, cx| {
            let mut profile = Profile::default();
            profile.servers[1].live = true;
            s.set_profile(profile, cx).unwrap();
        })
    });
    v.run_until_parked();
    assert_eq!(shown(&mut v), before);
    // There and back, both with tabs that can be drawn.
    for server in [1, 0] {
        v.update(|w, cx| s.update(cx, |s, cx| s.switch_server(server, w, cx)));
        v.run_until_parked();
        v.update(|_, cx| {
            let s = s.read(cx);
            check_trees(s);
            let tab = s.workspace.current().active();
            assert_eq!(s.views.screens.contains_key(&tab), server == 1);
        });
    }
    assert_eq!(shown(&mut v), before);
}

#[test]
fn a_server_that_goes_live_loses_its_sample_tabs() {
    let (mut v, s) = shell();
    let go_live = |v: &mut VisualTestContext, s: &Entity<Shell>| {
        v.update(|_, cx| {
            s.update(cx, |s, cx| {
                let mut profile = Profile::default();
                profile.servers[0].live = true;
                s.set_profile(profile, cx).unwrap();
            })
        });
        v.run_until_parked();
    };
    let check = |v: &mut VisualTestContext, s: &Entity<Shell>| {
        // Focus moves while a frame is built, and shows in the next.
        v.update(|w, cx| w.draw(cx).clear(cx));
        v.update(|_, cx| {
            let s = s.read(cx);
            let tabs = s.workspace.current().tabs();
            assert_eq!(tabs.len(), 1);
            assert_eq!(s.columns(1400.).count, 1);
            assert!(s.views.screens.contains_key(&tabs[0]));
        });
        assert!(crate::tests::focused(v).starts_with("unavailable.view."));
        let page = tree(v).to_string();
        for sample in ["Theo Park", "Q3 roadmap", "Launch board"] {
            assert!(!page.contains(sample), "{sample}");
        }
    };
    let saved = v.update(|_, cx| s.read(cx).snapshot(cx).unwrap());
    go_live(&mut v, &s);
    check(&mut v, &s);
    // Neither does a layout from before bring them back.
    let (mut v, s) = shell();
    go_live(&mut v, &s);
    v.update(|w, cx| s.update(cx, |s, cx| assert!(s.restore_layout(&saved, w, cx))));
    v.run_until_parked();
    check(&mut v, &s);
}

#[test]
fn the_account_looks_as_present_as_it_says() {
    let (mut v, s) = shell();
    for (place, presence) in [
        Presence::Online,
        Presence::Away,
        Presence::DoNotDisturb,
        Presence::Offline,
    ]
    .into_iter()
    .enumerate()
    {
        let ink = v.update(|w, cx| {
            let ink = s.update(cx, |s, cx| {
                s.dismiss(w, cx);
                let mut profile = Profile::default();
                profile.account.presence = presence;
                s.set_profile(profile, cx).unwrap();
                // The directory has dots of its own.
                s.visit(BOARD, false, false, false, w, cx);
                let colors = s.colors();
                match presence {
                    Presence::Online => colors.success,
                    Presence::Away => colors.away,
                    Presence::DoNotDisturb => colors.danger,
                    Presence::Offline => colors.surface_1,
                }
            });
            Background::from(c(ink))
        });
        v.run_until_parked();
        assert!(label(&mut v, "account").contains(presence.name()));
        let account = v.debug_bounds("account").unwrap();
        let quads = v.update(|w, cx| {
            w.draw(cx).clear(cx);
            w.painted_quads()
        });
        let scale = v.update(|w, _| w.scale_factor());
        let inside = |bounds: Bounds<ScaledPixels>| {
            let (at, size) = (bounds.origin, bounds.size);
            let x = at.x.as_f32() + size.width.as_f32() / 2.;
            let y = at.y.as_f32() + size.height.as_f32() / 2.;
            account.contains(&point(px(x / scale), px(y / scale)))
        };
        let dot = quads
            .iter()
            .any(|quad| inside(quad.bounds) && quad.background == ink);
        assert!(dot, "{presence:?}");
        v.update(|w, cx| s.update(cx, |s, cx| s.open_menu(Menu::Account, None, w, cx)));
        v.run_until_parked();
        let page = tree(&mut v);
        let nodes = crate::tests::manifest::controls(&page);
        for item in 1..=4 {
            let on = if item == place + 1 { "True" } else { "False" };
            let id = format!("menu.{item}");
            assert_eq!(nodes[id.as_str()]["toggled"], on, "{presence:?} {item}");
        }
    }
}
