//! Version and release-tag helpers (Update/Version.vanta).
//!
//! A version part is plain decimal digits that fit a signed 32-bit int. Text is
//! handled as characters, not bytes, like the Vanta original, so a tag with
//! non-ASCII letters in it is cut in the same places.

use std::cmp::Ordering;

const MAX_PART: i64 = 2_147_483_647;

fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn starts_with_digit(text: &str) -> bool {
    text.chars().next().is_some_and(is_digit)
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(is_digit)
}

/// "4.0" -> "4.0" and "v4.0" -> "4.0"; only one leading "v" is removed.
pub fn strip_v(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// Strips one leading "v" and any non-numeric suffix ("v4.1-DEMO2" -> "4.1").
/// A value that doesn't start with a digit is returned unchanged ("edge").
pub fn tag_base_version(tag: &str) -> String {
    let stripped = strip_v(tag);
    if !starts_with_digit(stripped) {
        return stripped.to_string();
    }
    // Keep [0-9]+(\.[0-9]+)*: a dot only counts when a digit follows it.
    let chars: Vec<char> = stripped.chars().collect();
    let mut accepted = 0;
    for (index, &c) in chars.iter().enumerate() {
        if is_digit(c) {
            accepted = index + 1;
        } else {
            let digit_follows = chars.get(index + 1).is_some_and(|&next| is_digit(next));
            if c != '.' || !digit_follows {
                break;
            }
        }
    }
    chars[..accepted].iter().collect()
}

/// Dotted digits with no empty part ("4", "4.0.1"); no size limit.
fn is_dotted_digits(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(all_digits)
}

/// Non-empty, and every dot-separated part is a decimal 32-bit int.
pub fn is_numeric(version: &str) -> bool {
    if !is_dotted_digits(version) {
        return false;
    }
    // A part longer than 10 digits is bigger than any 32-bit int.
    version
        .split('.')
        .all(|part| part.len() <= 10 && part.parse::<i64>().is_ok_and(|n| n <= MAX_PART))
}

/// Numeric versions sort before non-numeric refs, which compare byte-wise.
/// Numeric versions compare part by part, missing parts counting as 0.
pub fn compare(a: &str, b: &str) -> Ordering {
    let a_numeric = is_numeric(a);
    let b_numeric = is_numeric(b);
    if a_numeric != b_numeric {
        return if a_numeric {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    if !a_numeric {
        return a.cmp(b);
    }
    // Both are numeric, so every part parses.
    let a_parts: Vec<i64> = a.split('.').map(|part| part.parse().unwrap_or(0)).collect();
    let b_parts: Vec<i64> = b.split('.').map(|part| part.parse().unwrap_or(0)).collect();
    let count = a_parts.len().max(b_parts.len());
    for index in 0..count {
        let av = a_parts.get(index).copied().unwrap_or(0);
        let bv = b_parts.get(index).copied().unwrap_or(0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

pub fn version_less_than(a: &str, b: &str) -> bool {
    a != b && compare(a, b) == Ordering::Less
}

/// A final release tag: "v" followed by dotted digits ("v4.0", "v3.14").
pub fn is_final_release_tag(tag: &str) -> bool {
    tag.starts_with('v') && is_dotted_digits(strip_v(tag))
}

const DEMO_MARKERS: [&str; 14] = [
    "ALPHA", "Alpha", "alpha", "DEMO", "Demo", "demo", "Dev", "dev", "Pre", "pre", "RC", "Rc",
    "rC", "rc",
];

/// A development release tag: an optional "v", a digit, then somewhere after that
/// digit one of the markers (ALPHA, DEMO, Dev, Pre, RC in their spelled variants).
pub fn is_demo_release_tag(tag: &str) -> bool {
    let mut rest = tag;
    if tag.starts_with('v') && starts_with_digit(strip_v(tag)) {
        rest = strip_v(tag);
    }
    if !starts_with_digit(rest) {
        return false;
    }
    // The first character is an ASCII digit, so it's one byte long.
    let after_first_digit = &rest[1..];
    DEMO_MARKERS
        .iter()
        .any(|marker| after_first_digit.contains(marker))
}

/// Orders tags by base version, then byte-wise to break ties.
fn compare_tags(a: &str, b: &str) -> Ordering {
    match compare(&tag_base_version(a), &tag_base_version(b)) {
        Ordering::Equal => a.cmp(b),
        other => other,
    }
}

/// The newest tag ("" when there are none). The first of equal tags wins.
pub fn latest_tag<'a>(tags: impl IntoIterator<Item = &'a str>) -> String {
    let mut best: Option<&str> = None;
    for tag in tags {
        match best {
            Some(current) if compare_tags(tag, current) != Ordering::Greater => {}
            _ => best = Some(tag),
        }
    }
    best.unwrap_or("").to_string()
}
