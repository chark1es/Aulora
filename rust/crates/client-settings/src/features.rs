//! The parts of Aulora that a workspace switches on, and what the server has to have for them.
//! All of them are off on a new server.

use aulora_api::{
    access::{Addon, UpdateSettings},
    connections::{Service, Setup, SetupLevel},
};

use crate::words::addon as name;

/// What someone gets by switching this on.
pub fn about(addon: Addon) -> &'static str {
    match addon {
        Addon::Kanban => "Tasks with checklists and work timers, on shared or private boards.",
        Addon::Notes => "Shared texts with folders, tags and all earlier versions.",
        Addon::ScheduledCalls => "Plan calls and invite people to them.",
        Addon::GuestCalls => {
            "Invite people without an account by link. They wait until someone lets them in, and \
             see nothing but the call."
        }
        Addon::Transcription => {
            "Write down what is said in calls. Everybody in the call sees that, and can keep their \
             own voice out of it."
        }
        Addon::Github => "People connect their own GitHub account and see its repositories.",
        Addon::Calendar => "People connect their own Google Calendar.",
        Addon::Drive => "People add files from their own Google Drive.",
    }
}

/// What a server says about itself. An app leaves out what it doesn't know yet, or what this
/// person may not ask. Nobody is told a reason that isn't certain.
#[derive(Clone, Copy, Debug, Default)]
pub struct Equipment<'a> {
    /// Whether `calls` is among the capabilities of the server.
    pub calls: Option<bool>,
    /// Whether the transcriber runs. `transcripts.settings` says so, also while they are off.
    pub transcriber: Option<bool>,
    /// From `connections.setup`, which only owners may ask.
    pub setups: Option<&'a [Setup]>,
}

const CALLS: &str = "This server isn’t set up for calls. Whoever runs it has to add LiveKit first.";
const TRANSCRIBER: &str =
    "The transcriber isn’t running. Whoever runs this server has to start it first.";

impl Equipment<'_> {
    /// Why this can’t work here yet. Then it can't be switched on, but still off.
    pub fn lacks(&self, addon: Addon) -> Option<String> {
        let service = match addon {
            Addon::Kanban | Addon::Notes => return None,
            Addon::ScheduledCalls | Addon::GuestCalls => return self.no_calls(),
            Addon::Transcription => {
                let transcriber = (self.transcriber == Some(false)).then(|| TRANSCRIBER.to_owned());
                return self.no_calls().or(transcriber);
            }
            Addon::Github => Service::Github,
            Addon::Calendar => Service::GoogleCalendar,
            Addon::Drive => Service::GoogleDrive,
        };
        let setup = self.setups?.iter().find(|setup| setup.service == service)?;
        let (name, detail) = (name(addon), &setup.detail);
        let ready = setup.level == SetupLevel::Ready;
        (!ready).then(|| format!("{name} isn’t ready on this server: {detail}"))
    }

    /// Also for the settings of calls.
    pub fn no_calls(&self) -> Option<String> {
        (self.calls == Some(false)).then(|| CALLS.to_owned())
    }
}

/// The most people in one call, as someone types it.
pub fn people_in_a_call(text: &str) -> Option<u32> {
    let count = text.trim().parse().ok()?;
    (2..=50).contains(&count).then_some(count)
}

/// Why [`people_in_a_call`] found nothing.
pub const PEOPLE_IN_A_CALL: &str = "Enter a number from 2 to 50.";

/// Leaves every setting of the workspace as it is.
pub const UNCHANGED: UpdateSettings = UpdateSettings {
    signup_enabled: None,
    invite_only: None,
    allowed_email_domains: None,
    voice_enabled: None,
    video_enabled: None,
    screen_share_enabled: None,
    pip_video_enabled: None,
    video_reduction_enabled: None,
    max_call_participants: None,
    audit_days: None,
    before_email_domains: None,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::ADDONS;

    fn setup(service: Service, level: SetupLevel) -> Setup {
        Setup {
            service,
            level,
            detail: "not set up".into(),
            source: None,
            missing: vec![],
            callback: String::new(),
            webhook: None,
            manage_url: None,
        }
    }

    #[test]
    fn a_reason_is_only_given_when_it_is_certain() {
        for addon in ADDONS {
            assert_eq!(Equipment::default().lacks(addon), None, "{addon:?}");
            assert!(about(addon).ends_with('.'));
        }
    }

    #[test]
    fn what_a_server_lacks_is_said_with_each_part_that_needs_it() {
        let setups = [
            setup(Service::Github, SetupLevel::Off),
            setup(Service::GoogleCalendar, SetupLevel::Incomplete),
            setup(Service::GoogleDrive, SetupLevel::Ready),
        ];
        let bare = Equipment {
            calls: Some(false),
            transcriber: Some(false),
            setups: Some(&setups),
        };
        let lacks = |equipment: Equipment<'_>| {
            let all = ADDONS
                .into_iter()
                .filter(|one| equipment.lacks(*one).is_some());
            all.collect::<Vec<_>>()
        };
        assert_eq!(
            lacks(bare),
            [
                Addon::ScheduledCalls,
                Addon::GuestCalls,
                Addon::Transcription,
                Addon::Github,
                Addon::Calendar,
            ]
        );
        let github = bare.lacks(Addon::Github);
        let words = "GitHub isn’t ready on this server: not set up";
        assert_eq!(github.as_deref(), Some(words));
        // Without calls nothing can be written down, so that comes first.
        assert_eq!(bare.lacks(Addon::Transcription), bare.no_calls());
        let calls = Equipment {
            calls: Some(true),
            ..bare
        };
        assert_eq!(calls.lacks(Addon::ScheduledCalls), None);
        assert_eq!(
            calls.lacks(Addon::Transcription).as_deref(),
            Some(TRANSCRIBER)
        );
    }

    #[test]
    fn a_call_has_two_to_fifty_people() {
        assert_eq!(people_in_a_call(" 12 "), Some(12));
        for bad in ["", "1", "51", "-3", "many", "2.5"] {
            assert_eq!(people_in_a_call(bad), None, "{bad}");
        }
    }
}
