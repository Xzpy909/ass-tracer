//! Lenient number reading: the longest numeric prefix counts, anything else
//! is zero. This is what existing renderers do, and scripts rely on it.

/// Byte length of the digits at the start of `s`.
fn digits(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_digit).count()
}

/// Byte length of an optional sign at the start of `s`.
fn sign(s: &str) -> usize {
    usize::from(s.starts_with(['+', '-']))
}

/// Splits a decimal number off the start of `s`.
///
/// The result is always finite.
pub(crate) fn split_float(s: &str) -> Option<(f64, &str)> {
    let mut end = sign(s);
    let whole = digits(&s[end..]);
    end += whole;
    let mut fraction = 0;
    if s[end..].starts_with('.') {
        fraction = digits(&s[end + 1..]);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return None;
    }
    if s[end..].starts_with(['e', 'E']) {
        let exponent = end + 1 + sign(&s[end + 1..]);
        let count = digits(&s[exponent..]);
        if count > 0 {
            end = exponent + count;
        }
    }
    let value: f64 = s[..end].parse().ok()?;
    Some((value.clamp(f64::MIN, f64::MAX), &s[end..]))
}

pub(crate) fn float(s: &str) -> f64 {
    split_float(s.trim_start()).map_or(0.0, |(value, _)| value)
}

/// Reads a whole number, stopping at a decimal point. Saturates.
pub(crate) fn int(s: &str) -> i32 {
    let s = s.trim_start();
    let start = sign(s);
    let magnitude = s[start..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i32, |n, b| {
            n.saturating_mul(10).saturating_add(i32::from(b - b'0'))
        });
    if s.starts_with('-') {
        -magnitude
    } else {
        magnitude
    }
}

/// Reads a whole number from a style, an event or a header: hexadecimal after
/// `&H` or `0x`, else decimal. Keeps the low 32 bits.
pub(crate) fn field(s: &str) -> i32 {
    let s = s.trim_start();
    let is_hex = s.get(..2).is_some_and(|start| {
        let start = start.to_ascii_lowercase();
        start == "&h" || start == "0x"
    });
    let (s, base) = if is_hex { (&s[2..], 16) } else { (s, 10) };
    let add = |n: u32, digit: u32| n.wrapping_mul(base).wrapping_add(digit);
    let (is_negative, magnitude) = magnitude(s, base, add);
    let value = if is_negative {
        magnitude.wrapping_neg()
    } else {
        magnitude
    };
    value as i32
}

/// Reads a hexadecimal number as colour and alpha tags have it. Saturates.
pub(crate) fn hex(s: &str) -> i32 {
    let add = |n: u32, digit: u32| n.saturating_mul(16).saturating_add(digit);
    let (is_negative, magnitude) = magnitude(s.trim_start_matches(['&', 'H']), 16, add);
    let value = if is_negative {
        -i64::from(magnitude)
    } else {
        i64::from(magnitude)
    };
    value.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// Reads an optional sign and digits in the given base.
fn magnitude(s: &str, base: u32, add: impl Fn(u32, u32) -> u32) -> (bool, u32) {
    let s = s.trim_start();
    let digits = &s[sign(s)..];
    let digits = match digits.get(..2) {
        Some("0x" | "0X") if base == 16 => &digits[2..],
        _ => digits,
    };
    let digits = digits.chars().map_while(|c| c.to_digit(base));
    (s.starts_with('-'), digits.fold(0, add))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats() {
        assert_eq!(float(" 12.5px"), 12.5);
        assert_eq!(float("-.5"), -0.5);
        assert_eq!(float("3."), 3.0);
        assert_eq!(float("1e2"), 100.0);
        assert_eq!(float("1em"), 1.0);
        assert_eq!(float("1e999"), f64::MAX);
        for junk in ["", ".", "-", "+.", "abc", "nan", "inf", "é1"] {
            assert_eq!(float(junk), 0.0, "{junk:?}");
        }
        assert_eq!(split_float("1.5.5"), Some((1.5, ".5")));
    }

    #[test]
    fn ints() {
        assert_eq!(int(" 42abc"), 42);
        assert_eq!(int("-7.9"), -7);
        assert_eq!(int("99999999999999"), i32::MAX);
        assert_eq!(int("x"), 0);
    }

    #[test]
    fn fields() {
        assert_eq!(field(" 42abc"), 42);
        assert_eq!(field("+5"), 5);
        assert_eq!(field("&h1F"), 31);
        assert_eq!(field("0X1f"), 31);
        assert_eq!(field("&H -1"), -1);
        assert_eq!(field("&H0x10"), 16);
        assert_eq!(field("4294967295"), -1);
        assert_eq!(field("&H1FF00FF00"), 0xff00_ff00u32 as i32);
        for junk in ["", "&", "&H", "x", "é1", "- 5"] {
            assert_eq!(field(junk), 0, "{junk:?}");
        }
    }

    #[test]
    fn hexadecimal_tags() {
        assert_eq!(hex("&H1f&"), 31);
        assert_eq!(hex("&&HH1f"), 31);
        assert_eq!(hex("0x1f"), 31);
        assert_eq!(hex("1F"), 31);
        assert_eq!(hex("&H-1&"), -1);
        assert_eq!(hex("&HFFFFFFFF&"), i32::MAX);
        assert_eq!(hex("-FFFFFFFFFFFF"), i32::MIN);
        // These are not skipped in between.
        for junk in ["", "&", "&h1F", " &H1F", "#1F"] {
            assert_eq!(hex(junk), 0, "{junk:?}");
        }
    }
}
