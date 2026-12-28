//! How people write numbers and days where they are. The device knows the region, and nobody has
//! to choose one here.

/// What comes first in a day such as `03/04/2026`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Day,
    Month,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// Before the digits behind the whole number.
    pub decimal: char,
    /// Between thousands. Nothing where nobody knows, so that `1,234` isn't guessed at.
    pub group: Option<char>,
    /// Nothing where the year comes first, or where people write both.
    pub order: Option<Order>,
}

/// An unknown one. Numbers are shown with a point then.
impl Default for Region {
    fn default() -> Self {
        Self {
            decimal: '.',
            group: None,
            order: None,
        }
    }
}

const BLANK: char = '\u{a0}';

impl Region {
    /// Of a name as systems write it, such as `de_DE.UTF-8`, `en-US` or `zh-Hans-CN`.
    pub fn of(name: &str) -> Self {
        let name = name.split(['.', '@']).next().unwrap_or_default();
        // Behind a single letter are other wishes, such as the first day of the week.
        let parts = name.split(['_', '-']);
        let mut parts = parts.take_while(|part| part.len() != 1);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let is_country = |part: &&str| {
            part.len() == 2 && part.bytes().all(|own| own.is_ascii_alphabetic()) || *part == "419"
        };
        let country = parts.find(is_country).map(str::to_ascii_uppercase);
        let known = |decimal, group, order| Self {
            decimal,
            group: Some(group),
            order,
        };
        let (day, month) = (Some(Order::Day), Some(Order::Month));
        // Where somebody says only the language, most who speak it write like this.
        let country = country.as_deref().unwrap_or(match language.as_str() {
            "de" | "da" | "nl" | "it" | "es" | "pt" | "el" | "tr" | "id" | "ro" | "hr" | "sl"
            | "sr" | "vi" | "is" => "DE",
            "fr" | "pl" | "cs" | "sk" | "ru" | "uk" | "bg" | "fi" | "nb" | "nn" | "no" | "et"
            | "lv" => "FR",
            "sv" | "lt" | "hu" => "SE",
            "ja" | "zh" | "ko" => "JP",
            _ => "",
        });
        match country {
            "US" | "PH" => known('.', ',', month),
            "GB" | "IE" | "AU" | "NZ" | "IN" | "PK" | "SG" | "MY" | "HK" | "NG" | "KE" | "EG"
            | "IL" | "TH" | "MX" | "MT" | "419" => known('.', ',', day),
            "CA" if language == "fr" => known(',', BLANK, None),
            "CA" | "JP" | "CN" | "KR" | "TW" => known('.', ',', None),
            "CH" | "LI" => known('.', '’', day),
            "DE" | "AT" | "LU" | "NL" | "BE" | "IT" | "ES" | "PT" | "BR" | "DK" | "GR" | "TR"
            | "ID" | "AR" | "CL" | "CO" | "RO" | "HR" | "SI" | "RS" | "VN" | "IS" => {
                known(',', '.', day)
            }
            "FR" | "PL" | "CZ" | "SK" | "RU" | "UA" | "BG" | "FI" | "NO" | "EE" | "LV" => {
                known(',', BLANK, day)
            }
            "SE" | "LT" | "HU" => known(',', BLANK, None),
            _ => Self::default(),
        }
    }

    /// The numbers of this one with the days of another. Some systems let people choose both.
    #[must_use]
    pub fn with_days_of(self, other: Self) -> Self {
        Self {
            order: other.order,
            ..self
        }
    }

    /// A bare number as it is shown and typed. It has no thousands.
    pub fn number(self, value: f64) -> String {
        let own = value.to_string();
        match self.decimal {
            '.' => own,
            decimal => own.replace('.', decimal.encode_utf8(&mut [0; 4])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_is_known_by_the_name_that_a_system_gives_it() {
        let day = Some(Order::Day);
        for (name, decimal, group, order) in [
            ("de_DE.UTF-8", ',', Some('.'), day),
            // The language of the menus isn't what decides.
            ("en_DE@currency=EUR", ',', Some('.'), day),
            ("en-US", '.', Some(','), Some(Order::Month)),
            ("en-GB", '.', Some(','), day),
            ("de-CH", '.', Some('’'), day),
            ("fr", ',', Some(BLANK), day),
            ("sv-SE", ',', Some(BLANK), None),
            ("zh-Hans-CN", '.', Some(','), None),
            ("es-419", '.', Some(','), day),
            ("de-u-fw-mon", ',', Some('.'), day),
            ("en-GB-u-fw-mon-mu-celsius", '.', Some(','), day),
            // Both write numbers with a point, and that is all that is sure.
            ("en", '.', None, None),
            ("C.UTF-8", '.', None, None),
            ("", '.', None, None),
        ] {
            let wanted = Region {
                decimal,
                group,
                order,
            };
            assert_eq!(Region::of(name), wanted, "{name}");
        }
        assert_eq!(Region::of("de").number(-1234.5), "-1234,5");
        let both = Region::of("en_US").with_days_of(Region::of("en_GB"));
        assert_eq!((both.group, both.order), (Some(','), day));
    }
}
