//! Reading and writing `anix.<key> = <value>;` settings in anix.nix.
//!
//! The old Shell `anix set` wrote values with sed, so a value could break the
//! sed command (a line break even let the rest run as sed commands, and sed's
//! `e` runs a shell command), and a setting written in another form was left
//! alone while anix printed success. Here a value is written as a proper Nix
//! literal: a string is escaped the way Nix reads it, so any text is safe, and
//! only the one setting changes. Anything this doesn't understand is refused.

use crate::list::{EditError, Outcome, Scanner};

/// A value to write. Strings are escaped for Nix; bools and ints are written as is.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Bool(bool),
    Int(i64),
}

impl Value {
    /// Read a value given on the command line as `string`, `bool` or `int`.
    pub fn parse(kind: &str, text: &str) -> Result<Value, EditError> {
        match kind {
            "string" => Ok(Value::Str(text.to_string())),
            "bool" => match text {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err(EditError::BadName(format!(
                    "Not a bool (true or false): {text}"
                ))),
            },
            "int" => text
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| EditError::BadName(format!("Not a whole number: {text}"))),
            _ => Err(EditError::BadName(format!(
                "Unknown value type: {kind} (use string, bool or int)"
            ))),
        }
    }

    /// The value as Nix source.
    pub fn to_nix(&self) -> String {
        match self {
            Value::Str(text) => nix_string(text),
            Value::Bool(value) => value.to_string(),
            Value::Int(value) => value.to_string(),
        }
    }
}

/// A Nix double-quoted string holding exactly `text`.
pub fn nix_string(text: &str) -> String {
    let mut out = String::from("\"");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // "${" would start Nix antiquotation (code inside a string).
            '$' if chars.peek() == Some(&'{') => out.push_str("\\$"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of a plain value (a string with no antiquotation, a bool or an
/// int), or None for anything else, such as `lib.mkDefault "UTC"`.
pub fn decode(raw: &str) -> Option<Value> {
    let raw = raw.trim();
    match raw {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        _ => {}
    }
    if let Ok(number) = raw.parse::<i64>() {
        return Some(Value::Int(number));
    }
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut text = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => text.push('\n'),
                'r' => text.push('\r'),
                't' => text.push('\t'),
                other => text.push(other),
            },
            // An unescaped quote ends the string early: this isn't one string.
            '"' => return None,
            '$' if chars.peek() == Some(&'{') => return None,
            _ => text.push(c),
        }
    }
    Some(Value::Str(text))
}

const KEYWORDS: [&str; 10] = [
    "assert", "else", "if", "in", "inherit", "let", "or", "rec", "then", "with",
];

/// A setting name under `anix.`, such as `hostname` or `gaming.steam`.
pub fn check_key(key: &str) -> Result<(), EditError> {
    let bad = || EditError::BadName(format!("Invalid setting name: {key}"));
    for part in key.split('.') {
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            return Err(bad());
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err(bad());
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '\'') {
            return Err(bad());
        }
        if KEYWORDS.contains(&part) {
            return Err(bad());
        }
    }
    Ok(())
}

/// One `path = value;` in the body of anix.nix.
#[derive(Debug)]
pub struct Assignment {
    pub path: String,
    /// Just after the `=`.
    pub value_start: usize,
    /// The `;` that ends it.
    pub value_end: usize,
}

/// Every `path = value;` directly in the module body (brace depth 1), in order.
pub fn assignments(text: &str) -> Result<Vec<Assignment>, EditError> {
    let mut scanner = Scanner::new(text);
    let mut found = Vec::new();
    let mut depth = 0;
    // The last byte that wasn't whitespace or a comment: a setting starts
    // right after "{" or ";".
    let mut last = b'{';
    while let Some(byte) = scanner.peek() {
        if byte.is_ascii_whitespace() {
            scanner.pos += 1;
            continue;
        }
        // A comment doesn't change where a setting may start; a string does.
        let is_comment = byte == b'#' || scanner.starts_with("/*");
        if scanner.skip_comment_or_string()? {
            if !is_comment {
                last = b'"';
            }
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        let starts_name = byte.is_ascii_alphabetic() || byte == b'_';
        if depth == 1 && starts_name && (last == b'{' || last == b';') {
            let path = scanner.read_name();
            scanner.skip_trivia()?;
            if scanner.peek() == Some(b'=') && !scanner.starts_with("==") {
                scanner.pos += 1;
                let value_start = scanner.pos;
                let value_end = find_value_end(&mut scanner)?;
                found.push(Assignment {
                    path,
                    value_start,
                    value_end,
                });
                scanner.pos = value_end + 1;
                last = b';';
            } else {
                last = b'a';
            }
            continue;
        }
        last = byte;
        scanner.pos += 1;
    }
    Ok(found)
}

/// From just after `=`, the position of the `;` that ends the value.
/// A `let ... in` inside the value has its own `;`s, which don't end it.
fn find_value_end(scanner: &mut Scanner) -> Result<usize, EditError> {
    let mut open_lets = 0;
    loop {
        if scanner.skip_comment_or_string()? {
            continue;
        }
        match scanner.peek() {
            None => return Err(Scanner::unclosed("setting (no ';')")),
            Some(b';') if open_lets == 0 => return Ok(scanner.pos),
            Some(b'(') | Some(b'[') | Some(b'{') => scanner.skip_group()?,
            // `==`, `!=`, `<=` and `>=` are comparisons; a lone `=` outside a
            // `let` starts the next setting, so this one is missing its `;`.
            // Reading on to the next `;` would swallow that setting.
            Some(b'=') if open_lets == 0 => {
                let before = scanner.pos.checked_sub(1).map(|at| scanner.text[at]);
                if scanner.starts_with("==") {
                    scanner.pos += 2;
                } else if matches!(before, Some(b'!' | b'<' | b'>' | b'=')) {
                    scanner.pos += 1;
                } else {
                    let line = scanner.text[..scanner.pos]
                        .iter()
                        .filter(|b| **b == b'\n')
                        .count()
                        + 1;
                    return Err(EditError::NotUnderstood(format!(
                        "the setting before line {line} is missing its ';'"
                    )));
                }
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                // Read whole words, so `outlet` or `index` aren't `let` or `in`.
                match scanner.read_name().as_str() {
                    "let" => open_lets += 1,
                    "in" if open_lets > 0 => open_lets -= 1,
                    _ => {}
                }
            }
            Some(_) => scanner.pos += 1,
        }
    }
}

/// The one assignment of `anix.<key>`, refusing layouts where writing it would
/// be wrong: set twice, or set as part of a group (`anix.gaming = { ... };`).
fn find_setting<'a>(all: &'a [Assignment], key: &str) -> Result<Option<&'a Assignment>, EditError> {
    let target = format!("anix.{key}");
    let mut matches = Vec::new();
    for assignment in all {
        let path = assignment.path.as_str();
        if path == target {
            matches.push(assignment);
        } else if target.starts_with(&format!("{path}.")) || path.starts_with(&format!("{target}."))
        {
            return Err(EditError::NotUnderstood(format!(
                "{target} can't be set on its own line because {path} is also set; edit it by hand"
            )));
        }
    }
    if matches.len() > 1 {
        return Err(EditError::NotUnderstood(format!(
            "{target} is set {} times; keep one and try again",
            matches.len()
        )));
    }
    Ok(matches.first().copied())
}

/// The Nix source of `anix.<key>`'s value, or None when it isn't set.
pub fn get(text: &str, key: &str) -> Result<Option<String>, EditError> {
    check_key(key)?;
    let all = assignments(text)?;
    Ok(find_setting(&all, key)?.map(|a| text[a.value_start..a.value_end].trim().to_string()))
}

/// Set `anix.<key>` to `value`, adding the line if it isn't there yet.
pub fn set(text: &str, key: &str, value: &Value) -> Result<Outcome, EditError> {
    check_key(key)?;
    let all = assignments(text)?;
    let literal = value.to_nix();
    match find_setting(&all, key)? {
        Some(found) => {
            if text[found.value_start..found.value_end].trim() == literal {
                return Ok(Outcome::AlreadyThere);
            }
            // Keep the spacing after "=" as it was (anix.x = "a" or anix.x="a").
            let old_value = &text[found.value_start..found.value_end];
            let spacing: String = old_value
                .chars()
                .take_while(|c| c.is_whitespace())
                .collect();
            let mut result = text.to_string();
            result.replace_range(
                found.value_start..found.value_end,
                &format!("{spacing}{literal}"),
            );
            Ok(Outcome::Changed(result))
        }
        None => insert_before_last_brace(text, &format!("  anix.{key} = {literal};\n")),
    }
}

/// Add a line just before the file's last line holding only `}`.
pub fn insert_before_last_brace(text: &str, line: &str) -> Result<Outcome, EditError> {
    let mut offset = 0;
    let mut last_brace_line = None;
    for each in text.split_inclusive('\n') {
        if each.trim() == "}" {
            last_brace_line = Some(offset);
        }
        offset += each.len();
    }
    let Some(at) = last_brace_line else {
        return Err(EditError::NotUnderstood(
            "can't find the closing } of the file to add the setting".into(),
        ));
    };
    let mut result = text.to_string();
    result.insert_str(at, line);
    Ok(Outcome::Changed(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_semicolon_is_refused_not_swallowed() {
        let text = "{\n  anix.hostname = \"box\"\n\n  anix.timezone = \"UTC\";\n}\n";
        let error = set(text, "hostname", &Value::Str("new".into())).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("before line 4 is missing its ';'"),
            "{error}"
        );
        assert!(set(text, "timezone", &Value::Str("Europe/Paris".into())).is_err());
        // Comparisons and `let` bindings inside a value are fine.
        let ok = "{\n  anix.a = x == y;\n  anix.b = x != y;\n  anix.c = let z = 1; in z;\n}\n";
        assert!(set(ok, "a", &Value::Bool(true)).is_ok());
        assert!(set(ok, "c", &Value::Int(2)).is_ok());
    }

    const FILE: &str = "{ pkgs, ... }:\n{\n  ## Your system name.\n  anix.hostname = \"abora\";\n  anix.gaming.enable = false; # off\n  anix.packages = with pkgs; [ git ];\n}\n";

    fn changed(outcome: Result<Outcome, EditError>) -> String {
        match outcome {
            Ok(Outcome::Changed(text)) => text,
            other => panic!("expected a change, got {other:?}"),
        }
    }

    #[test]
    fn strings_are_escaped_for_nix() {
        assert_eq!(nix_string("abora"), "\"abora\"");
        assert_eq!(nix_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(nix_string("x${y}"), "\"x\\${y}\"");
        assert_eq!(nix_string("$ alone"), "\"$ alone\"");
        assert_eq!(nix_string("line\ne touch /x #"), "\"line\\ne touch /x #\"");
        assert_eq!(nix_string("us&de@x|é"), "\"us&de@x|é\"");
        for text in [
            "",
            "a\"b",
            "x${y}",
            "tab\there",
            "back\\slash",
            "a\nb",
            "$${",
            "é ü",
        ] {
            assert_eq!(
                decode(&nix_string(text)),
                Some(Value::Str(text.to_string())),
                "{text:?}"
            );
        }
    }

    #[test]
    fn decode_plain_values_only() {
        assert_eq!(decode(" true "), Some(Value::Bool(true)));
        assert_eq!(decode("42"), Some(Value::Int(42)));
        assert_eq!(decode("lib.mkDefault \"UTC\""), None);
        assert_eq!(decode("\"a${b}\""), None);
        assert_eq!(decode("\"a\" + \"b\""), None);
    }

    #[test]
    fn keys() {
        for good in [
            "hostname",
            "gaming.steam",
            "services.openssh",
            "keyboard.xkb",
        ] {
            assert!(check_key(good).is_ok(), "{good}");
        }
        for bad in ["", "a..b", ".a", "3d", "a b", "a;b", "in", "x\"y"] {
            assert!(check_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_settings_in_the_body_only() {
        let text = "{ pkgs, ... }:\n{\n  # anix.hostname = \"old\";\n  x = \"anix.hostname = y;\";\n  services.foo = { anix.hostname = \"inner\"; };\n  anix.hostname = \"abora\";\n}\n";
        let paths: Vec<String> = assignments(text)
            .unwrap()
            .into_iter()
            .map(|a| a.path)
            .collect();
        assert_eq!(paths, ["x", "services.foo", "anix.hostname"]);
        assert_eq!(get(text, "hostname").unwrap().as_deref(), Some("\"abora\""));
    }

    #[test]
    fn set_replaces_only_the_value() {
        let text = changed(set(FILE, "hostname", &Value::Str("box".into())));
        assert_eq!(text, FILE.replace("\"abora\"", "\"box\""));
        let text = changed(set(FILE, "gaming.enable", &Value::Bool(true)));
        assert_eq!(
            text,
            FILE.replace("enable = false; # off", "enable = true; # off")
        );
        assert_eq!(
            set(FILE, "hostname", &Value::Str("abora".into())),
            Ok(Outcome::AlreadyThere)
        );
    }

    #[test]
    fn set_writes_any_text_safely() {
        let hostile = "x\ne touch /tmp/PWNED #\"; services.openssh.enable = true; anix.y = \"${builtins.abort}&@";
        let text = changed(set(FILE, "hostname", &Value::Str(hostile.into())));
        let raw = get(&text, "hostname").unwrap().unwrap();
        assert_eq!(decode(&raw), Some(Value::Str(hostile.into())));
        // Still exactly the same settings, one line each.
        let paths: Vec<String> = assignments(&text)
            .unwrap()
            .into_iter()
            .map(|a| a.path)
            .collect();
        assert_eq!(
            paths,
            ["anix.hostname", "anix.gaming.enable", "anix.packages"]
        );
    }

    #[test]
    fn set_adds_a_missing_setting() {
        let text = changed(set(FILE, "timezone", &Value::Str("Europe/Paris".into())));
        assert_eq!(
            text,
            FILE.replace(
                "[ git ];\n}",
                "[ git ];\n  anix.timezone = \"Europe/Paris\";\n}"
            )
        );
    }

    #[test]
    fn let_values_are_read_whole() {
        let text = "{\n  anix.hostname = let x = \"a\"; y = 1; in x; # c\n  anix.timezone = \"UTC\";\n  anix.outlet = 1;\n}\n";
        let paths: Vec<String> = assignments(text)
            .unwrap()
            .into_iter()
            .map(|a| a.path)
            .collect();
        assert_eq!(paths, ["anix.hostname", "anix.timezone", "anix.outlet"]);
        assert_eq!(
            changed(set(text, "hostname", &Value::Str("b".into()))),
            text.replace("let x = \"a\"; y = 1; in x;", "\"b\";")
        );
        assert_eq!(
            changed(set(text, "timezone", &Value::Str("Europe/Paris".into()))),
            text.replace("\"UTC\"", "\"Europe/Paris\"")
        );
    }

    // Old bug: a value written another way was left alone while anix said "set to".
    #[test]
    fn set_replaces_a_computed_value() {
        let text = "{\n  anix.timezone = lib.mkDefault \"UTC\";\n}\n";
        assert_eq!(
            changed(set(text, "timezone", &Value::Str("Europe/Paris".into()))),
            "{\n  anix.timezone = \"Europe/Paris\";\n}\n"
        );
    }

    #[test]
    fn refuses_layouts_it_would_break() {
        let group = "{\n  anix.gaming = { enable = true; };\n}\n";
        assert!(matches!(
            set(group, "gaming.steam", &Value::Bool(true)),
            Err(EditError::NotUnderstood(_))
        ));
        let parts = "{\n  anix.gaming.steam = true;\n}\n";
        assert!(matches!(
            set(parts, "gaming", &Value::Bool(true)),
            Err(EditError::NotUnderstood(_))
        ));
        let twice = "{\n  anix.hostname = \"a\";\n  anix.hostname = \"b\";\n}\n";
        assert!(matches!(
            get(twice, "hostname"),
            Err(EditError::NotUnderstood(_))
        ));
        assert!(matches!(
            set(FILE, "a;b", &Value::Bool(true)),
            Err(EditError::BadName(_))
        ));
    }
}
