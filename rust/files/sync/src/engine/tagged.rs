//! Drive as the engine sees it: every MD5 it states is replaced by a keyed digest of
//! that MD5, and so is every one that the engine works out itself. The engine only
//! ever asks whether two are equal. So the ledger holds no checksum that would tell
//! somebody with a copy of the database which document a file is.

use crate::{
    Account, Call, ChangePage, ChangesQuery, Chunk, Drive, Grant, Head, Metadata, NewFile,
    Permission, PermissionPage, Reply, RevisionMeta, RevisionPage, SessionUri, UploadReply,
};
use aulora_files::Digests;
use md5::{Digest, Md5};
use std::sync::Arc;

pub(crate) struct Tagged<D> {
    pub inner: Arc<D>,
    digests: Digests,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl<D> Tagged<D> {
    pub fn new(inner: Arc<D>, digests: Digests) -> Self {
        Self { inner, digests }
    }

    /// The keyed form of an MD5, which Drive writes in hexadecimal.
    fn tag(&self, md5: &str) -> String {
        let md5 = md5.to_ascii_lowercase();
        hex(&self.digests.tag("drive-md5", md5.as_bytes()))
    }

    /// The same of some bytes.
    pub fn of(&self, bytes: &[u8]) -> String {
        self.tag(&hex(&Md5::digest(bytes)))
    }

    fn tag_head(&self, head: Head) -> Head {
        Head {
            md5: self.tag(&head.md5),
            ..head
        }
    }

    fn tag_revision(&self, revision: RevisionMeta) -> RevisionMeta {
        RevisionMeta {
            md5: self.tag(&revision.md5),
            ..revision
        }
    }

    fn uploaded(&self, reply: UploadReply) -> UploadReply {
        match reply {
            UploadReply::Done(Some(mut file)) => {
                file.md5 = self.tag(&file.md5);
                UploadReply::Done(Some(file))
            }
            other => other,
        }
    }
}

impl<D: Drive> Drive for Tagged<D> {
    fn chunk_multiple(&self) -> u64 {
        self.inner.chunk_multiple()
    }

    async fn about(&self, call: &Call) -> Reply<Account> {
        self.inner.about(call).await
    }

    async fn metadata(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Metadata> {
        self.inner.metadata(call, file, all_drives).await
    }

    async fn head(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Head> {
        let head = self.inner.head(call, file, all_drives).await?;
        Ok(self.tag_head(head))
    }

    async fn download(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.inner.download(call, file, all_drives, max).await
    }

    async fn list_revisions(
        &self,
        call: &Call,
        file: &str,
        page: Option<&str>,
    ) -> Reply<RevisionPage> {
        let mut found = self.inner.list_revisions(call, file, page).await?;
        for revision in &mut found.revisions {
            revision.md5 = self.tag(&revision.md5);
        }
        Ok(found)
    }

    async fn revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        let found = self.inner.revision(call, file, revision).await?;
        Ok(self.tag_revision(found))
    }

    async fn download_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.inner
            .download_revision(call, file, revision, max)
            .await
    }

    async fn pin_revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        let found = self.inner.pin_revision(call, file, revision).await?;
        Ok(self.tag_revision(found))
    }

    async fn start_page_token(
        &self,
        call: &Call,
        drive_id: Option<&str>,
        all_drives: bool,
    ) -> Reply<String> {
        self.inner
            .start_page_token(call, drive_id, all_drives)
            .await
    }

    async fn list_changes(&self, call: &Call, query: &ChangesQuery<'_>) -> Reply<ChangePage> {
        let mut page = self.inner.list_changes(call, query).await?;
        for change in &mut page.changes {
            if let Some(head) = &mut change.head {
                head.md5 = self.tag(&head.md5);
            }
        }
        Ok(page)
    }

    async fn start_upload(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        length: u64,
    ) -> Reply<SessionUri> {
        self.inner
            .start_upload(call, file, all_drives, length)
            .await
    }

    async fn send_chunk(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        chunk: Chunk<'_>,
    ) -> Reply<UploadReply> {
        let reply = self.inner.send_chunk(call, session, uri, chunk).await?;
        Ok(self.uploaded(reply))
    }

    async fn upload_status(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        let reply = self.inner.upload_status(call, session, uri, total).await?;
        Ok(self.uploaded(reply))
    }

    async fn generate_id(&self, call: &Call) -> Reply<String> {
        self.inner.generate_id(call).await
    }

    async fn start_create(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        length: u64,
    ) -> Reply<SessionUri> {
        self.inner.start_create(call, file, length).await
    }

    async fn rename(&self, call: &Call, file: &str, all_drives: bool, name: &str) -> Reply<()> {
        self.inner.rename(call, file, all_drives, name).await
    }

    async fn list_permissions(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> Reply<PermissionPage> {
        self.inner
            .list_permissions(call, file, all_drives, page)
            .await
    }

    async fn grant(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> Reply<Permission> {
        self.inner.grant(call, file, all_drives, grant).await
    }

    async fn revoke(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        permission: &str,
    ) -> Reply<()> {
        self.inner.revoke(call, file, all_drives, permission).await
    }
}
