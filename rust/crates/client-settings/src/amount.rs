//! Limits in bytes, as people read and write them. There is no floating point here: reading it
//! brings 13 kB into a web page.

const UNITS: [(&str, i64); 3] = [("GiB", 1 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)];

/// A limit in the form in which [`parse_bytes`] reads it, without rounding it.
pub fn bytes(bytes: i64) -> String {
    if bytes == 0 {
        return "0".into();
    }
    let unit = UNITS.iter().find(|(_, size)| bytes % size == 0);
    unit.map_or_else(
        || format!("{bytes} bytes"),
        |(name, size)| format!("{} {name}", bytes / size),
    )
}

/// An amount that someone compares with others, such as `1.5 GiB`.
pub fn size(bytes: i64) -> String {
    let mut units = [("TiB", 1 << 40)].into_iter().chain(UNITS);
    let unit = units.find(|(_, size)| bytes >= *size);
    let Some((name, unit)) = unit else {
        return format!("{bytes} bytes");
    };
    let (whole, tenth) = (bytes / unit, bytes % unit * 10 / unit);
    if whole < 10 && tenth > 0 {
        format!("{whole}.{tenth} {name}")
    } else {
        format!("{whole} {name}")
    }
}

/// A limit as someone types it, such as `25 MB`, `1.5 GiB` or `4096`, with up to three digits
/// behind the point.
pub fn parse_bytes(text: &str) -> Option<i64> {
    let text = text.trim().to_ascii_lowercase();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    let unit: i64 = match unit.trim() {
        "" | "b" | "byte" | "bytes" => 1,
        "kb" => 1_000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "tb" => 1_000_000_000_000,
        "k" | "kib" => 1 << 10,
        "m" | "mib" => 1 << 20,
        "g" | "gib" => 1 << 30,
        "t" | "tib" => 1 << 40,
        _ => return None,
    };
    let (whole, part) = number.split_once('.').unwrap_or((number, "0"));
    if part.len() > 3 {
        return None;
    }
    let below = 10_i64.pow(part.len() as u32);
    let part = part.parse::<i64>().ok()? * unit / below;
    let whole = whole.parse::<i64>().ok()?;
    whole.checked_mul(unit)?.checked_add(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_reads_back_as_it_was() {
        for limit in [0, 1, 1023, 1024, 25 << 20, 25_000_000, 16 << 30, i64::MAX] {
            assert_eq!(parse_bytes(&bytes(limit)), Some(limit), "{limit}");
        }
        assert_eq!(parse_bytes(" 25mb "), Some(25_000_000));
        assert_eq!(parse_bytes("0.5 GiB"), Some(512 << 20));
        assert_eq!(parse_bytes("1.5 TiB"), Some(3 << 39));
        for bad in [
            "",
            "-1",
            "1 xb",
            "1.2.3 MB",
            "1. MB",
            ".5 MB",
            "1.2345 MB",
            "99999999999 TB",
            ".",
        ] {
            assert_eq!(parse_bytes(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_amount_is_short() {
        for (bytes, words) in [
            (0, "0 bytes"),
            (1023, "1023 bytes"),
            (1536, "1.5 KiB"),
            (25 << 20, "25 MiB"),
            (16 << 30, "16 GiB"),
            (i64::MAX, "8388607 TiB"),
        ] {
            assert_eq!(size(bytes), words);
        }
    }
}
