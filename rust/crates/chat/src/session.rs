//! A bounded local cache for the offline mobile previews. The platform
//! supplies a private, backup-excluded path. No account data belongs here.
//!
//! It holds the open conversation, and for each one the draft, the reply it
//! would send and the newest sends. A reply is saved as its author and excerpt,
//! so it outlives the original, which can be older than the sends that fit.
use super::{Chat, DIRECTORY};
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
};

// Version the seed directory with the format. Check each title as well so
// reordering the fixtures can never attach someone's draft to another chat.
const ORIGINAL: &[u8] = b"Aulora sample chat\x01";
/// Every current conversation, before drafts kept their replies.
const WITHOUT_REPLIES: &[u8] = b"Aulora sample chat\x02";
const VERSION: &[u8] = b"Aulora sample chat\x03";
const TEXT_LIMIT: usize = 64 * 1024;
const HISTORY_LIMIT: usize = 64 * 1024;
const MESSAGES: usize = 256;
/// Covers an author and 97 characters of excerpt, with their lengths.
const REPLY_LIMIT: usize = 512;
const FILE_LIMIT: usize = 4096 + DIRECTORY.len() * (TEXT_LIMIT + HISTORY_LIMIT + REPLY_LIMIT);

#[derive(Clone)]
pub struct SessionFile(PathBuf);

impl SessionFile {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> io::Result<Option<Chat>> {
        let file = match fs::File::open(&self.0) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        let mut data = Vec::new();
        file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut data)?;
        decode(&data).map(Some).ok_or_else(invalid)
    }

    pub fn save(&self, chat: &Chat) -> io::Result<()> {
        let data = encode(chat)?;
        let parent = self.0.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent)?;
        let mut name = self.0.as_os_str().to_owned();
        // Always the same one, so that a save that was cut short leaves at most one
        // behind, and the next save replaces it.
        name.push(".tmp");
        let temp = PathBuf::from(name);
        // Each platform saves serially on its lifecycle thread. A stale
        // temporary file is never used for loading.
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp)?;
        // Before the rename, or a phone that goes off could be left with an empty file.
        let result = file.write_all(&data).and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| fs::rename(&temp, &self.0));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid offline chat cache")
}

fn put(bytes: &mut Vec<u8>, value: &str) -> io::Result<()> {
    if value.len() > TEXT_LIMIT {
        return Err(invalid());
    }
    bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

fn encode(chat: &Chat) -> io::Result<Vec<u8>> {
    let mut out = VERSION.to_vec();
    out.push(chat.selected().map_or(0, |i| (i + 1) as u8));
    for (conversation, thread) in DIRECTORY.iter().zip(chat.changes()) {
        put(&mut out, conversation.title)?;
        put(&mut out, thread.draft)?;
        // No reply is an empty author and excerpt.
        put(&mut out, thread.reply.map_or("", |reply| reply.author))?;
        put(&mut out, thread.reply.map_or("", |reply| &reply.body))?;
        let added = thread.added;
        let mut budget = HISTORY_LIMIT;
        let mut start = added.len();
        for message in added.iter().rev().take(MESSAGES) {
            let Some(left) = budget.checked_sub(4 + message.body.len()) else {
                break;
            };
            budget = left;
            start -= 1;
        }
        out.extend_from_slice(&((added.len() - start) as u32).to_le_bytes());
        for message in &added[start..] {
            put(&mut out, &message.body)?;
        }
    }
    if out.len() > FILE_LIMIT {
        return Err(invalid());
    }
    Ok(out)
}

fn number(bytes: &mut &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.split_off(..4)?.try_into().ok()?) as usize)
}

fn text<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let size = number(bytes)?;
    if size > TEXT_LIMIT {
        return None;
    }
    std::str::from_utf8(bytes.split_off(..size)?).ok()
}

fn decode(data: &[u8]) -> Option<Chat> {
    if data.len() > FILE_LIMIT {
        return None;
    }
    let (payload, directory, replies) = if let Some(bytes) = data.strip_prefix(VERSION) {
        (bytes, DIRECTORY.as_slice(), true)
    } else if let Some(bytes) = data.strip_prefix(WITHOUT_REPLIES) {
        (bytes, DIRECTORY.as_slice(), false)
    } else {
        (data.strip_prefix(ORIGINAL)?, &DIRECTORY[..3], false)
    };
    let (&selected, mut bytes) = payload.split_first()?;
    if usize::from(selected) > directory.len() {
        return None;
    }
    let mut chat = Chat::default();
    for (index, conversation) in directory.iter().enumerate() {
        if text(&mut bytes)? != conversation.title {
            return None;
        }
        chat.open(index);
        let draft = text(&mut bytes)?;
        let (author, excerpt) = if replies {
            (text(&mut bytes)?, text(&mut bytes)?)
        } else {
            ("", "")
        };
        let count = number(&mut bytes)?;
        if count > MESSAGES {
            return None;
        }
        let start = bytes.len();
        for _ in 0..count {
            chat.edit(text(&mut bytes)?.to_owned());
            if start - bytes.len() > HISTORY_LIMIT || !chat.send() {
                return None;
            }
        }
        chat.edit(draft.to_owned());
        // After the sends, which would have used it up.
        let no_reply = author.is_empty() && excerpt.is_empty();
        if !no_reply && !chat.restore_reply(author, excerpt) {
            return None;
        }
    }
    chat.back();
    if !bytes.is_empty() || (selected > 0 && !chat.open(usize::from(selected - 1))) {
        return None;
    }
    Some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_caches_upgrade_without_losing_text() {
        for (version, count) in [(ORIGINAL, 3), (WITHOUT_REPLIES, DIRECTORY.len())] {
            let mut bytes = version.to_vec();
            bytes.push(2);
            for conversation in &DIRECTORY[..count] {
                put(&mut bytes, conversation.title).unwrap();
                put(&mut bytes, "unsent").unwrap();
                bytes.extend_from_slice(&1u32.to_le_bytes());
                put(&mut bytes, "sent").unwrap();
            }
            let mut chat = decode(&bytes).unwrap();
            assert_eq!(chat.selected(), Some(1));
            for thread in chat.changes().take(count) {
                assert_eq!(thread.draft, "unsent");
                assert!(thread.reply.is_none());
                assert_eq!(thread.added.last().unwrap().body, "sent");
            }
            chat.reply_to(0);
            let upgraded = decode(&encode(&chat).unwrap()).unwrap();
            assert_eq!(upgraded.replying_to(), chat.replying_to());
        }
    }

    #[test]
    fn the_largest_cache_keeps_each_reply_after_its_original_ages_out() {
        let mut chat = Chat::default();
        for (index, conversation) in DIRECTORY.iter().enumerate() {
            chat.open(index);
            for body in [
                format!("{index}{}", "🗺".repeat(200)),
                "x".repeat(HISTORY_LIMIT - 4),
            ] {
                chat.edit(body);
                assert!(chat.send());
            }
            assert!(chat.reply_to(conversation.seed.len()));
            chat.edit("y".repeat(TEXT_LIMIT));
        }
        let mut restored = decode(&encode(&chat).unwrap()).unwrap();
        for index in 0..DIRECTORY.len() {
            restored.open(index);
            assert_eq!(restored.changes().nth(index).unwrap().added.len(), 1);
            restored.edit("answer".into());
            assert!(restored.send());
            assert_eq!(
                restored.messages().last().unwrap().body,
                format!("> Eli Rowan: {index}{}…\nanswer", "🗺".repeat(95))
            );
        }
    }

    #[test]
    fn a_damaged_reply_is_never_attached() {
        let mut chat = Chat::default();
        chat.open(1);
        chat.reply_to(0);
        let data = encode(&chat).unwrap();
        let author = b"Nina Vale";
        // The reply is the first use of the name. Its excerpt follows a length.
        let at = data
            .windows(author.len())
            .position(|w| w == author)
            .unwrap();
        let mut unknown = data.clone();
        unknown[at] ^= 1;
        assert!(decode(&unknown).is_none());
        let mut split = data;
        split[at + author.len() + 4] = b'\n';
        assert!(decode(&split).is_none());
    }

    #[test]
    fn restart_preserves_recent_sends_and_unsent_unicode_on_their_own_threads() {
        let mut chat = Chat::default();
        chat.open(2);
        for n in 0..300 {
            chat.edit(format!("message {n}"));
            chat.send();
        }
        chat.edit("  hello\n🗺️\0".into());
        chat.open(1);
        chat.edit("مرحبا".into());
        let data = encode(&chat).unwrap();
        let mut restored = decode(&data).unwrap();
        assert_eq!(restored.selected(), Some(1));
        assert_eq!(restored.draft(), "مرحبا");
        restored.open(2);
        assert_eq!(restored.draft(), "  hello\n🗺️\0");
        let sent = restored.changes().nth(2).unwrap().added;
        assert_eq!(sent.len(), MESSAGES);
        assert_eq!(sent[0].body, "message 44");
        assert_eq!(sent.last().unwrap().body, "message 299");
        for end in [0, VERSION.len(), data.len() - 1] {
            assert!(decode(&data[..end]).is_none());
        }
    }

    #[test]
    fn an_edited_message_comes_back_in_place_and_stays_editable() {
        let mut chat = Chat::default();
        chat.open(1);
        let sent = chat.messages().len();
        for body in ["one", "two"] {
            chat.edit(body.into());
            chat.send();
        }
        chat.edit("unsent".into());
        let edited = "> Nina Vale: Maps\n  مرحبا 🗺️ ";
        assert!(chat.replace_sent(sent, "one", edited.into()));
        let mut restored = decode(&encode(&chat).unwrap()).unwrap();
        assert_eq!(restored.messages(), chat.messages());
        assert_eq!(restored.draft(), "unsent");
        assert!(!restored.can_edit(sent - 1));
        assert!(restored.replace_sent(sent, edited, "again".into()));
    }

    #[test]
    fn failed_save_keeps_the_previous_cache_and_bad_input_cannot_change_threads() {
        let path = std::env::temp_dir().join(format!("aulora-chat-{}", std::process::id()));
        let file = SessionFile::new(path.join("sample"));
        let mut chat = Chat::default();
        chat.open(0);
        chat.edit("earlier".into());
        file.save(&chat).unwrap();
        chat.edit("x".repeat(TEXT_LIMIT + 1));
        assert!(file.save(&chat).is_err());
        assert_eq!(file.load().unwrap().unwrap().draft(), "earlier");
        let mut data = fs::read(&file.0).unwrap();
        data[VERSION.len() + 5] ^= 1;
        fs::write(&file.0, data).unwrap();
        assert!(file.load().is_err());
        fs::remove_file(&file.0).unwrap();
        fs::remove_dir(path).unwrap();
    }
}
