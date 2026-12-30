//! Files the app makes, and who may see a file. A copy is judged at every change:
//! nobody may ever see it who cannot see its original.

use super::{
    Fake, Kind,
    state::{Ended, Exposure, File, Session},
    world::account_of,
};
use aulora_drive_sync::{
    Account, Call, DriveError, Grant, Grantee, NewFile, Permission, PermissionPage, Reply, Role,
    SessionUri,
};

fn name_of(who: &Grantee) -> String {
    match who {
        Grantee::User(name) | Grantee::Group(name) | Grantee::Domain(name) => name.clone(),
        Grantee::Anyone => "anyone".into(),
        Grantee::Unnamed(id) => format!("unnamed {id}"),
    }
}

impl Fake {
    pub(super) fn about_now(&self, call: &Call) -> Reply<Account> {
        let effect = self.enter(Kind::About)?;
        let known = self.state().grants.get(&call.grant).cloned();
        let account = match known {
            Some(grant) if grant.revoked => return Err(DriveError::Denied),
            Some(grant) => grant.account,
            // Consent came, and no file has been picked with it yet.
            None => account_of(&call.grant),
        };
        self.leave(Kind::About, effect, account)
    }

    pub(super) fn id_now(&self, call: &Call) -> Reply<String> {
        let effect = self.enter(Kind::GenerateId)?;
        if self.state().grants[&call.grant].revoked {
            return Err(DriveError::Denied);
        }
        let mut state = self.state();
        let id = format!("made-{}-{:05}", state.drive, state.next_id);
        state.next_id += 1;
        state.free_ids.insert(id.clone(), call.grant.clone());
        drop(state);
        self.leave(Kind::GenerateId, effect, id)
    }

    /// Whether this grant had the ID generated and nothing has been made with it.
    /// It may be asked for then, and is not found: that is how a retry learns that
    /// an earlier attempt made nothing. No other call on it makes sense yet.
    pub(super) fn is_free(&self, call: &Call, file: &str) -> bool {
        let state = self.state();
        let live = state.grants.get(&call.grant).is_some_and(|g| !g.revoked);
        live && state.free_ids.get(file) == Some(&call.grant)
    }

    pub(super) fn create_now(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        total: u64,
    ) -> Reply<SessionUri> {
        let effect = self.enter(Kind::StartCreate)?;
        if call.shared_drive.is_some() {
            self.violate("a copy made on a shared drive");
        }
        if self.state().files.contains_key(file.id) {
            return Err(DriveError::Exists);
        }
        if !self.is_free(call, file.id) {
            self.violate(format!(
                "an ID that Drive never gave this grant: {}",
                file.id
            ));
            return Err(DriveError::Refused(400));
        }
        let now = self.clock.now();
        let mut state = self.state();
        let uri = format!("https://upload.invalid/{:05}", state.next_id);
        state.next_id += 1;
        let session = Session {
            uri: uri.clone(),
            file: file.id.into(),
            creates: Some(file.name.into()),
            grant: call.grant.clone(),
            total,
            data: Vec::new(),
            tag: None,
            committed: None,
            expired: false,
            touched: now,
            held: false,
            unanswered: false,
            stated: 0,
            payload_at: 0,
            sent_seq: None,
        };
        state.sessions.insert(uri.clone(), session);
        drop(state);
        self.leave(Kind::StartCreate, effect, SessionUri(uri))
    }

    /// The last byte of a create is here: the file exists from now on, for the
    /// grant's own account alone.
    pub(super) fn create_from(&self, session: &Session, name: &str) {
        let mut state = self.state();
        if state.files.contains_key(&session.file) {
            return;
        }
        let account = state.grants[&session.grant].account.clone();
        let file = File {
            id: session.file.clone(),
            name: name.into(),
            drive: None,
            revisions: Vec::new(),
            version: 1,
            trashed: false,
            can_modify: true,
            can_share: true,
            google: false,
            permissions: Vec::new(),
            made_by: Some(session.grant.clone()),
            past: Vec::new(),
            stale_left: 0,
            stale_at: 0,
        };
        // Which file it is a copy of, for whoever judges its access.
        let stem = |name: &str| name.split([' ', '.']).next().unwrap_or(name).to_owned();
        let mut others = state.files.values().filter(|f| f.made_by.is_none());
        let original = others
            .find(|f| stem(&f.name) == stem(name))
            .map(|f| f.id.clone());
        if let Some(original) = original {
            state.originals.insert(session.file.clone(), original);
        }
        state.files.insert(session.file.clone(), file);
        state.free_ids.remove(&session.file);
        // `drive.file` reaches what the app made.
        let grant = state.grants.get_mut(&session.grant).unwrap();
        grant.files.insert(session.file.clone());
        drop(state);
        self.allow(&session.file, Grantee::User(account.address), Role::Owner);
    }

    pub(super) fn rename_now(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        name: &str,
    ) -> Reply<()> {
        let effect = self.enter(Kind::Rename)?;
        let found = self.files_call(call, file, all_drives)?;
        if found.made_by.is_none() {
            self.violate(format!("a file that is not a copy was renamed: {file}"));
        }
        self.state().files.get_mut(file).unwrap().name = name.into();
        self.touch(file);
        self.leave(Kind::Rename, effect, ())
    }

    pub(super) fn permissions_now(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> Reply<PermissionPage> {
        let effect = self.enter(Kind::Permissions)?;
        let found = self.files_call(call, file, all_drives)?;
        // Only who can share a file is shown with whom it is shared.
        if !found.can_share {
            return Err(DriveError::Refused(403));
        }
        let size = self.state().page_size.max(1);
        let endless = self.state().endless == Some(Kind::Permissions);
        let from: usize = page.map_or(0, |p| p.parse().unwrap());
        let to = found.permissions.len().min(from + size);
        let page = PermissionPage {
            permissions: found.permissions[from.min(to)..to].to_vec(),
            next: (endless || to < found.permissions.len()).then(|| to.to_string()),
        };
        let page = self.leave(Kind::Permissions, effect, page)?;
        if page.next.is_none() {
            self.shown_until(file, self.clock.now());
        }
        Ok(page)
    }

    pub(super) fn give_now(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> Reply<Permission> {
        let effect = self.enter(Kind::Give)?;
        let found = self.files_call(call, file, all_drives)?;
        if found.made_by.is_none() {
            self.violate(format!("the original's access was changed: {file}"));
        }
        if self.state().unshareable.contains(&name_of(grant.who)) {
            return Err(DriveError::Refused(403));
        }
        let made = self.permit(file, grant);
        self.state().foreign.remove(&made.id);
        self.no_more_than_shown(&made.id);
        self.leave(Kind::Give, effect, made)
    }

    /// Drive keeps one permission for each person: another one changes it.
    fn permit(&self, file: &str, grant: &Grant<'_>) -> Permission {
        let before = self.state().files[file].permissions.clone();
        let mut state = self.state();
        let id = format!("permission-{}", state.next_id);
        state.next_id += 1;
        let permissions = &mut state.files.get_mut(file).unwrap().permissions;
        let known = permissions
            .iter()
            .position(|p| p.who == *grant.who && !p.inherited);
        let permission = Permission {
            id: known.map_or(id, |at| permissions[at].id.clone()),
            who: grant.who.clone(),
            role: grant.role,
            expires: grant.expires.map(str::to_owned),
            inherited: false,
            discoverable: grant.discoverable,
        };
        match known {
            Some(at) => permissions[at] = permission.clone(),
            None => permissions.push(permission.clone()),
        }
        let written = !state.files[file].revisions.is_empty();
        drop(state);
        if written {
            self.touch(file);
        }
        self.note_ended(file, &before);
        permission
    }

    pub(super) fn take_now(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        permission: &str,
    ) -> Reply<()> {
        let effect = self.enter(Kind::Take)?;
        let found = self.files_call(call, file, all_drives)?;
        if found.made_by.is_none() {
            self.violate(format!("access to the original was ended: {file}"));
        }
        let Some(whose) = found.permissions.iter().find(|p| p.id == permission) else {
            return Err(DriveError::NotFound);
        };
        if self.state().kept.contains(&name_of(&whose.who)) {
            return Err(DriveError::Refused(403));
        }
        let exposed = self.exposures();
        let ended = exposed.iter().find(|e| e.permission == permission);
        if let Some((who, told)) = ended.and_then(|e| Some((e.who.clone(), e.told?))) {
            let took = self.clock.now().saturating_sub(told);
            self.state().removals.push((who, took));
        }
        self.forbid(file, permission);
        self.leave(Kind::Take, effect, ())
    }

    fn forbid(&self, file: &str, permission: &str) {
        let before = self.state().files[file].permissions.clone();
        let mut state = self.state();
        let permissions = &mut state.files.get_mut(file).unwrap().permissions;
        permissions.retain(|p| p.id != permission);
        drop(state);
        self.note_ended(file, &before);
        self.touch(file);
    }

    /// Somebody in Drive shares the file. Gives the permission's ID.
    pub fn allow(&self, file: &str, who: Grantee, role: Role) -> String {
        self.allow_until(file, who, role, None)
    }

    pub fn allow_until(
        &self,
        file: &str,
        who: Grantee,
        role: Role,
        expires: Option<&str>,
    ) -> String {
        let grant = Grant {
            who: &who,
            role,
            expires,
            discoverable: false,
        };
        let id = self.permit(file, &grant).id;
        let mut state = self.state();
        if state.files[file].made_by.is_some() {
            state.foreign.insert(id.clone());
        }
        id
    }

    /// The same through a folder or the shared drive.
    pub fn inherit(&self, file: &str, who: Grantee, role: Role) {
        let id = self.allow(file, who, role);
        let mut state = self.state();
        let permissions = &mut state.files.get_mut(file).unwrap().permissions;
        permissions
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .inherited = true;
    }

    /// Somebody in Drive ends one person's access.
    pub fn disallow(&self, file: &str, who: &Grantee) {
        let ids: Vec<String> = self.state().files[file]
            .permissions
            .iter()
            .filter(|p| p.who == *who)
            .map(|p| p.id.clone())
            .collect();
        for id in ids {
            self.forbid(file, &id);
        }
    }

    /// The only file of the app's making, if there is one.
    pub fn copy(&self) -> Option<String> {
        let state = self.state();
        let mut made = state.files.values().filter(|f| f.made_by.is_some());
        let copy = made.next().map(|f| f.id.clone());
        assert!(made.next().is_none(), "a second copy");
        copy
    }

    /// Who may see a file, besides its owner, as `address role`.
    pub fn seen_by(&self, file: &str) -> Vec<String> {
        let state = self.state();
        let others = state.files[file].permissions.iter();
        let mut seen: Vec<String> = others
            .filter(|p| p.role != Role::Owner)
            .map(|p| format!("{} {:?}", name_of(&p.who), p.role))
            .collect();
        seen.sort();
        seen
    }

    /// Who but the holder may see a file at this time, and how: what a copy of it
    /// is to have.
    pub fn seen_until(&self, file: &str, now: &str) -> Vec<String> {
        let state = self.state();
        let mira = Grantee::User("mira@example.test".into());
        let lasts = |p: &&Permission| p.expires.as_deref().is_none_or(|end| end > now);
        let others = state.files[file].permissions.iter().filter(lasts);
        let mut seen: Vec<String> = others
            .filter(|p| p.who != mira)
            .map(|p| format!("{} {:?} {:?}", name_of(&p.who), p.role, p.expires))
            .collect();
        seen.sort();
        seen
    }

    /// Whoever has less on an original than `before`. Aulora has not been shown it.
    fn note_ended(&self, file: &str, before: &[Permission]) {
        let at = self.clock.now();
        let mut state = self.state();
        if state.files[file].made_by.is_some() {
            return;
        }
        let after = state.files[file].permissions.clone();
        let ended = state.ended.entry(file.into()).or_default();
        for had in before {
            if !after.iter().any(|has| covers(has, had)) {
                ended.insert(name_of(&had.who), Ended { at, told: None });
            }
        }
    }

    /// A reply that Aulora got shows the file as it was at `at`.
    pub(super) fn shown_until(&self, file: &str, at: i64) {
        let now = self.clock.now();
        let mut state = self.state();
        for ended in state.ended.entry(file.into()).or_default().values_mut() {
            if ended.at <= at {
                ended.told.get_or_insert(now);
            }
        }
    }

    /// Everybody who has more on a copy at this moment than on its original, by
    /// Aulora's doing.
    pub fn exposures(&self) -> Vec<Exposure> {
        let now = super::rfc3339(self.clock.now());
        let state = self.state();
        let live = |p: &&Permission| p.expires.as_deref().is_none_or(|end| end > now.as_str());
        let mut found = Vec::new();
        for (copy, original) in &state.originals {
            let theirs = state.files[copy].permissions.iter().filter(live);
            for has in theirs.filter(|p| p.role != Role::Owner && !state.foreign.contains(&p.id)) {
                let mut there = state.files[original].permissions.iter().filter(live);
                if there.any(|p| covers(p, has)) {
                    continue;
                }
                let who = name_of(&has.who);
                let ended = state.ended.get(original).and_then(|e| e.get(&who));
                found.push(Exposure {
                    copy: copy.clone(),
                    permission: has.id.clone(),
                    told: ended.map_or(Some(i64::MIN), |e| e.told),
                    who,
                });
            }
        }
        found
    }

    /// With one worker nothing comes between what it was shown and what it does
    /// next. With several, the journal says what was recorded.
    fn no_more_than_shown(&self, permission: &str) {
        let made = |e: &&Exposure| e.permission == permission && e.told.is_some();
        let found = self.exposures();
        let one_worker = self.state().one_worker;
        if one_worker && let Some(more) = found.iter().find(made) {
            self.violate(format!("{} was given what they have lost", more.who));
        }
    }

    /// Whoever is known to have lost the original loses its copy before anything
    /// more is sent there.
    pub(super) fn no_content_before_removal(&self, uri: &SessionUri) {
        let state = self.state();
        let file = state.sessions.get(&uri.0).map(|s| s.file.clone());
        let one_worker = state.one_worker;
        drop(state);
        let known = |e: &&Exposure| Some(&e.copy) == file.as_ref() && e.told.is_some();
        let found = self.exposures();
        if one_worker && let Some(seen) = found.iter().find(known) {
            self.violate(format!(
                "content sent to a copy that {} still sees",
                seen.who
            ));
        }
    }
}

/// Whether one permission gives all that another does, for at least as long. An
/// owner or organizer has no more than writing on a copy.
fn covers(has: &Permission, wanted: &Permission) -> bool {
    let longer = match (&has.expires, &wanted.expires) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(has), Some(wanted)) => has >= wanted,
    };
    let role = |p: &Permission| p.role.min(Role::Writer);
    has.who == wanted.who && role(has) >= role(wanted) && longer
}
