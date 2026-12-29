//! A download on its way into a copy that a player reads. Whoever loads it hands over the parts and
//! asks [`Coming::next`] which one comes next.

use aulora_media_kind::{Coming, Kind, LocalCopy};

use crate::Problem;

/// What to say if there is no copy because of the disk.
pub const NO_ROOM: &str = "This computer has no room for a copy to play.";

/// How far a sound or a film is that somebody wants to play.
pub enum Play {
    /// So many bytes are here, and it isn't known yet what they are.
    Loading {
        done: u64,
        all: u64,
    },
    /// Enough is here to begin, and the rest is on its way.
    Coming {
        coming: Coming,
        kind: Kind,
        done: u64,
        all: u64,
    },
    Here(LocalCopy, Kind),
    /// Why, for the person.
    Failed(String),
}

/// What came of a part.
pub enum Written {
    /// More has to come. It says what is in the file once that is known.
    Part(Option<Kind>),
    All(LocalCopy, Kind),
}

/// Writes the part that begins at `from`, and says what there is to play. `kind` is what is known
/// already. It asks the disk, so call it away from the interface's thread.
///
/// # Errors
///
/// Why nothing plays, for the person. Then call [`Coming::cut`], because a player can wait for the
/// rest.
pub fn write(
    coming: &Coming,
    from: u64,
    bytes: &[u8],
    kind: Option<Kind>,
) -> Result<Written, String> {
    coming.put(from, bytes).map_err(|_| NO_ROOM)?;
    let kind = match kind {
        Some(kind) => Some(kind),
        None => {
            let refused = |refused| Problem::from(refused).to_string();
            coming.look_at().map_err(refused)?
        }
    };
    if !coming.is_whole() {
        return Ok(Written::Part(kind));
    }
    let kind = kind.ok_or_else(|| Problem::Unread.to_string())?;
    let copy = coming.finish(kind.ending).map_err(|_| NO_ROOM)?;
    Ok(Written::All(copy, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_media_kind::samples;

    #[test]
    fn a_film_can_begin_with_its_ends_and_is_whole_with_the_middle() {
        const PART: usize = 1_000;
        let film = samples::long_film(2 * PART);
        let place = std::env::temp_dir().join(format!("aulora-taking-{}", std::process::id()));
        let copy = LocalCopy::begin(&place).unwrap();
        let coming = Coming::new(copy, film.len() as u64, PART as u64).unwrap();
        let mut kind = None;
        let mut from = 0;
        let copy = loop {
            let end = film.len().min(from + PART);
            match write(&coming, from as u64, &film[from..end], kind.take()).unwrap() {
                Written::All(copy, _) => break copy,
                Written::Part(found) => kind = found,
            }
            from = usize::try_from(coming.next().unwrap()).unwrap();
        };
        assert_eq!(std::fs::read(copy.path()).unwrap(), film);

        // Whatever it is called, a list of addresses is no film.
        let list = b"#EXTM3U\nhttps://example.org/a.ts\n";
        let copy = LocalCopy::begin(&place).unwrap();
        let coming = Coming::new(copy, list.len() as u64, PART as u64).unwrap();
        let refused = write(&coming, 0, list, None).err().unwrap();
        assert!(
            refused.contains("can’t play this kind of file"),
            "{refused}"
        );
        drop(coming);
        aulora_media_kind::clear(&place);
    }
}
