//! Ending one link for good. Both files stay as they are, and nothing goes between
//! them any more. What one side has and the other doesn't stays where it is, so the
//! person is shown that first.

use super::{Engine, access::ENDED};
use crate::{
    Drive, Error,
    store::{self, Ending, Link, LinkState},
};
use aulora_files::{Actor, ObjectStore};
use sqlx::PgConnection;

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Whoever linked the file, whoever's Google account it uses, and whoever manages
    /// the file. The caller has checked that they may read it.
    pub(super) async fn may_end(
        &self,
        db: &mut PgConnection,
        link: &Link,
        member: &str,
    ) -> Result<bool, Error> {
        let own = store::fallbacks(db, &link.id).await?;
        if own.iter().any(|(_, one)| one == member) {
            return Ok(true);
        }
        Ok(self.files.host().manages(db, &link.file, member).await?)
    }

    /// End a link, and that of its conflicted copy with it. `seen` is what `status`
    /// showed the person as still open: if there is more by now, nothing happens and
    /// they are to look again. A repeat changes nothing.
    ///
    /// From here on Drive is asked nothing more for this link, as after a disconnect:
    /// a push whose last bytes may have arrived ends in G8. Every version that is in
    /// Aulora stays there, and a conflict can still be decided there.
    pub async fn end_link(&self, actor: &Actor, link: &str, seen: Ending) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.readable(&mut db, actor, link).await?;
        drop(db);
        if found.copy_of.is_some() {
            return Err(Error::Invalid(
                "a conflicted copy's link ends with that of its original",
            ));
        }
        let at = self.now();
        let mut db = self.begin().await?;
        // The file first: whoever makes the copy a link holds it too.
        aulora_files::lock_file(&mut db, &found.file).await?;
        let copy = store::find_copy(self.files.host(), &mut db, &found.id).await?;
        // Made or half made, and no link yet: it is nobody's but the holder's.
        let left = copy.as_ref().is_some_and(|copy| copy.link.is_none());
        let copy = copy.and_then(|copy| copy.link);
        store::lock_links(&mut db, &found.id, copy.as_deref()).await?;
        // As they are under the lock. The file may be in another place by now, where somebody
        // else manages it.
        let member = actor.member.as_str();
        let may = self
            .files
            .host()
            .reads(&mut db, &found.file, member)
            .await?
            && self.may_end(&mut db, &found, member).await?;
        let open = store::ending(&mut db, &found.id).await?;
        let refused = if !may {
            Some(Err(aulora_files::Error::Denied.into()))
        } else if store::load_link(&mut db, &found.id).await?.ended {
            Some(Ok(()))
        } else if open.beyond(seen) {
            Some(Err(Error::Invalid(
                "something has changed meanwhile, so look at it again",
            )))
        } else {
            None
        };
        if let Some(answer) = refused {
            db.rollback().await?;
            return answer;
        }
        let links: Vec<String> = [Some(found.id.clone()), copy]
            .into_iter()
            .flatten()
            .collect();
        for link in &links {
            store::halt(&mut db, link, LinkState::Stopped, ENDED, at).await?;
        }
        store::end_links(&mut db, &links, member, at).await?;
        self.tell_of_end(&mut db, &found, member, open.copy && !left)
            .await?;
        if left {
            self.tell_of_left_copy(&mut db, &found).await?;
        }
        self.commit(db, "end the link").await
    }
}
