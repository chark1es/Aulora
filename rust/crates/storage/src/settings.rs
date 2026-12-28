//! Small things that a feature remembers for this account on this device, such as the
//! emojis that someone used last. They go with the account, like everything else here.
use crate::{Error, Result, Store, store::SETTING};

/// Of the text of one setting, in bytes.
pub const MAX_SETTING: usize = 16 * 1024;

impl Store {
    /// The text that was saved under this name. The feature decides what it means, and has
    /// to be able to read what an older version of it wrote.
    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        self.readable()?;
        let at = self.address(SETTING, self.scope("device", "settings")?, name)?;
        let Some((_, text)) = self.read(&at)? else {
            return Ok(None);
        };
        let text = String::from_utf8(text).map_err(|_| Error::Damaged("setting"))?;
        Ok(Some(text))
    }

    /// Replaces it. The last one wins if two views save at once.
    pub fn save_setting(&mut self, name: &str, text: &str) -> Result<()> {
        self.readable()?;
        if name.is_empty() || name.len() > 64 || text.len() > MAX_SETTING {
            return Err(Error::Invalid("setting"));
        }
        let at = self.address(SETTING, self.scope("device", "settings")?, name)?;
        let write = self.put(at, 0, text.as_bytes())?;
        Ok(self.commit(vec![write])?)
    }
}
