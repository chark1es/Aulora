//! What each field is at the server, and how it is saved.

use aulora_account::{Account, Accounts, Now};
use aulora_api::{
    Command, Id,
    access::{
        GetOverrides, GetSettings, Override, Permissions, RenameCategory, Scope, SetNickname,
        SetOverrides, SetRolePermissions, Target, UpdateChannel, UpdateRole, UpdateSettings,
        UpdateWorkspace,
    },
    administration::{self, ChangeOverrides, GetEnvironment, GetOverview, SetStorage},
    bots::{Bot, Bots, File, GetGrants, GetSource, Granted, SaveFiles, SetGrants, UpdateBot},
    identity::{
        self, ChangeMail, ChangeSettings, GetMailSettings, GetSignInSettings, MailProvider, Tls,
    },
    people::{GetProfile, GetStatus, Profile, SetBio, SetName, SetStatusText},
    transcripts::{self, ChangeTranscription, GetTranscriptionSettings, TestSummaries},
};
use aulora_api_client::{Secret, sign_in::Request};
use aulora_client_calls::transcript::retention;
use aulora_client_settings::features::{PEOPLE_IN_A_CALL, people_in_a_call};

use crate::{
    Field, Grants, Page, Settings, Step, UNCHANGED, Why, acts::Act, careful::WAIT, making::Then,
    parse_rights, words,
};

const MEANWHILE: &str = "Somebody else has changed this since you began. Choose which one to keep, \
    then save again.";
const NUMBER: &str = "Enter a whole number.";
const DAYS: &str = "Enter a number of days, or 0 to keep the log forever.";
const BYTES: &str = "Enter a size such as 25 MB or 2 GiB. 0 means no limit.";
const RELAY: &str = "Choose how mail is sent first.";
const ANSWERS: &str = "The service answers.";
/// The address of OpenRouter never changes, so nobody has to type it.
const OPENROUTER: &str = "https://openrouter.ai/api/v1";
/// A bot can be everywhere that its rights reach.
pub const EVERYWHERE: &str = "*";

/// A field and its new text.
type Change = (Field, String);

fn tls(tls: Tls) -> &'static str {
    match tls {
        Tls::Implicit => "implicit",
        Tls::Starttls => "starttls",
        Tls::None => "none",
    }
}

fn writer(provider: transcripts::Provider) -> &'static str {
    match provider {
        transcripts::Provider::Openrouter => "openrouter",
        transcripts::Provider::OpenaiCompatible => "other",
    }
}

fn target(field: &Field) -> Option<Target> {
    match field {
        Field::ForRole(role) => Some(Target::Role(role.clone())),
        Field::ForMember(user) => Some(Target::Member(user.clone())),
        _ => None,
    }
}

fn list(text: &str) -> Vec<String> {
    let words = text.split(|c: char| c == ',' || c == ';' || c.is_whitespace());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_owned).collect()
}

fn places(granted: &Granted) -> String {
    let Some(channels) = &granted.channels else {
        return EVERYWHERE.to_owned();
    };
    let ids: Vec<&str> = channels.iter().map(Id::as_str).collect();
    ids.join(" ")
}

impl Settings {
    /// What the server has. Nothing until it is known.
    pub(crate) fn current(&self, account: &Account, page: &Page, field: &Field) -> Option<String> {
        let lists = &account.lists;
        match (page, field) {
            (Page::Profile, Field::Name) => Some(self.me()?.name.clone()),
            (Page::Profile, Field::About) => {
                let profile = self.profile(&account.kept.user)?;
                Some(profile.bio.clone().unwrap_or_default())
            }
            (Page::Profile, Field::Status | Field::StatusUntil) => {
                let text = self.answer(&GetStatus {}).value?.presence.text.as_ref();
                Some(match field {
                    Field::Status => text.map(|text| text.text.clone()).unwrap_or_default(),
                    _ => number(text.and_then(|text| text.until)),
                })
            }
            (Page::Person(user), Field::Name) => {
                let member = self.profile(user)?.person.member.as_ref()?;
                Some(member.nickname.clone().unwrap_or_default())
            }
            (Page::Workspace, Field::Name) => Some(lists.workspace()?.name.clone()),
            (Page::Workspace, Field::About) => Some(lists.workspace()?.description.clone()),
            (Page::Workspace, _) => {
                let settings = self.answer(&GetSettings {}).value?;
                match field {
                    Field::Domains => Some(settings.allowed_email_domains.join(", ")),
                    Field::CallLimit => Some(settings.max_call_participants.to_string()),
                    Field::AuditDays => Some(number(settings.audit_days)),
                    _ => None,
                }
            }
            (Page::Channel(id), Field::Name) => lists.channel(id)?.name.clone(),
            (Page::Channel(id), Field::About) => {
                Some(lists.channel(id)?.topic.clone().unwrap_or_default())
            }
            (Page::Category(id), Field::Name) => {
                let mut all = lists.categories().iter();
                Some(all.find(|one| one.id == *id)?.name.clone())
            }
            (Page::Channel(_) | Page::Category(_), _) => {
                let overrides = self.overrides(page)?;
                Some(Grants::of(overrides, &target(field)?).text())
            }
            (Page::Role(id), _) => {
                let role = lists.roles().iter().find(|role| role.id == *id)?;
                match field {
                    Field::Name => Some(role.name.clone()),
                    Field::Color => Some(role.color.clone().unwrap_or_default()),
                    Field::Rights => Some(role.permissions.bits().to_string()),
                    _ => None,
                }
            }
            (Page::Bot(id), Field::File(path)) => {
                let (bot, revision) = (id.clone(), None);
                let source = self.answer(&GetSource { bot, revision }).value?;
                let file = source.files.iter().find(|file| file.path == *path)?;
                Some(file.content.clone())
            }
            (Page::Bot(id), _) => {
                let bot = self.bot(id)?;
                match field {
                    Field::Name => Some(bot.name.clone()),
                    Field::About => Some(bot.description.clone().unwrap_or_default()),
                    Field::Rights => Some(bot.grants.bits().to_string()),
                    Field::Places => Some(places(self.granted(&bot.id)?)),
                    _ => None,
                }
            }
            (Page::Storage, _) => {
                let storage = &self.answer(&GetOverview {}).value?.storage;
                match field {
                    Field::Quota => Some(words::bytes(storage.quota_bytes)),
                    Field::LargestUpload => Some(words::bytes(storage.largest_upload())),
                    _ => None,
                }
            }
            (Page::Variables, Field::Variable(key)) => {
                let mut all = self.answer(&GetEnvironment {}).value?.variables.iter();
                let variable = all.find(|one| one.key == *key)?;
                Some(variable.value.clone().unwrap_or_default())
            }
            (Page::SignIn, Field::Variable(key)) => {
                let mut all = self.answer(&GetSignInSettings {}).value?.settings.iter();
                let setting = all.find(|one| one.key == *key)?;
                Some(setting.value.clone().unwrap_or_default())
            }
            (Page::Transcripts, _) => {
                let found = self.answer(&GetTranscriptionSettings {}).value?;
                match field {
                    Field::Provider => Some(writer(found.provider).into()),
                    Field::Address => Some(found.base_url.clone()),
                    Field::Model => Some(found.model.clone()),
                    Field::Language => Some(found.language.clone().unwrap_or_default()),
                    Field::Style => Some(found.style.clone().unwrap_or_default()),
                    Field::KeptDays => Some(found.retention_days.to_string()),
                    _ => None,
                }
            }
            (Page::Mail, _) => {
                let mail = self.answer(&GetMailSettings {}).value?;
                match field {
                    Field::Provider => Some(match mail.provider {
                        Some(MailProvider::Smtp) => "smtp".into(),
                        Some(MailProvider::Resend) => "resend".into(),
                        None => String::new(),
                    }),
                    Field::Sender => Some(mail.sender.clone()),
                    Field::Host => Some(mail.host.clone()),
                    Field::Port => Some(mail.port.to_string()),
                    Field::Tls => Some(tls(mail.tls).into()),
                    Field::Username => Some(mail.username.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn profile(&self, user: &Id) -> Option<&Profile> {
        self.answer(&GetProfile { user: user.clone() }).value
    }

    pub fn bot(&self, bot: &Id) -> Option<&Bot> {
        let mut all = self.answer(&Bots {}).value?.iter();
        all.find(|one| one.id == *bot)
    }

    fn granted(&self, bot: &Id) -> Option<&Granted> {
        self.answer(&GetGrants { bot: bot.clone() }).value
    }

    /// The overrides of the channel or category that this page is about.
    pub fn overrides(&self, page: &Page) -> Option<&Vec<Override>> {
        let scope = scope(page)?;
        self.answer(&GetOverrides { scope }).value
    }

    /// Sends everything that isn't saved on this page. What is wrong with it is in
    /// [`Settings::problem`], and then nothing was sent.
    pub fn save(&mut self, accounts: &mut Accounts, page: &Page, now: Now) -> Step {
        let changed = self.changed(page);
        self.save_some(accounts, page, &changed, now)
    }

    /// The same for these fields only, for a view that shows a part of the page. What someone
    /// left unsaved in another part isn't sent without them seeing it.
    pub fn save_some(
        &mut self,
        accounts: &mut Accounts,
        page: &Page,
        fields: &[Field],
        now: Now,
    ) -> Step {
        let Some(account) = accounts.account(self.number) else {
            return Step::default();
        };
        let mut changed = self.changed(page);
        changed.retain(|field| fields.contains(field));
        let written = |field: &Field| self.field(account, page, field);
        if changed
            .iter()
            .any(|field| written(field).meanwhile.is_some())
        {
            return self.refuse(accounts, page, MEANWHILE, now);
        }
        let changes: Vec<Change> = changed
            .into_iter()
            .map(|field| {
                let text = written(&field).text;
                (field, text)
            })
            .collect();
        if changes.is_empty() {
            return self.finish(accounts, Step::default(), now);
        }
        match self.acts(account, page, &changes) {
            Ok(acts) => self.start(accounts, acts, now),
            Err(why) => self.refuse(accounts, page, why, now),
        }
    }

    /// The commands that save these texts, or what is wrong with one of them.
    fn acts(&self, account: &Account, page: &Page, changes: &[Change]) -> Result<Vec<Act>, String> {
        let loading = || Why::Unknown.message();
        let text = |field: &Field| {
            let mut own = changes.iter().filter(|(changed, _)| changed == field);
            own.next().map(|(_, text)| text.clone())
        };
        // Also if it isn't changed.
        let whole = |field: &Field| {
            let now = || self.current(account, page, field);
            text(field).or_else(now).ok_or_else(loading)
        };
        let some = |fields: &[Field]| -> Vec<Change> {
            let own = changes.iter().filter(|(field, _)| fields.contains(field));
            own.cloned().collect()
        };
        // What they changed it from. If the server has something else by now, it says so.
        let seen = |field: &Field| {
            text(field)?;
            let draft = self.drafts.get(page, field);
            let base = draft.and_then(|draft| draft.base.clone());
            base.or_else(|| self.current(account, page, field))
        };
        let mut acts = vec![];
        let mut add = |act: Act, saves: Vec<Change>| {
            if !saves.is_empty() {
                acts.push(act.saving(saves));
            }
        };
        match page {
            Page::Profile => {
                if let Some(name) = text(&Field::Name) {
                    add(Act::command(page, SetName { name }), some(&[Field::Name]));
                }
                if let Some(bio) = text(&Field::About) {
                    // It could replace a text that they have never seen.
                    self.current(account, page, &Field::About)
                        .ok_or_else(loading)?;
                    add(Act::command(page, SetBio { bio }), some(&[Field::About]));
                }
                let both = [Field::Status, Field::StatusUntil];
                let saves = some(&both);
                if !saves.is_empty() {
                    let text = whole(&Field::Status)?.trim().to_owned();
                    let until = optional(&whole(&Field::StatusUntil)?)?;
                    let text = (!text.is_empty()).then_some(text);
                    let until = until.filter(|_| text.is_some());
                    add(Act::command(page, SetStatusText { text, until }), saves);
                }
            }
            Page::Person(user) => {
                let nickname = text(&Field::Name).map(|name| name.trim().to_owned());
                let command = SetNickname {
                    user: user.clone(),
                    nickname: nickname.filter(|name| !name.is_empty()),
                    before: seen(&Field::Name),
                };
                add(Act::command(page, command), some(&[Field::Name]));
            }
            Page::Workspace => {
                let command = UpdateWorkspace {
                    name: text(&Field::Name),
                    before_name: seen(&Field::Name),
                    description: text(&Field::About),
                    before_description: seen(&Field::About),
                    icon_seed: None,
                };
                let saves = some(&[Field::Name, Field::About]);
                add(Act::command(page, command), saves);
                let limit = text(&Field::CallLimit);
                let limit = limit.map(|text| people_in_a_call(&text).ok_or(PEOPLE_IN_A_CALL));
                let days = text(&Field::AuditDays).map(|text| whole_number(&text, DAYS));
                let command = UpdateSettings {
                    allowed_email_domains: text(&Field::Domains).map(|text| list(&text)),
                    before_email_domains: seen(&Field::Domains).map(|text| list(&text)),
                    max_call_participants: limit.transpose()?,
                    audit_days: days.transpose()?,
                    ..UNCHANGED
                };
                let saves = some(&[Field::Domains, Field::CallLimit, Field::AuditDays]);
                add(Act::command(page, command), saves);
            }
            Page::Channel(channel) => {
                let command = UpdateChannel {
                    channel: channel.clone(),
                    name: text(&Field::Name),
                    before_name: seen(&Field::Name),
                    topic: text(&Field::About),
                    before_topic: seen(&Field::About),
                };
                let saves = some(&[Field::Name, Field::About]);
                add(Act::command(page, command), saves);
            }
            Page::Category(category) => {
                if let Some(name) = text(&Field::Name) {
                    let category = category.clone();
                    let before = seen(&Field::Name);
                    let command = RenameCategory {
                        category,
                        name,
                        before,
                    };
                    add(Act::command(page, command), some(&[Field::Name]));
                }
            }
            Page::Role(role) => {
                let command = UpdateRole {
                    role: role.clone(),
                    name: text(&Field::Name),
                    before_name: seen(&Field::Name),
                    color: text(&Field::Color).map(|color| color.trim().to_owned()),
                    before_color: seen(&Field::Color),
                    hoisted: None,
                    mentionable: None,
                };
                let saves = some(&[Field::Name, Field::Color]);
                add(Act::command(page, command), saves);
                let saves = some(&[Field::Rights]);
                if !saves.is_empty() {
                    // They go over the ones that are known now, with what others did to them.
                    let now = self.current(account, page, &Field::Rights);
                    let command = SetRolePermissions {
                        role: role.clone(),
                        permissions: self.merged_rights(account, page).ok_or_else(loading)?,
                        before: now.as_deref().and_then(parse_rights),
                    };
                    add(Act::command(page, command), saves);
                }
            }
            Page::Storage => {
                let read = |field: Field| {
                    let bytes = words::parse_bytes(&whole(&field)?);
                    bytes.ok_or_else(|| BYTES.to_owned())
                };
                let command = SetStorage {
                    quota_bytes: read(Field::Quota)?,
                    max_upload_bytes: read(Field::LargestUpload)?,
                };
                add(Act::command(page, command), changes.to_vec());
            }
            Page::Variables => {
                let change = ChangeOverrides {
                    set: variables(changes),
                    clear: vec![],
                };
                let request = Request::post(administration::path::SETTINGS, &change);
                add(Act::request(page, request), changes.to_vec());
            }
            Page::SignIn => {
                let change = ChangeSettings {
                    set: variables(changes),
                    ..ChangeSettings::default()
                };
                let request = Request::post(identity::path::SETTINGS, &change);
                add(Act::request(page, request), changes.to_vec());
            }
            Page::Mail => add(self.mail(account, None, None)?, changes.to_vec()),
            Page::Transcripts => add(self.transcripts(account, None)?, changes.to_vec()),
            Page::Bot(bot) => {
                let command = UpdateBot {
                    bot: bot.clone(),
                    name: text(&Field::Name),
                    before_name: seen(&Field::Name),
                    description: text(&Field::About),
                    before_description: seen(&Field::About),
                };
                let saves = some(&[Field::Name, Field::About]);
                add(Act::command(page, command), saves);
                let saves = some(&[Field::Rights, Field::Places]);
                if !saves.is_empty() {
                    let places = whole(&Field::Places)?;
                    let ids = || list(&places).into_iter().filter_map(Id::new).collect();
                    let before = self.bot(bot).zip(self.granted(bot));
                    let before = before.map(|(now, granted)| Granted {
                        grants: now.grants,
                        channels: granted.channels.clone(),
                    });
                    let command = SetGrants {
                        bot: bot.clone(),
                        grants: self.merged_rights(account, page).ok_or_else(loading)?,
                        channels: (places != EVERYWHERE).then(ids),
                        before,
                    };
                    add(Act::command(page, command), saves);
                }
                let is_file = |(field, _): &&Change| matches!(field, Field::File(_));
                let saves: Vec<Change> = changes.iter().filter(is_file).cloned().collect();
                let files = saves.iter().filter_map(|(field, content)| match field {
                    Field::File(path) => Some(File {
                        path: path.clone(),
                        content: content.clone(),
                    }),
                    _ => None,
                });
                let files: Vec<File> = files.collect();
                if !files.is_empty() {
                    let question = GetSource {
                        bot: bot.clone(),
                        revision: None,
                    };
                    let source = self.answer(&question);
                    let source = source.value.ok_or_else(loading)?;
                    let base = source.revision.revision;
                    let command = SaveFiles {
                        bot: bot.clone(),
                        files,
                        delete: vec![],
                        language: None,
                        base: Some(base),
                    };
                    let act = Act::command(page, command);
                    // Its base has to have what was saved before it, or it would be refused.
                    let is_old = self.files_at.get(page).is_some_and(|saved| base < *saved);
                    let again = self.under_way().any(|other| other.is_same(&act));
                    if !again && (is_old || self.is_doing(page, SaveFiles::NAME)) {
                        return Err(WAIT.into());
                    }
                    add(act, saves);
                }
            }
            _ => {}
        }
        // All of them in one command, because each replaces the whole list.
        if let Some(scope) = scope(page) {
            let is_one = |(field, _): &&Change| target(field).is_some();
            let saves: Vec<Change> = changes.iter().filter(is_one).cloned().collect();
            if !saves.is_empty() {
                let overrides = self.merged_overrides(page, &saves).ok_or_else(loading)?;
                let command = SetOverrides {
                    scope,
                    overrides,
                    before: self.overrides(page).cloned(),
                };
                add(Act::command(page, command), saves);
            }
        }
        Ok(acts)
    }

    /// The rights on this page with what this person changed, also if somebody else has just
    /// changed other ones.
    fn merged_rights(&self, account: &Account, page: &Page) -> Option<Permissions> {
        let allow = |text: &str| parse_rights(text).map(Grants::only);
        let now = self.current(account, page, &Field::Rights)?;
        let now = allow(&now)?;
        let Some(draft) = self.drafts.get(page, &Field::Rights) else {
            return Some(now.allow);
        };
        let before = draft.base.as_deref().map_or(Some(now), allow)?;
        Some(allow(&draft.text)?.onto(before, now).allow)
    }

    fn merged_overrides(&self, page: &Page, saves: &[Change]) -> Option<Vec<Override>> {
        let mut all = self.overrides(page)?.clone();
        for (field, text) in saves {
            let target = target(field)?;
            let draft = self.drafts.get(page, field)?;
            let before = Grants::parse(draft.base.as_deref().unwrap_or_default())?;
            let now = Grants::of(&all, &target);
            let Grants { allow, deny } = Grants::parse(text)?.onto(before, now);
            all.retain(|one| one.target != target);
            if !(allow.is_empty() && deny.is_empty()) {
                all.push(Override {
                    target,
                    allow,
                    deny,
                });
            }
        }
        Some(all)
    }

    /// Changes how mail is sent. Without a password or key the server keeps the one that it
    /// has, unless the relay or the name there is another.
    pub fn save_mail(
        &mut self,
        accounts: &mut Accounts,
        password: Option<&Secret>,
        resend_key: Option<&Secret>,
        now: Now,
    ) -> Step {
        let page = Page::Mail;
        let Some(account) = accounts.account(self.number) else {
            return Step::default();
        };
        let saves = self.unsaved(account, &page);
        match self.mail(account, password, resend_key) {
            Ok(act) => self.start(accounts, vec![act.saving(saves)], now),
            Err(why) => self.refuse(accounts, &page, why, now),
        }
    }

    fn unsaved(&self, account: &Account, page: &Page) -> Vec<Change> {
        let fields = self.changed(page).into_iter();
        let saves = fields.map(|field| {
            let text = self.field(account, page, &field).text;
            (field, text)
        });
        saves.collect()
    }

    /// Changes how transcripts are summed up and kept. Without a key the server keeps the one
    /// that it has, unless the address is another.
    pub fn save_transcripts(
        &mut self,
        accounts: &mut Accounts,
        key: Option<&Secret>,
        now: Now,
    ) -> Step {
        let page = Page::Transcripts;
        if key.is_none() {
            return self.save(accounts, &page, now);
        }
        let Some(account) = accounts.account(self.number) else {
            return Step::default();
        };
        let fields = self.changed(&page);
        let theirs = |field: &Field| self.field(account, &page, field).meanwhile.is_some();
        if fields.iter().any(theirs) {
            return self.refuse(accounts, &page, MEANWHILE, now);
        }
        let saves = self.unsaved(account, &page);
        match self.transcripts(account, key) {
            Ok(act) => self.start(accounts, vec![act.saving(saves)], now),
            Err(why) => self.refuse(accounts, &page, why, now),
        }
    }

    /// The server forgets the key, so nobody can ask for a summary any more.
    pub fn forget_transcripts_key(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        let change = ChangeTranscription {
            key: Some(String::new()),
            ..ChangeTranscription::default()
        };
        let request = Request::post(transcripts::path::SETTINGS, &change);
        let act = Act::request(&Page::Transcripts, request);
        self.start(accounts, vec![act], now)
    }

    /// Asks the service for one word, with what is typed and not only with what is saved.
    pub fn test_transcripts(
        &mut self,
        accounts: &mut Accounts,
        key: Option<&Secret>,
        now: Now,
    ) -> Step {
        let page = Page::Transcripts;
        let Some(account) = accounts.account(self.number) else {
            return Step::default();
        };
        let (provider, address) = self.service(account);
        let wanted = TestSummaries {
            provider: Some(provider),
            base_url: Some(address),
            key: key.map(|key| key.expose().to_owned()),
            model: Some(self.typed(account, &page, &Field::Model)),
        };
        let request = Request::post(transcripts::path::TEST, &wanted);
        let act = Act::request(&page, request).then(Then::Say(ANSWERS));
        self.start(accounts, vec![act], now)
    }

    fn typed(&self, account: &Account, page: &Page, field: &Field) -> String {
        self.field(account, page, field).text.trim().to_owned()
    }

    /// Who writes summaries, and where.
    fn service(&self, account: &Account) -> (transcripts::Provider, String) {
        let typed = |field: Field| self.typed(account, &Page::Transcripts, &field);
        if typed(Field::Provider) == writer(transcripts::Provider::Openrouter) {
            (transcripts::Provider::Openrouter, OPENROUTER.to_owned())
        } else {
            let address = typed(Field::Address);
            (transcripts::Provider::OpenaiCompatible, address)
        }
    }

    fn transcripts(&self, account: &Account, key: Option<&Secret>) -> Result<Act, String> {
        let page = Page::Transcripts;
        let found = self.answer(&GetTranscriptionSettings {}).value;
        let found = found.ok_or_else(|| Why::Unknown.message())?;
        // Only what is different, so that nobody else's change is lost.
        let changed = |field: Field, before: &str| {
            let text = self.typed(account, &page, &field);
            (text != before).then_some(text)
        };
        let or_none = |text: &Option<String>| text.clone().unwrap_or_default();
        let (provider, address) = self.service(account);
        let days = retention(&self.typed(account, &page, &Field::KeptDays))?;
        let change = ChangeTranscription {
            provider: (provider != found.provider).then_some(provider),
            base_url: (address != found.base_url).then_some(address),
            key: key.map(|key| key.expose().to_owned()),
            model: changed(Field::Model, &found.model),
            language: changed(Field::Language, &or_none(&found.language)),
            style: changed(Field::Style, &or_none(&found.style)),
            retention_days: (days != found.retention_days).then_some(days),
        };
        let request = Request::post(transcripts::path::SETTINGS, &change);
        Ok(Act::request(&page, request))
    }

    fn mail(
        &self,
        account: &Account,
        password: Option<&Secret>,
        resend_key: Option<&Secret>,
    ) -> Result<Act, String> {
        let page = Page::Mail;
        let text = |field: Field| self.field(account, &page, &field).text.trim().to_owned();
        let secret = |secret: Option<&Secret>| secret.map(|secret| secret.expose().to_owned());
        let change = ChangeMail {
            provider: match text(Field::Provider).as_str() {
                "smtp" => MailProvider::Smtp,
                "resend" => MailProvider::Resend,
                _ => return Err(RELAY.into()),
            },
            sender: text(Field::Sender),
            host: text(Field::Host),
            port: whole_number(&text(Field::Port), NUMBER)?,
            tls: match text(Field::Tls).as_str() {
                "implicit" => Tls::Implicit,
                "none" => Tls::None,
                _ => Tls::Starttls,
            },
            username: text(Field::Username),
            password: secret(password),
            resend_key: secret(resend_key),
        };
        let request = Request::post(identity::path::MAIL, &change);
        Ok(Act::request(&page, request))
    }
}

/// The place that this page is about, if it can have overrides.
fn scope(page: &Page) -> Option<Scope> {
    match page {
        Page::Channel(id) => Some(Scope::Channel(id.clone())),
        Page::Category(id) => Some(Scope::Category(id.clone())),
        _ => None,
    }
}

fn number<T: ToString>(number: Option<T>) -> String {
    number.map(|number| number.to_string()).unwrap_or_default()
}

fn whole_number<T: std::str::FromStr>(text: &str, why: &str) -> Result<T, String> {
    text.trim().parse().map_err(|_| why.to_owned())
}

fn optional(text: &str) -> Result<Option<i64>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    whole_number(text, NUMBER).map(Some)
}

fn variables(changes: &[Change]) -> Vec<(String, String)> {
    let all = changes.iter().filter_map(|(field, text)| match field {
        Field::Variable(key) => Some((key.clone(), text.trim().to_owned())),
        _ => None,
    });
    all.collect()
}
