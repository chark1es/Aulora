//! Who is in the call, who may be heard and seen, and what that means for the
//! server. It knows no browser.
//!
//! The server's list isn't believed alone: the page says which identities the
//! call has, and nobody else is ever subscribed to or told about.
use crate::{
    layers::step,
    signal::{self, Join, Member, Source, Speaker},
};

type Size = Option<(u32, u32)>;

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Here {
        who: String,
    },
    Gone {
        who: String,
    },
    On {
        who: String,
        source: Source,
    },
    /// Only for sound. A picture that is muted is off.
    Muted {
        who: String,
        source: Source,
    },
    Off {
        who: String,
        source: Source,
    },
    Speaking {
        who: String,
        level: f32,
    },
    Connection {
        who: String,
        quality: u8,
    },
}

/// What to tell the page and what to send to the server, in this order.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    pub news: Vec<News>,
    pub send: Vec<Vec<u8>>,
}

/// A picture that the page shows. Without a size it is out of sight.
struct View {
    who: String,
    source: Source,
    size: Size,
}

#[derive(Clone, PartialEq)]
struct Shown {
    who: String,
    sid: String,
    source: Source,
    muted: bool,
}

struct Following {
    sid: String,
    /// The size that the server was asked for.
    size: Option<Size>,
}

#[derive(Default)]
pub struct Room {
    me: Member,
    others: Vec<Member>,
    allowed: Vec<String>,
    views: Vec<View>,
    here: Vec<String>,
    shown: Vec<Shown>,
    following: Vec<Following>,
    speaking: Vec<String>,
    /// The next list has everybody, so whoever is missing has left.
    whole: bool,
}

impl Room {
    #[must_use]
    pub fn my_sid(&self) -> &str {
        &self.me.sid
    }

    /// The whole room after a new connection.
    pub fn join(&mut self, join: Join) -> Step {
        self.me = join.me;
        self.others = Vec::new();
        self.following = Vec::new();
        self.whole = false;
        for member in join.others {
            self.put(member);
        }
        let mut step = self.settle();
        let quiet = core::mem::take(&mut self.speaking).into_iter();
        step.news
            .extend(quiet.map(|who| News::Speaking { who, level: 0.0 }));
        step
    }

    /// The same connection goes on. What was asked for last may be lost, so all
    /// of it is asked for again.
    pub fn resume(&mut self) -> Step {
        self.whole = true;
        self.following.clear();
        self.settle()
    }

    /// The tracks that the page hears or sees now.
    #[must_use]
    pub fn subscribed(&self) -> Vec<&str> {
        self.following
            .iter()
            .map(|track| track.sid.as_str())
            .collect()
    }

    /// Whose track it is, as long as it is wanted.
    #[must_use]
    pub fn owner(&self, sid: &str) -> Option<(&str, Source)> {
        self.following.iter().find(|track| track.sid == sid)?;
        let shown = self.shown.iter().find(|track| track.sid == sid)?;
        Some((&shown.who, shown.source))
    }

    fn put(&mut self, member: Member) {
        if member.gone || member.identity == self.me.identity {
            // A late goodbye of an old connection says nothing about a new one.
            self.others.retain(|other| other.sid != member.sid);
            return;
        }
        match self
            .others
            .iter_mut()
            .find(|other| other.identity == member.identity)
        {
            Some(other) => *other = member,
            None => self.others.push(member),
        }
    }

    pub fn update(&mut self, members: Vec<Member>) -> Step {
        if core::mem::take(&mut self.whole) {
            self.others
                .retain(|other| members.iter().any(|member| member.sid == other.sid));
        }
        for member in members {
            self.put(member);
        }
        self.settle()
    }

    pub fn allow(&mut self, identities: Vec<String>) -> Step {
        self.allowed = identities;
        self.settle()
    }

    pub fn show(&mut self, who: &str, source: Source, size: Size) -> Step {
        let size = size.map(|(width, height)| (step(width), step(height)));
        match self
            .views
            .iter_mut()
            .find(|view| view.who == who && view.source == source)
        {
            Some(view) => view.size = size,
            None => self.views.push(View {
                who: who.to_owned(),
                source,
                size,
            }),
        }
        self.settle()
    }

    pub fn hide(&mut self, who: &str, source: Source) -> Step {
        self.views
            .retain(|view| view.who != who || view.source != source);
        self.settle()
    }

    /// `None` if the track isn't wanted at all.
    fn size(&self, track: &Shown) -> Option<Size> {
        let seen = |source| {
            self.views
                .iter()
                .find(|view| view.who == track.who && view.source == source)
        };
        match track.source {
            Source::Microphone => Some(None),
            // The sound of a share belongs to whoever has the share open.
            Source::ShareSound => seen(Source::Share).map(|_| None),
            source => seen(source).map(|view| view.size),
        }
    }

    /// Compares what is with what was told and asked for.
    fn settle(&mut self) -> Step {
        let mut news = Vec::new();
        let present = |other: &&Member| self.allowed.contains(&other.identity);
        let here: Vec<String> = self
            .others
            .iter()
            .filter(present)
            .map(|other| other.identity.clone())
            .collect();
        let shown: Vec<Shown> = self
            .others
            .iter()
            .filter(present)
            .flat_map(|other| {
                other.tracks.iter().map(|track| Shown {
                    who: other.identity.clone(),
                    sid: track.sid.clone(),
                    source: track.source,
                    muted: track.muted,
                })
            })
            .collect();
        for old in &self.shown {
            if !shown
                .iter()
                .any(|new| new.who == old.who && new.source == old.source)
            {
                news.push(News::Off {
                    who: old.who.clone(),
                    source: old.source,
                });
            }
        }
        for who in self.here.iter().filter(|who| !here.contains(who)) {
            news.push(News::Gone { who: who.clone() });
        }
        for who in here.iter().filter(|who| !self.here.contains(who)) {
            news.push(News::Here { who: who.clone() });
        }
        for new in shown.iter().filter(|new| !self.shown.contains(new)) {
            let (who, source) = (new.who.clone(), new.source);
            news.push(match (new.muted, source.is_video()) {
                (false, _) => News::On { who, source },
                (true, false) => News::Muted { who, source },
                (true, true) => News::Off { who, source },
            });
        }
        self.here = here;
        self.shown = shown;
        Step {
            news,
            send: self.follow(),
        }
    }

    fn follow(&mut self) -> Vec<Vec<u8>> {
        let wanted: Vec<(String, Source, Size)> = self
            .shown
            .iter()
            .filter_map(|track| Some((track.sid.clone(), track.source, self.size(track)?)))
            .collect();
        let mut send = Vec::new();
        let is_wanted = |sid: &str| wanted.iter().any(|(wanted, ..)| wanted == sid);
        let over: Vec<&str> = self
            .following
            .iter()
            .map(|track| track.sid.as_str())
            .filter(|sid| !is_wanted(sid))
            .collect();
        if !over.is_empty() {
            send.push(signal::subscribe(&over, false));
        }
        self.following.retain(|track| is_wanted(&track.sid));
        let fresh: Vec<&str> = wanted
            .iter()
            .map(|(sid, ..)| sid.as_str())
            .filter(|sid| !self.following.iter().any(|track| track.sid == *sid))
            .collect();
        if !fresh.is_empty() {
            send.push(signal::subscribe(&fresh, true));
        }
        for sid in fresh {
            self.following.push(Following {
                sid: sid.to_owned(),
                size: None,
            });
        }
        for (sid, source, size) in &wanted {
            let track = self.following.iter_mut().find(|track| track.sid == *sid);
            if let Some(track) = track
                && source.is_video()
                && track.size != Some(*size)
            {
                track.size = Some(*size);
                send.push(signal::picture(sid, *size));
            }
        }
        send
    }

    fn name(&self, sid: &str) -> Option<String> {
        if sid == self.me.sid {
            return Some(self.me.identity.clone());
        }
        let member = self.others.iter().find(|other| other.sid == sid)?;
        self.here
            .contains(&member.identity)
            .then(|| member.identity.clone())
    }

    /// The server sends only what changed. Somebody silent has the level 0.
    pub fn speakers(&mut self, speakers: Vec<Speaker>) -> Vec<News> {
        let mut news = Vec::new();
        for speaker in speakers {
            let level = if speaker.speaking { speaker.level } else { 0.0 };
            let Some(who) = self.name(&speaker.sid) else {
                continue;
            };
            let known = self.speaking.contains(&who);
            if level > 0.0 && !known {
                self.speaking.push(who.clone());
            } else if level <= 0.0 {
                self.speaking.retain(|other| *other != who);
                if !known {
                    continue;
                }
            }
            news.push(News::Speaking { who, level });
        }
        news
    }

    #[must_use]
    pub fn connections(&self, list: Vec<(String, u8)>) -> Vec<News> {
        list.into_iter()
            .filter_map(|(sid, quality)| {
                Some(News::Connection {
                    who: self.name(&sid)?,
                    quality,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::Track;

    fn track(sid: &str, source: Source) -> Track {
        Track {
            sid: sid.into(),
            source,
            muted: false,
        }
    }

    fn member(sid: &str, identity: &str, tracks: &[Track]) -> Member {
        Member {
            sid: sid.into(),
            identity: identity.into(),
            gone: false,
            tracks: tracks.to_vec(),
        }
    }

    /// B with everything, C with a microphone. Only B is in the call.
    fn room() -> (Room, Step) {
        let mut room = Room::default();
        room.allow(vec!["b".into()]);
        let step = room.join(Join {
            me: member("PA_a", "a", &[]),
            others: vec![
                member(
                    "PA_b",
                    "b",
                    &[
                        track("mic-b", Source::Microphone),
                        track("cam-b", Source::Camera),
                        track("share-b", Source::Share),
                        track("sound-b", Source::ShareSound),
                    ],
                ),
                member("PA_c", "c", &[track("mic-c", Source::Microphone)]),
            ],
            ..Join::default()
        });
        (room, step)
    }

    fn who(name: &str) -> String {
        name.into()
    }

    #[test]
    fn only_people_of_the_call_are_heard_and_told_about() {
        let (mut room, step) = room();
        assert_eq!(step.news[0], News::Here { who: who("b") });
        assert_eq!(step.news.len(), 5);
        assert_eq!(step.send, [signal::subscribe(&["mic-b"], true)]);
        assert_eq!(room.owner("mic-c"), None);

        let step = room.allow(vec!["b".into(), "c".into()]);
        assert_eq!(
            step.news,
            [
                News::Here { who: who("c") },
                News::On {
                    who: who("c"),
                    source: Source::Microphone
                }
            ]
        );
        assert_eq!(step.send, [signal::subscribe(&["mic-c"], true)]);

        // Whoever the page takes out is silent at once.
        let step = room.allow(vec!["c".into()]);
        assert_eq!(step.send, [signal::subscribe(&["mic-b"], false)]);
        assert_eq!(step.news.last(), Some(&News::Gone { who: who("b") }));
        assert_eq!(step.news.len(), 5);
    }

    #[test]
    fn pictures_come_only_in_the_size_in_which_they_are_shown() {
        let (mut room, _) = room();
        let step = room.show("b", Source::Camera, Some((300, 170)));
        assert_eq!(
            step.send,
            [
                signal::subscribe(&["cam-b"], true),
                signal::picture("cam-b", Some((320, 192)))
            ]
        );
        assert_eq!(
            room.show("b", Source::Camera, Some((310, 180))),
            Step::default()
        );
        assert_eq!(
            room.show("b", Source::Camera, Some((1280, 720))).send,
            [signal::picture("cam-b", Some((1280, 736)))]
        );
        // Out of sight for a moment, and then for good.
        assert_eq!(
            room.show("b", Source::Camera, None).send,
            [signal::picture("cam-b", None)]
        );
        assert_eq!(
            room.hide("b", Source::Camera).send,
            [signal::subscribe(&["cam-b"], false)]
        );
    }

    #[test]
    fn a_share_brings_its_sound_and_keeps_it_out_of_sight() {
        let (mut room, _) = room();
        let step = room.show("b", Source::Share, Some((640, 384)));
        assert_eq!(
            step.send[0],
            signal::subscribe(&["share-b", "sound-b"], true)
        );
        assert_eq!(step.send.len(), 2);
        assert_eq!(
            room.show("b", Source::Share, None).send,
            [signal::picture("share-b", None)]
        );
        assert_eq!(room.owner("sound-b"), Some(("b", Source::ShareSound)));
        let step = room.hide("b", Source::Share);
        assert_eq!(
            step.send,
            [signal::subscribe(&["share-b", "sound-b"], false)]
        );
    }

    #[test]
    fn a_picture_wanted_before_it_exists_comes_when_it_does() {
        let (mut room, _) = room();
        room.allow(vec!["b".into(), "c".into()]);
        assert_eq!(
            room.show("c", Source::Camera, Some((64, 64))),
            Step::default()
        );
        let camera = member("PA_c", "c", &[track("cam-c", Source::Camera)]);
        let step = room.update(vec![camera]);
        assert_eq!(step.send[0], signal::subscribe(&["mic-c"], false));
        assert_eq!(step.send[1], signal::subscribe(&["cam-c"], true));
        assert_eq!(step.send[2], signal::picture("cam-c", Some((64, 64))));
    }

    #[test]
    fn muting_is_told_and_keeps_the_subscription() {
        let (mut room, _) = room();
        let mut muted = member(
            "PA_b",
            "b",
            &[
                track("mic-b", Source::Microphone),
                track("cam-b", Source::Camera),
            ],
        );
        for track in &mut muted.tracks {
            track.muted = true;
        }
        let step = room.update(vec![muted]);
        assert!(step.news.contains(&News::Muted {
            who: who("b"),
            source: Source::Microphone
        }));
        assert!(step.news.contains(&News::Off {
            who: who("b"),
            source: Source::Camera
        }));
        assert_eq!(step.send, Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_new_connection_of_somebody_outlives_the_goodbye_of_the_old_one() {
        let (mut room, _) = room();
        let step = room.update(vec![member(
            "PA_b2",
            "b",
            &[track("mic-b2", Source::Microphone)],
        )]);
        assert!(!step.news.contains(&News::Gone { who: who("b") }));
        assert!(step.news.contains(&News::On {
            who: who("b"),
            source: Source::Microphone
        }));
        let late = Member {
            gone: true,
            ..member("PA_b", "b", &[])
        };
        assert_eq!(room.update(vec![late]), Step::default());
        let gone = Member {
            gone: true,
            ..member("PA_b2", "b", &[])
        };
        assert!(
            room.update(vec![gone])
                .news
                .contains(&News::Gone { who: who("b") })
        );
    }

    #[test]
    fn a_restart_tells_nothing_about_people_who_are_still_there() {
        let (mut room, _) = room();
        room.speakers(vec![Speaker {
            sid: "PA_b".into(),
            level: 0.5,
            speaking: true,
        }]);
        let step = room.join(Join {
            me: member("PA_a2", "a", &[]),
            others: vec![member("PA_b", "b", &[track("mic-b", Source::Microphone)])],
            ..Join::default()
        });
        let off = |source| News::Off {
            who: who("b"),
            source,
        };
        let quiet = News::Speaking {
            who: who("b"),
            level: 0.0,
        };
        assert_eq!(
            step.news,
            [
                off(Source::Camera),
                off(Source::Share),
                off(Source::ShareSound),
                quiet
            ]
        );
        assert_eq!(
            step.send,
            [signal::subscribe(&["mic-b"], true)],
            "asked for again"
        );
        assert_eq!(room.my_sid(), "PA_a2");
    }

    #[test]
    fn whoever_left_during_a_loss_is_noticed_after_it() {
        let (mut room, _) = room();
        room.show("b", Source::Camera, Some((320, 192)));
        let step = room.resume();
        assert_eq!(step.news, []);
        assert_eq!(step.send[0], signal::subscribe(&["mic-b", "cam-b"], true));
        assert_eq!(step.send[1], signal::picture("cam-b", Some((320, 192))));
        assert_eq!(room.subscribed(), ["mic-b", "cam-b"]);
        let step = room.update(vec![member("PA_a", "a", &[])]);
        assert_eq!(step.news.last(), Some(&News::Gone { who: who("b") }));
        // Later lists have only what changed.
        room.update(vec![member("PA_b", "b", &[])]);
        assert_eq!(room.update(vec![]), Step::default());
    }

    #[test]
    fn my_own_tracks_are_never_played_to_me() {
        let (mut room, _) = room();
        room.allow(vec!["a".into(), "b".into()]);
        let step = room.update(vec![member(
            "PA_a",
            "a",
            &[track("mic-a", Source::Microphone)],
        )]);
        assert_eq!(step, Step::default());
        // Nor those of an older connection of mine.
        let step = room.update(vec![member(
            "PA_old",
            "a",
            &[track("mic-o", Source::Microphone)],
        )]);
        assert_eq!(step, Step::default());
    }

    #[test]
    fn speakers_are_told_by_name_and_only_when_they_change() {
        let (mut room, _) = room();
        let speaker = |sid: &str, level, speaking| Speaker {
            sid: sid.into(),
            level,
            speaking,
        };
        let loud = room.speakers(vec![speaker("PA_b", 0.5, true), speaker("PA_c", 0.9, true)]);
        assert_eq!(
            loud,
            [News::Speaking {
                who: who("b"),
                level: 0.5
            }]
        );
        assert_eq!(
            room.speakers(vec![speaker("PA_a", 0.2, true)]).len(),
            1,
            "me too"
        );
        let quiet = vec![speaker("PA_b", 0.5, false)];
        assert_eq!(
            room.speakers(quiet.clone()),
            [News::Speaking {
                who: who("b"),
                level: 0.0
            }]
        );
        assert_eq!(room.speakers(quiet), []);
        assert_eq!(
            room.connections(vec![("PA_b".into(), 3), ("PA_c".into(), 1)]),
            [News::Connection {
                who: who("b"),
                quality: 3
            }]
        );
    }
}
