//! Where a notice leads, what a page shows, and when a device is quiet. Nothing here needs a
//! browser.
use aulora_api::notifications::{NoticeKind, Woken};
use aulora_api_client::{Name, Route, Section};
use aulora_client_notices::{Place, Settings};

const DAY: i64 = 24 * 60 * 60 * 1000;
/// For how long the service worker knows the quiet times. Every visit works them out again.
const AHEAD: i64 = 28 * DAY;

/// The address of a place. Nothing if this client has none for it.
pub fn route(place: &Place) -> Option<Route> {
    Some(match place {
        // One in a thread opens the thread there: see `Room::go_to`.
        Place::Channel {
            channel,
            message: Some(message),
        }
        | Place::Thread {
            channel,
            message: Some(message),
            ..
        } => Route::Message {
            channel: channel.clone(),
            message: message.clone(),
        },
        Place::Channel { channel, .. } => Route::Channel(channel.clone()),
        Place::Thread {
            channel, thread, ..
        } => Route::Thread {
            channel: channel.clone(),
            root: thread.clone(),
        },
        Place::Call { call, .. } => Route::Call(call.clone()),
        Place::Meeting { meeting } => Route::Meeting(meeting.clone()),
        Place::Card {
            board: Some(board),
            card,
        } => Route::Card {
            board: board.clone(),
            card: card.clone(),
        },
        Place::Card { .. } => Route::Boards,
        Place::Review { repository, number } => {
            let (owner, name) = repository.split_once('/')?;
            Route::Pull {
                owner: Name::new(owner)?,
                name: Name::new(name)?,
                number: u32::try_from(*number).ok()?,
            }
        }
        Place::Connections => Route::Settings(Section::new("connections")),
        Place::File { file } => Route::File(file.clone()),
        Place::ForYou => Route::ForYou,
        Place::Own { route } => Route::parse(route)?,
    })
}

/// What is in front of whoever has this address open. `covered` says that the messages of the
/// channel aren't on screen, because a thread or the list of people takes their place there.
pub fn places(route: &Route, covered: bool) -> Vec<Place> {
    let channel = |channel: &aulora_api::Id| {
        (!covered).then(|| Place::Channel {
            channel: channel.clone(),
            message: None,
        })
    };
    match route {
        Route::Channel(id) | Route::Message { channel: id, .. } => {
            channel(id).into_iter().collect()
        }
        // The thread is beside its channel, or in its place.
        Route::Thread { channel: id, root } => {
            let thread = Place::Thread {
                channel: id.clone(),
                thread: root.clone(),
                message: None,
            };
            channel(id).into_iter().chain([thread]).collect()
        }
        Route::Call(call) => vec![Place::Call {
            call: call.clone(),
            channel: None,
        }],
        Route::Meeting(meeting) => vec![Place::Meeting {
            meeting: meeting.clone(),
        }],
        Route::Card { board, card } => vec![Place::Card {
            board: Some(board.clone()),
            card: card.clone(),
        }],
        Route::File(file) => vec![Place::File { file: file.clone() }],
        Route::ForYou => vec![Place::ForYou],
        _ => vec![],
    }
}

/// Where a wake leads that no page has seen. A card's board has to be asked for first.
pub fn woken(woken: &Woken) -> Option<Route> {
    let subject = woken.subject.clone();
    Some(match woken.kind {
        NoticeKind::Message => Route::Message {
            channel: woken.channel.clone()?,
            message: subject,
        },
        NoticeKind::Ring | NoticeKind::MissedCall => Route::Call(subject),
        NoticeKind::Meeting => Route::Meeting(subject),
        // Nobody is woken because of a file.
        NoticeKind::Card | NoticeKind::File => return None,
        NoticeKind::Review => Route::GitHub,
        NoticeKind::Connection => Route::Settings(Section::new("connections")),
    })
}

/// When this device is quiet from now on, each with its beginning and its end.
pub fn quiet(settings: &Settings, now: i64, zone: i32) -> Vec<(i64, i64)> {
    let mut times = vec![];
    let mut at = now;
    while at < now + AHEAD {
        let Some(next) = settings.next_change(at, zone).filter(|next| *next > at) else {
            break;
        };
        if settings.quiet_until(at, zone).is_some() {
            times.push((at, next));
        }
        at = next;
    }
    times
}

/// Minutes after midnight, as a field for a time has them.
pub fn clock(text: &str) -> Option<u16> {
    let (hours, minutes) = text.split_once(':')?;
    let part = |text: &str, most: u16| text.parse().ok().filter(|own: &u16| *own < most);
    // Some browsers add seconds.
    Some(part(hours, 24)? * 60 + part(minutes.get(..2)?, 60)?)
}

pub fn written(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;
    use aulora_client_notices::Hours;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    #[test]
    fn a_notice_leads_to_the_place_that_it_is_about() {
        let path = |place: Place| route(&place).map(|route| route.to_string());
        let message = Place::Channel {
            channel: id("c1"),
            message: Some(id("m1")),
        };
        assert_eq!(path(message).unwrap(), "/chat/c1/message/m1");
        let thread = |message: Option<&str>| Place::Thread {
            channel: id("c1"),
            thread: id("m1"),
            message: message.map(id),
        };
        assert_eq!(path(thread(Some("m2"))).unwrap(), "/chat/c1/message/m2");
        assert_eq!(path(thread(None)).unwrap(), "/chat/c1/thread/m1");
        let card = Place::Card {
            board: Some(id("b1")),
            card: id("k1"),
        };
        assert_eq!(path(card).unwrap(), "/board/b1/card/k1");
        let review = |repository: &str| Place::Review {
            repository: repository.into(),
            number: 7,
        };
        assert_eq!(
            path(review("octo/trail")).unwrap(),
            "/github/octo/trail/pull/7"
        );
        assert_eq!(path(review("nothing")), None);
        assert_eq!(path(Place::Connections).unwrap(), "/settings/connections");
    }

    #[test]
    fn whoever_reads_a_thread_sees_its_channel_too() {
        let seen = |path: &str| places(&Route::parse(path).unwrap(), false);
        assert_eq!(seen("/chat/c1/thread/m1").len(), 2);
        assert_eq!(seen("/chat/c1/message/m1"), seen("/chat/c1"));
        assert!(seen("/settings").is_empty());
        // On a narrow page the thread stands there alone.
        let covered = |path: &str| places(&Route::parse(path).unwrap(), true);
        assert!(matches!(
            covered("/chat/c1/thread/m1")[..],
            [Place::Thread { .. }]
        ));
        assert!(covered("/chat/c1").is_empty());
    }

    #[test]
    fn a_wake_leads_somewhere_unless_the_server_has_to_be_asked() {
        let to = |kind, channel: Option<&str>| {
            let channel = channel.map(id);
            woken(&Woken {
                wake: id("w"),
                kind,
                subject: id("s"),
                channel,
                at: 0,
            })
            .map(|route| route.to_string())
        };
        let message = to(NoticeKind::Message, Some("c1"));
        assert_eq!(message.unwrap(), "/chat/c1/message/s");
        assert_eq!(to(NoticeKind::Message, None), None);
        assert_eq!(to(NoticeKind::MissedCall, None).unwrap(), "/calls/s");
        assert_eq!(to(NoticeKind::Card, None), None);
    }

    #[test]
    fn the_worker_gets_the_nights_and_a_pause() {
        const HOUR: i64 = 60 * 60 * 1000;
        // Monday, 4 January 2027, at midnight in UTC.
        const MONDAY: i64 = 1_799_020_800_000;
        assert!(quiet(&Settings::default(), MONDAY, 0).is_empty());
        let pause = Settings {
            paused_until: Some(MONDAY + HOUR),
            ..Settings::default()
        };
        assert_eq!(quiet(&pause, MONDAY, 0), [(MONDAY, MONDAY + HOUR)]);
        let nights = Settings {
            hours: Hours {
                on: true,
                ..Hours::default()
            },
            ..Settings::default()
        };
        let times = quiet(&nights, MONDAY + 12 * HOUR, 0);
        assert_eq!(times[0], (MONDAY + 22 * HOUR, MONDAY + 32 * HOUR));
        assert_eq!(times.len(), 28);
    }

    #[test]
    fn a_time_is_read_as_a_field_writes_it() {
        assert_eq!(
            (clock("22:00"), clock("07:30:00")),
            (Some(1_320), Some(450))
        );
        for bad in ["", "22", "24:00", "7:5", "7:60", "a:00"] {
            assert_eq!(clock(bad), None, "{bad}");
        }
        assert_eq!(written(450), "07:30");
    }
}
