//! What a save ID stands for. The encoding is written out by hand and carries a
//! version, so that a field added to a command later cannot change the digest of
//! one already stored.

use crate::{Actor, Choice, Command, Digests, Fork, Member, Side};

const CURRENT: u8 = 1;

/// The digest and length of the bytes a command brings.
pub(crate) type Content<'a> = Option<(&'a [u8], i64)>;

#[derive(Default)]
struct Encoding(Vec<u8>);

impl Encoding {
    fn text(&mut self, value: &[u8]) {
        self.number(value.len() as i64);
        self.0.extend_from_slice(value);
    }

    fn number(&mut self, value: i64) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn members(&mut self, access: &[Member]) {
        self.number(access.len() as i64);
        for member in access {
            self.text(member.member.as_bytes());
            self.number(i64::from(member.editor));
        }
    }

    fn fork(&mut self, fork: &Fork) {
        self.text(match fork.keep {
            Side::Head => b"keep-head",
            Side::Branch => b"keep-branch",
        });
        self.text(fork.file.as_bytes());
        self.text(fork.name.as_bytes());
        self.members(&fork.access);
    }

    fn command_v1(&mut self, command: &Command) {
        self.text(command.file().as_bytes());
        self.text(command.save().as_bytes());
        match command {
            Command::Create(c) => {
                self.text(b"create");
                self.text(c.name.as_bytes());
                self.text(c.format.as_str().as_bytes());
                self.members(&c.access);
            }
            Command::Save(c) => {
                self.text(b"save");
                self.number(c.base);
            }
            // Not the base: a repeat must find the first import of the revision.
            Command::Import(c) => {
                self.text(b"import");
                self.text(c.link.as_bytes());
                self.text(c.drive_file.as_bytes());
                self.text(c.remote_revision.as_bytes());
            }
            // Nor where it hangs: that is judged when it commits.
            Command::Capture(c) => {
                self.text(b"capture");
                self.text(c.link.as_bytes());
                self.text(c.drive_file.as_bytes());
                self.text(c.remote_revision.as_bytes());
            }
            Command::Resolve(c) => {
                self.text(b"resolve");
                for number in [c.conflict, c.head, c.tip] {
                    self.number(number);
                }
                match &c.choice {
                    Choice::Head => self.text(b"head"),
                    Choice::Branch => self.text(b"branch"),
                    Choice::Merged => self.text(b"merged"),
                    Choice::KeepBoth(fork) => {
                        self.text(b"keep-both");
                        self.fork(fork);
                    }
                }
            }
        }
    }
}

/// The retry epoch is deliberately left out: a session renewal must not turn a
/// repeat of a committed command into a different one.
fn encode(
    digests: &Digests,
    version: u8,
    member: &str,
    command: &Command,
    content: Content,
) -> Option<Vec<u8>> {
    if version != 1 {
        return None;
    }
    let mut encoding = Encoding::default();
    encoding.text(b"aulora-files-command");
    encoding.number(i64::from(version));
    encoding.text(member.as_bytes());
    encoding.command_v1(command);
    if let Some((digest, length)) = content {
        encoding.text(digest);
        encoding.number(length);
    }
    Some([&[version][..], &digests.tag("command", &encoding.0)].concat())
}

impl Command {
    pub(crate) fn payload(&self, digests: &Digests, actor: &Actor, content: Content) -> Vec<u8> {
        encode(digests, CURRENT, &actor.member, self, content).expect("the current version")
    }

    /// Whether `stored`, of whatever version, names this command.
    pub(crate) fn is_payload(
        &self,
        digests: &Digests,
        stored: &[u8],
        actor: &Actor,
        content: Content,
    ) -> bool {
        let version = stored.first().copied().unwrap_or_default();
        encode(digests, version, &actor.member, self, content).is_some_and(|ours| ours == stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Save;

    fn save(epoch: i64) -> Command {
        Command::Save(Save {
            file: "00000000000000000000000000000001".into(),
            save: "s".into(),
            epoch,
            base: 7,
        })
    }

    #[test]
    fn version_one_never_changes() {
        let digests = Digests::new(zeroize::Zeroizing::new([7; 32]));
        let encoded = encode(&digests, 1, "mira", &save(1), Some((&[9; 32], 3))).unwrap();
        let hex: String = encoded.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "011d954a6a3fc9e64dd88ba92450e290c146018b0f74324c75bc0e04be6700cb84"
        );
        // Nor does the epoch take part.
        assert_eq!(
            encode(&digests, 1, "mira", &save(2), Some((&[9; 32], 3))),
            Some(encoded)
        );
        assert_eq!(encode(&digests, 2, "mira", &save(1), None), None);
    }
}
