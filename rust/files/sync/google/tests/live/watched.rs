//! Google Drive as Aulora gets it in a run. Every request goes to a file of the run or nowhere.
//! Between the last check and the last bytes of an upload the second person can save, and an
//! answer can be left out or changed, to see what Aulora makes of it.

use super::hands::Hands;
use aulora_drive_sync::{
    Account, Call, ChangePage, ChangesQuery, Chunk, Drive, DriveError, Grant, Head, Metadata,
    NewFile, Permission, PermissionPage, Reply, RevisionMeta, RevisionPage, SessionUri,
    UploadReply,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

/// What is wrong with Google's answers. Each belongs to one of the plan's eight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// F1: lists leave this version out.
    Omitted(String),
    /// F2: this version is gone.
    Gone(String),
    /// F3: nothing can be kept for good.
    NoPin,
    /// F4: old versions can't be downloaded.
    NoDownload,
    /// F6: other bytes of the same length.
    OtherBytes,
    /// F7: once Aulora's bytes are there, lists leave out what they replaced.
    NoBoundary(String),
    /// F8: the answer to the last bytes is lost, and nobody says whether they arrived.
    NoAnswer,
}

/// B saves `bytes` just before the last part of Aulora's next upload to `file`.
#[derive(Clone, Debug)]
pub struct Race {
    pub file: String,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Plan {
    /// The file of each upload.
    uploads: BTreeMap<String, String>,
    pub race: Option<Race>,
    /// What came of B's saves in a race: the version, or why there is none.
    pub saved: Vec<Result<String, String>>,
    pub fault: Option<Fault>,
    /// The last part of an upload has left since the fault was set.
    sent: bool,
    /// So many requests are still to be refused over the limit, one in every so many.
    pub limits: (u32, u32),
    requests: u32,
    /// What B sees of this file has to stay like this until the last part of an upload.
    pub steady: Option<Head>,
    /// How often B looked meanwhile, and how often it was something else.
    pub looks: (u32, u32),
    /// Requests about files that this run hasn't made. None of them went out.
    pub strangers: u32,
}

pub struct Watched {
    hands: Arc<Hands>,
    plan: Mutex<Plan>,
}

impl Watched {
    pub fn new(hands: Arc<Hands>) -> Self {
        Self {
            hands,
            plan: Mutex::default(),
        }
    }

    pub fn plan(&self) -> MutexGuard<'_, Plan> {
        self.plan.lock().unwrap()
    }

    pub fn set(&self, fault: Option<Fault>) {
        let mut plan = self.plan();
        (plan.fault, plan.sent) = (fault, false);
    }

    /// Before each request: whether it may go out at all, and whether it meets a limit.
    fn enter(&self, file: Option<&str>) -> Reply<()> {
        let mut plan = self.plan();
        if file.is_some_and(|file| !self.hands.is_ours(file)) {
            plan.strangers += 1;
            return Err(DriveError::Refused(400));
        }
        plan.requests += 1;
        let (left, every) = plan.limits;
        if left > 0 && plan.requests.is_multiple_of(every.max(1)) {
            plan.limits.0 -= 1;
            return Err(DriveError::RateLimited);
        }
        Ok(())
    }

    fn fault(&self) -> Option<Fault> {
        self.plan().fault.clone()
    }

    /// B looks at the file between two parts of an upload.
    async fn look(&self, file: &str) {
        let before = self.plan().steady.clone().filter(|head| head.id == file);
        let Some(before) = before else { return };
        let now = self.hands.head(file).await;
        // The version also counts what isn't content.
        let same = now.is_ok_and(|now| (now.revision, now.md5) == (before.revision, before.md5));
        let mut plan = self.plan();
        plan.looks.0 += 1;
        plan.looks.1 += u32::from(!same);
    }

    async fn race(&self, file: &str) {
        let race = self.plan().race.take_if(|race| race.file == file);
        if let Some(race) = race {
            let saved = self.hands.write(&race.file, &race.bytes).await;
            self.plan().saved.push(saved);
        }
    }
}

impl Drive for Watched {
    fn chunk_multiple(&self) -> u64 {
        self.hands.drive.chunk_multiple()
    }

    async fn about(&self, call: &Call) -> Reply<Account> {
        self.enter(None)?;
        self.hands.drive.about(call).await
    }

    async fn metadata(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Metadata> {
        self.enter(Some(file))?;
        self.hands.drive.metadata(call, file, all_drives).await
    }

    async fn head(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Head> {
        self.enter(Some(file))?;
        self.hands.drive.head(call, file, all_drives).await
    }

    async fn download(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.enter(Some(file))?;
        self.hands.drive.download(call, file, all_drives, max).await
    }

    async fn list_revisions(
        &self,
        call: &Call,
        file: &str,
        page: Option<&str>,
    ) -> Reply<RevisionPage> {
        self.enter(Some(file))?;
        let mut found = self.hands.drive.list_revisions(call, file, page).await?;
        let missing = {
            let plan = self.plan();
            match &plan.fault {
                Some(Fault::Omitted(id) | Fault::Gone(id)) => Some(id.clone()),
                Some(Fault::NoBoundary(id)) if plan.sent => Some(id.clone()),
                _ => None,
            }
        };
        found
            .revisions
            .retain(|one| Some(&one.id) != missing.as_ref());
        Ok(found)
    }

    async fn revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        self.enter(Some(file))?;
        if self.fault() == Some(Fault::Gone(revision.to_owned())) {
            return Err(DriveError::NotFound);
        }
        self.hands.drive.revision(call, file, revision).await
    }

    async fn download_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.enter(Some(file))?;
        let fault = self.fault();
        match &fault {
            Some(Fault::Gone(id)) if id == revision => return Err(DriveError::NotFound),
            Some(Fault::NoDownload) => return Err(DriveError::Refused(403)),
            _ => {}
        }
        let read = self
            .hands
            .drive
            .download_revision(call, file, revision, max);
        let mut bytes = read.await?;
        if fault == Some(Fault::OtherBytes)
            && let Some(first) = bytes.first_mut()
        {
            *first ^= 1;
        }
        Ok(bytes)
    }

    async fn pin_revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        self.enter(Some(file))?;
        match self.fault() {
            Some(Fault::Gone(id)) if id == revision => return Err(DriveError::NotFound),
            Some(Fault::NoPin) => return Err(DriveError::Refused(403)),
            _ => {}
        }
        self.hands.drive.pin_revision(call, file, revision).await
    }

    async fn start_page_token(
        &self,
        call: &Call,
        drive_id: Option<&str>,
        all_drives: bool,
    ) -> Reply<String> {
        self.enter(None)?;
        let drive = &self.hands.drive;
        drive.start_page_token(call, drive_id, all_drives).await
    }

    async fn list_changes(&self, call: &Call, query: &ChangesQuery<'_>) -> Reply<ChangePage> {
        self.enter(None)?;
        self.hands.drive.list_changes(call, query).await
    }

    async fn start_upload(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        length: u64,
    ) -> Reply<SessionUri> {
        self.enter(Some(file))?;
        let drive = &self.hands.drive;
        let uri = drive.start_upload(call, file, all_drives, length).await?;
        self.look(file).await;
        let mut plan = self.plan();
        plan.uploads.insert(uri.0.clone(), file.to_owned());
        Ok(uri)
    }

    async fn send_chunk(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        chunk: Chunk<'_>,
    ) -> Reply<UploadReply> {
        let file = self.plan().uploads.get(&uri.0).cloned();
        self.enter(Some(file.as_deref().unwrap_or_default()))?;
        let file = file.unwrap_or_default();
        let last = chunk.offset + chunk.bytes.len() as u64 == chunk.total;
        if last {
            self.race(&file).await;
        }
        let reply = self.hands.drive.send_chunk(call, session, uri, chunk).await;
        if !last {
            self.look(&file).await;
            return reply;
        }
        let mut plan = self.plan();
        plan.sent = true;
        match plan.fault {
            Some(Fault::NoAnswer) => Err(DriveError::Transport),
            _ => reply,
        }
    }

    async fn upload_status(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        self.enter(None)?;
        if self.fault() == Some(Fault::NoAnswer) {
            return Err(DriveError::Refused(403));
        }
        let drive = &self.hands.drive;
        drive.upload_status(call, session, uri, total).await
    }

    async fn generate_id(&self, call: &Call) -> Reply<String> {
        self.enter(None)?;
        let id = self.hands.drive.generate_id(call).await?;
        // For a conflicted copy, which Aulora makes next.
        self.hands.is_made(&id);
        Ok(id)
    }

    async fn start_create(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        length: u64,
    ) -> Reply<SessionUri> {
        self.enter(Some(file.id))?;
        let uri = self.hands.drive.start_create(call, file, length).await?;
        let mut plan = self.plan();
        plan.uploads.insert(uri.0.clone(), file.id.to_owned());
        Ok(uri)
    }

    async fn rename(&self, call: &Call, file: &str, all_drives: bool, name: &str) -> Reply<()> {
        self.enter(Some(file))?;
        self.hands.drive.rename(call, file, all_drives, name).await
    }

    async fn list_permissions(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> Reply<PermissionPage> {
        self.enter(Some(file))?;
        let drive = &self.hands.drive;
        drive.list_permissions(call, file, all_drives, page).await
    }

    async fn grant(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> Reply<Permission> {
        self.enter(Some(file))?;
        self.hands.drive.grant(call, file, all_drives, grant).await
    }

    async fn revoke(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        permission: &str,
    ) -> Reply<()> {
        self.enter(Some(file))?;
        let drive = &self.hands.drive;
        drive.revoke(call, file, all_drives, permission).await
    }
}
