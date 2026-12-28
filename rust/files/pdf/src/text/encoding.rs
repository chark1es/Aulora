//! What a simple font's codes and glyph names stand for.

/// The encodings a font can name, as the characters of codes 128 to 255. U+0000
/// marks a code that has none.
const MAC_ROMAN: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø\
    ¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄¤‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{0}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
const WINDOWS: &str = "€\u{0}‚ƒ„…†‡ˆ‰Š‹Œ\u{0}Ž\u{0}\u{0}‘’“”•–—˜™š›œ\u{0}žŸ";
const STANDARD: &str = "\u{0}¡¢£⁄¥ƒ§¤'“«‹›ﬁﬂ\u{0}–†‡·\u{0}¶•‚„”»…‰\u{0}¿\
    \u{0}`´ˆ˜¯˘˙¨\u{0}˚¸\u{0}˝˛ˇ—\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\u{0}\
    Æ\u{0}ª\u{0}\u{0}\u{0}\u{0}ŁØŒº\u{0}\u{0}\u{0}\u{0}\u{0}æ\u{0}\u{0}\u{0}ı\u{0}\u{0}łøœß\u{0}\u{0}\u{0}\u{0}";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Base {
    Standard,
    MacRoman,
    Windows,
}

impl Base {
    pub fn named(name: &[u8]) -> Option<Self> {
        match name {
            b"StandardEncoding" => Some(Self::Standard),
            b"MacRomanEncoding" => Some(Self::MacRoman),
            b"WinAnsiEncoding" => Some(Self::Windows),
            _ => None,
        }
    }

    pub fn character(self, code: u8) -> Option<char> {
        let listed = |table: &str, first: u8| {
            let at = usize::from(code.checked_sub(first)?);
            table.chars().nth(at).filter(|&c| c != '\0')
        };
        match (self, code) {
            (Self::Standard, 0x27) => Some('’'),
            (Self::Standard, 0x60) => Some('‘'),
            (_, 0x20..=0x7e) => Some(char::from(code)),
            (_, 0..=0x7f) => None,
            (Self::MacRoman, _) => listed(MAC_ROMAN, 0x80),
            (Self::Windows, 0x80..=0x9f) => listed(WINDOWS, 0x80),
            (Self::Windows, _) => Some(char::from(code)),
            (Self::Standard, _) => listed(STANDARD, 0xa0),
        }
    }
}

/// Glyph names that aren't the character itself, from the Adobe Glyph List:
/// those of the Latin encodings, and a few more that text often holds.
const NAMES: &str = "space  exclam ! quotedbl \" numbersign # dollar $ percent % ampersand & \
    quotesingle ' parenleft ( parenright ) asterisk * plus + comma , hyphen - period . slash / \
    zero 0 one 1 two 2 three 3 four 4 five 5 six 6 seven 7 eight 8 nine 9 colon : semicolon ; \
    less < equal = greater > question ? at @ bracketleft [ backslash \\ bracketright ] \
    asciicircum ^ underscore _ grave ` braceleft { bar | braceright } asciitilde ~ \
    exclamdown ¡ cent ¢ sterling £ currency ¤ yen ¥ brokenbar ¦ section § dieresis ¨ copyright © \
    ordfeminine ª guillemotleft « logicalnot ¬ registered ® macron ¯ degree ° plusminus ± \
    twosuperior ² threesuperior ³ acute ´ mu µ paragraph ¶ periodcentered · cedilla ¸ \
    onesuperior ¹ ordmasculine º guillemotright » onequarter ¼ onehalf ½ threequarters ¾ \
    questiondown ¿ Agrave À Aacute Á Acircumflex Â Atilde Ã Adieresis Ä Aring Å AE Æ Ccedilla Ç \
    Egrave È Eacute É Ecircumflex Ê Edieresis Ë Igrave Ì Iacute Í Icircumflex Î Idieresis Ï Eth Ð \
    Ntilde Ñ Ograve Ò Oacute Ó Ocircumflex Ô Otilde Õ Odieresis Ö multiply × Oslash Ø Ugrave Ù \
    Uacute Ú Ucircumflex Û Udieresis Ü Yacute Ý Thorn Þ germandbls ß agrave à aacute á \
    acircumflex â atilde ã adieresis ä aring å ae æ ccedilla ç egrave è eacute é ecircumflex ê \
    edieresis ë igrave ì iacute í icircumflex î idieresis ï eth ð ntilde ñ ograve ò oacute ó \
    ocircumflex ô otilde õ odieresis ö divide ÷ oslash ø ugrave ù uacute ú ucircumflex û \
    udieresis ü yacute ý thorn þ ydieresis ÿ Amacron Ā amacron ā Abreve Ă abreve ă Aogonek Ą \
    aogonek ą Cacute Ć cacute ć Ccaron Č ccaron č Dcaron Ď dcaron ď Dcroat Đ dcroat đ Emacron Ē \
    emacron ē Edotaccent Ė edotaccent ė Eogonek Ę eogonek ę Ecaron Ě ecaron ě Gbreve Ğ gbreve ğ \
    Imacron Ī imacron ī Iogonek Į iogonek į Idotaccent İ dotlessi ı Lacute Ĺ lacute ĺ Lcaron Ľ \
    lcaron ľ Lslash Ł lslash ł Nacute Ń nacute ń Ncaron Ň ncaron ň Omacron Ō omacron ō \
    Ohungarumlaut Ő ohungarumlaut ő OE Œ oe œ Racute Ŕ racute ŕ Rcaron Ř rcaron ř Sacute Ś \
    sacute ś Scedilla Ş scedilla ş Scaron Š scaron š Tcaron Ť tcaron ť Umacron Ū umacron ū \
    Uring Ů uring ů Uhungarumlaut Ű uhungarumlaut ű Uogonek Ų uogonek ų Ydieresis Ÿ Zacute Ź \
    zacute ź Zdotaccent Ż zdotaccent ż Zcaron Ž zcaron ž florin ƒ circumflex ˆ caron ˇ breve ˘ \
    dotaccent ˙ ring ˚ ogonek ˛ tilde ˜ hungarumlaut ˝ endash – emdash — quoteleft ‘ quoteright ’ \
    quotesinglbase ‚ quotedblleft “ quotedblright ” quotedblbase „ dagger † daggerdbl ‡ bullet • \
    ellipsis … perthousand ‰ guilsinglleft ‹ guilsinglright › fraction ⁄ Euro € trademark ™ \
    minus − partialdiff ∂ Delta ∆ product ∏ summation ∑ radical √ infinity ∞ integral ∫ \
    approxequal ≈ notequal ≠ lessequal ≤ greaterequal ≥ lozenge ◊ arrowleft ← arrowup ↑ \
    arrowright → arrowdown ↓ alpha α beta β gamma γ delta δ epsilon ε zeta ζ eta η theta θ iota ι \
    kappa κ lambda λ nu ν xi ξ omicron ο pi π rho ρ sigma σ tau τ upsilon υ phi φ chi χ psi ψ \
    omega ω Gamma Γ Theta Θ Lambda Λ Xi Ξ Pi Π Sigma Σ Phi Φ Psi Ψ Omega Ω ff ﬀ fi ﬁ fl ﬂ ffi ﬃ \
    ffl ﬄ nbspace \u{a0} sfthyphen \u{ad}";

fn hexadecimal(digits: &str) -> Option<char> {
    let digit = |b: u8| b.is_ascii_digit() || (b'A'..=b'F').contains(&b);
    let sound = digits.bytes().all(digit);
    let code = u32::from_str_radix(digits, 16).ok().filter(|_| sound)?;
    char::from_u32(code).filter(|c| !c.is_control())
}

/// One component of a glyph name.
fn component(name: &str) -> Option<String> {
    let mut letters = name.chars();
    if let (Some(only), None) = (letters.next(), letters.next()) {
        return only.is_ascii_alphabetic().then(|| only.to_string());
    }
    if let Some(digits) = name.strip_prefix("uni")
        && digits.len() >= 4
        && digits.len().is_multiple_of(4)
        && digits.is_ascii()
    {
        let codes = (0..digits.len()).step_by(4);
        return codes.map(|at| hexadecimal(&digits[at..at + 4])).collect();
    }
    if let Some(digits) = name.strip_prefix('u')
        && (4..=6).contains(&digits.len())
        && let Some(found) = hexadecimal(digits)
    {
        return Some(found.to_string());
    }
    if name == "space" {
        return Some(" ".to_owned());
    }
    let mut words = NAMES.split(' ').filter(|word| !word.is_empty()).skip(1);
    while let (Some(listed), Some(character)) = (words.next(), words.next()) {
        if listed == name {
            return Some(character.to_owned());
        }
    }
    None
}

/// What a glyph's name stands for, by the Adobe Glyph List's rules: anything
/// after a full stop is a variant, and an underscore joins a ligature's parts.
pub(crate) fn glyph(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    let name = name.split('.').next().filter(|n| !n.is_empty())?;
    name.split('_').map(component).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_table_has_its_length() {
        assert_eq!(MAC_ROMAN.chars().count(), 128);
        assert_eq!(WINDOWS.chars().count(), 32);
        assert_eq!(STANDARD.chars().count(), 96);
        assert_eq!(NAMES.split(' ').filter(|w| !w.is_empty()).count() % 2, 1);
    }

    #[test]
    fn codes_and_names_stand_for_characters() {
        let read = |base: Base, code| base.character(code);
        assert_eq!(read(Base::Windows, 0x93), Some('“'));
        assert_eq!(read(Base::Windows, 0x81), None);
        assert_eq!(read(Base::Windows, 0xe9), Some('é'));
        assert_eq!(read(Base::MacRoman, 0x8e), Some('é'));
        assert_eq!(read(Base::MacRoman, 0xff), Some('ˇ'));
        assert_eq!(read(Base::Standard, 0xae), Some('ﬁ'));
        assert_eq!(read(Base::Standard, 0xfb), Some('ß'));
        assert_eq!(read(Base::Standard, 0xd0), Some('—'));
        for (name, text) in [
            ("A", Some("A")),
            ("space", Some(" ")),
            ("eacute", Some("é")),
            ("a.alt", Some("a")),
            ("f_f_i", Some("ffi")),
            ("uni00410042", Some("AB")),
            ("u1F600", Some("😀")),
            ("nbspace", Some("\u{a0}")),
            ("g123", None),
            (".notdef", None),
        ] {
            assert_eq!(glyph(name.as_bytes()).as_deref(), text, "{name}");
        }
    }
}
