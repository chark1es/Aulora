//! GIF: blocks, one after the other.
use crate::{
    Why,
    edits::{Piece, push},
    source::Source,
};

/// Programs can add blocks under a name of their own. These say how often an animation
/// repeats, and which colours are meant.
const NEEDED: [&[u8; 11]; 3] = [b"NETSCAPE2.0", b"ANIMEXTS1.0", b"ICCRGBG1012"];

/// The size of a table of colours, from the byte that says whether there is one.
fn colours(flags: u8) -> u64 {
    if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    }
}

/// The end of a row of blocks of up to 255 bytes, behind the empty one that ends it.
async fn blocks(source: &mut Source, mut at: u64) -> Result<u64, Why> {
    loop {
        let length = u64::from(source.byte(at).await?);
        at += 1 + length;
        if length == 0 {
            return Ok(at);
        }
    }
}

pub async fn pieces(source: &mut Source) -> Result<Vec<Piece>, Why> {
    let mut at = 13 + colours(source.byte(10).await?);
    if at > source.size {
        return Err(Why::Damaged);
    }
    let mut all = vec![Piece::Keep(0..at)];
    let mut drawn = false;
    // Many files lack their last byte, and are shown all the same.
    while at < source.size {
        let start = at;
        let keep = match source.byte(at).await? {
            0x3b => {
                push(&mut all, Piece::Keep(at..at + 1));
                break;
            }
            0x2c => {
                drawn = true;
                let table = colours(source.byte(at + 9).await?);
                at = blocks(source, at + 11 + table).await?;
                true
            }
            0x21 => {
                let label = source.byte(at + 1).await?;
                at = blocks(source, at + 2).await?;
                match label {
                    // A text that is drawn, and how long a frame is shown.
                    0x01 | 0xf9 => true,
                    0xff if at - start >= 14 => {
                        let name: [u8; 12] = source.array(start + 2).await?;
                        name[0] == 11 && NEEDED.iter().any(|needed| name[1..] == needed[..])
                    }
                    _ => false,
                }
            }
            _ => return Err(Why::Damaged),
        };
        if keep {
            push(&mut all, Piece::Keep(start..at));
        } else {
            source.listen(start..at).await?;
        }
    }
    if drawn { Ok(all) } else { Err(Why::Damaged) }
}
