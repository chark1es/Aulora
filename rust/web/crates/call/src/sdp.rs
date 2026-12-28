//! The few lines of a session description that have to change, and which track
//! a received one is.

/// What Opus gets where the server suggests far more.
pub const VOICE: u32 = 48_000;
pub const SHARED_SOUND: u32 = 128_000;

/// One part for the session and one for each medium, with their line ends.
fn parts(sdp: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = sdp;
    while let Some(at) = rest.find("\nm=") {
        let (part, next) = rest.split_at(at + 1);
        found.push(part);
        rest = next;
    }
    found.push(rest);
    found
}

fn value<'a>(part: &'a str, name: &str) -> Option<&'a str> {
    part.lines().find_map(|line| line.strip_prefix(name))
}

/// The number that the part gives to Opus.
fn opus(part: &str) -> Option<&str> {
    part.lines().find_map(|line| {
        let (number, codec) = line.strip_prefix("a=rtpmap:")?.split_once(' ')?;
        codec
            .to_ascii_lowercase()
            .starts_with("opus/")
            .then_some(number)
    })
}

/// Sets one parameter of Opus in every audio part for which `choose` has a value.
fn set(sdp: &str, name: &str, choose: impl Fn(&str) -> Option<u32>) -> String {
    let mut changed = String::with_capacity(sdp.len() + 64);
    for part in parts(sdp) {
        let wanted = part
            .starts_with("m=audio")
            .then(|| Some((choose(value(part, "a=mid:")?)?, opus(part)?)))
            .flatten();
        let Some((number, payload)) = wanted else {
            changed.push_str(part);
            continue;
        };
        for line in part.split_inclusive('\n') {
            let parameters = line
                .strip_prefix("a=fmtp:")
                .and_then(|rest| rest.strip_prefix(payload)?.strip_prefix(' '));
            let Some(parameters) = parameters else {
                changed.push_str(line);
                continue;
            };
            changed.push_str("a=fmtp:");
            changed.push_str(payload);
            changed.push(' ');
            for parameter in parameters.trim_end().split(';') {
                let same = parameter
                    .trim()
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('='));
                if !same && !parameter.trim().is_empty() {
                    changed.push_str(parameter.trim());
                    changed.push(';');
                }
            }
            changed.push_str(name);
            changed.push('=');
            changed.push_str(&number.to_string());
            changed.push_str("\r\n");
        }
    }
    changed
}

/// The server allows 510 kbit/s for every sound, and Firefox takes it at its
/// word. `rates` has the sensible rate for each part that we send.
#[must_use]
pub fn limit_sound(answer: &str, rates: &[(String, u32)]) -> String {
    set(answer, "maxaveragebitrate", |mid| {
        rates
            .iter()
            .find(|(at, _)| at == mid)
            .map(|(_, rate)| *rate)
    })
}

/// A browser mixes stereo down unless its own answer asks for it.
#[must_use]
pub fn keep_stereo(answer: &str, offer: &str) -> String {
    let stereo: Vec<&str> = parts(offer)
        .into_iter()
        .filter(|part| part.starts_with("m=audio") && part.contains("sprop-stereo=1"))
        .filter_map(|part| value(part, "a=mid:"))
        .collect();
    if stereo.is_empty() {
        return answer.to_owned();
    }
    set(answer, "stereo", |mid| stereo.contains(&mid).then_some(1))
}

/// Which track of the server the browser reports. `named` comes from the offer
/// and is right even where a browser uses a part again. Then the track's own
/// name counts, and last the stream's, which is how Firefox is told.
#[must_use]
pub fn track<'a>(named: Option<&'a str>, id: &'a str, stream: &'a str) -> Option<&'a str> {
    let is_track = |name: &&str| name.starts_with("TR");
    named
        .filter(is_track)
        .or_else(|| Some(id).filter(is_track))
        .or_else(|| {
            stream
                .split_once('|')
                .map(|(_, track)| track)
                .filter(is_track)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "v=0\r\na=group:BUNDLE 0 1 2\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 111 0\r\na=mid:0\r\na=rtpmap:111 opus/48000/2\r\n\
        a=fmtp:111 minptime=10;useinbandfec=1;maxaveragebitrate=510000\r\na=rtpmap:0 PCMU/8000\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:1\r\na=rtpmap:96 VP8/90000\r\na=fmtp:96 x=1\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 109\r\na=mid:2\r\na=rtpmap:109 OPUS/48000/2\r\n\
        a=fmtp:109 maxaveragebitrate=510000; useinbandfec=1\r\n";

    #[test]
    fn every_sound_gets_its_own_rate_and_nothing_else_changes() {
        let rates = [("0".to_owned(), VOICE), ("2".to_owned(), SHARED_SOUND)];
        let expected = ANSWER
            .replacen("maxaveragebitrate=510000", "maxaveragebitrate=48000", 1)
            .replacen(
                "maxaveragebitrate=510000; useinbandfec=1",
                "useinbandfec=1;maxaveragebitrate=128000",
                1,
            );
        assert_eq!(limit_sound(ANSWER, &rates), expected);
    }

    #[test]
    fn parts_that_are_not_ours_stay_as_they_are() {
        assert_eq!(limit_sound(ANSWER, &[]), ANSWER);
        assert_eq!(limit_sound(ANSWER, &[("1".to_owned(), 1)]), ANSWER);
        assert_eq!(limit_sound("", &[("0".to_owned(), 1)]), "");
    }

    #[test]
    fn stereo_is_asked_for_only_where_it_is_offered() {
        let offer = ANSWER.replacen("; useinbandfec=1", ";sprop-stereo=1", 1);
        let answer = keep_stereo(ANSWER, &offer);
        assert_eq!(answer.matches("stereo=1").count(), 1);
        assert!(answer.ends_with("maxaveragebitrate=510000;useinbandfec=1;stereo=1\r\n"));
        assert_eq!(keep_stereo(ANSWER, ANSWER), ANSWER);
    }

    #[test]
    fn a_similar_parameter_is_not_the_same_one() {
        let sdp = "v=0\r\nm=audio 9 X 9\r\na=mid:0\r\na=rtpmap:9 opus/48000/2\r\na=fmtp:9 stereotype=1\r\n";
        let changed = set(sdp, "stereo", |_| Some(1));
        assert!(changed.ends_with("a=fmtp:9 stereotype=1;stereo=1\r\n"));
    }

    #[test]
    fn a_received_track_is_known_in_every_browser() {
        // Chromium, first use, and a part that is used again.
        assert_eq!(track(None, "TR_a", "PA_1|camera"), Some("TR_a"));
        assert_eq!(track(Some("TR_b"), "TR_a", "PA_1|camera"), Some("TR_b"));
        // Firefox makes up a name of its own for the track.
        assert_eq!(track(None, "{1-2}", "PA_1|TR_c"), Some("TR_c"));
        assert_eq!(track(None, "{1-2}", "PA_1"), None);
    }
}
