//! Finding and editing `anix.packages = with pkgs; [ ... ];` in anix.nix.
//!
//! The old Shell code edited this line with sed patterns, which went wrong in
//! several ways: a "." in a name matched any character, a list split over
//! several lines was silently left alone, and a removal also changed comments
//! and other lists. This reads the file the way Nix does (comments, strings and
//! nested brackets are understood) and changes only the list itself. When the
//! file is shaped in a way it doesn't understand, it refuses with a clear error
//! instead of guessing.

use std::fmt;

#[derive(Debug, PartialEq)]
pub enum EditError {
    BadName(String),
    NotUnderstood(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            EditError::BadName(message) => write!(f, "{message}"),
            EditError::NotUnderstood(message) => write!(f, "anix.nix: {message}"),
        }
    }
}

/// One element of the list, with its byte position in the file.
#[derive(Debug, Clone)]
pub struct Item {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// The `[ ... ]` of anix.packages: where its brackets are, and what's inside.
#[derive(Debug)]
pub struct PackageList {
    pub open: usize,
    pub close: usize,
    pub items: Vec<Item>,
}

const KEYWORDS: [&str; 10] = [
    "assert", "else", "if", "in", "inherit", "let", "or", "rec", "then", "with",
];

/// A package name anix can write into the list: a Nix attribute path such as
/// `firefox`, `python3` or `kdePackages.kate`.
pub fn check_name(name: &str) -> Result<(), EditError> {
    let bad = || EditError::BadName(format!("Invalid package name: {name}"));
    if name.is_empty() {
        return Err(bad());
    }
    for part in name.split('.') {
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            return Err(bad());
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err(bad());
        }
        for c in chars {
            if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '\'') {
                return Err(bad());
            }
        }
        if KEYWORDS.contains(&part) {
            return Err(bad());
        }
    }
    Ok(())
}

pub(crate) fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-' || byte == b'\'' || byte == b'.'
}

/// Reads through a file, skipping comments and strings the way Nix does.
pub(crate) struct Scanner<'a> {
    pub(crate) text: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Scanner<'a> {
    pub(crate) fn new(text: &'a str) -> Scanner<'a> {
        Scanner {
            text: text.as_bytes(),
            pos: 0,
        }
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.text.get(self.pos).copied()
    }

    pub(crate) fn starts_with(&self, s: &str) -> bool {
        self.text[self.pos..].starts_with(s.as_bytes())
    }

    pub(crate) fn unclosed(what: &str) -> EditError {
        EditError::NotUnderstood(format!("unclosed {what}"))
    }

    /// Skip a comment or string starting here, if there is one. Returns whether
    /// anything was skipped.
    pub(crate) fn skip_comment_or_string(&mut self) -> Result<bool, EditError> {
        if self.peek() == Some(b'#') {
            while let Some(byte) = self.peek() {
                if byte == b'\n' {
                    break;
                }
                self.pos += 1;
            }
            return Ok(true);
        }
        if self.starts_with("/*") {
            self.pos += 2;
            while !self.starts_with("*/") {
                if self.peek().is_none() {
                    return Err(Self::unclosed("/* comment"));
                }
                self.pos += 1;
            }
            self.pos += 2;
            return Ok(true);
        }
        if self.peek() == Some(b'"') {
            self.pos += 1;
            loop {
                match self.peek() {
                    None => return Err(Self::unclosed("string")),
                    Some(b'\\') => self.pos += 2,
                    Some(b'"') => {
                        self.pos += 1;
                        return Ok(true);
                    }
                    Some(_) => self.pos += 1,
                }
            }
        }
        if self.starts_with("''") {
            self.pos += 2;
            loop {
                if self.peek().is_none() {
                    return Err(Self::unclosed("'' string"));
                }
                // ''' ''$ and ''\ are escapes inside an indented string.
                if self.starts_with("'''") || self.starts_with("''$") || self.starts_with("''\\") {
                    self.pos += 3;
                    continue;
                }
                if self.starts_with("''") {
                    self.pos += 2;
                    return Ok(true);
                }
                self.pos += 1;
            }
        }
        Ok(false)
    }

    /// Skip whitespace and comments.
    pub(crate) fn skip_trivia(&mut self) -> Result<(), EditError> {
        loop {
            match self.peek() {
                Some(byte) if byte.is_ascii_whitespace() => self.pos += 1,
                Some(b'#') | Some(b'/') if self.starts_with("#") || self.starts_with("/*") => {
                    self.skip_comment_or_string()?;
                }
                _ => return Ok(()),
            }
        }
    }

    /// Read a name like `anix.packages` or `firefox` starting here.
    pub(crate) fn read_name(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(is_name_char) {
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.text[start..self.pos]).into_owned()
    }

    /// Skip one balanced ( ), [ ] or { } group starting here.
    pub(crate) fn skip_group(&mut self) -> Result<(), EditError> {
        let mut depth = 0;
        loop {
            if self.skip_comment_or_string()? {
                continue;
            }
            match self.peek() {
                None => return Err(Self::unclosed("bracket")),
                Some(b'(') | Some(b'[') | Some(b'{') => depth += 1,
                Some(b')') | Some(b']') | Some(b'}') => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos += 1;
                        return Ok(());
                    }
                }
                Some(_) => {}
            }
            self.pos += 1;
        }
    }
}

/// Where each `anix.packages =` in the file ends (just after the `=`).
fn find_assignments(text: &str) -> Result<Vec<usize>, EditError> {
    let mut scanner = Scanner::new(text);
    let mut found = Vec::new();
    while let Some(byte) = scanner.peek() {
        if scanner.skip_comment_or_string()? {
            continue;
        }
        let starts_word = scanner.pos == 0 || !is_name_char(scanner.text[scanner.pos - 1]);
        if starts_word && (byte.is_ascii_alphabetic() || byte == b'_') {
            let name = scanner.read_name();
            if name == "anix.packages" {
                scanner.skip_trivia()?;
                if scanner.peek() == Some(b'=') && !scanner.starts_with("==") {
                    found.push(scanner.pos + 1);
                }
            }
            continue;
        }
        scanner.pos += 1;
    }
    Ok(found)
}

/// Find the package list. None when anix.nix has no `anix.packages` yet.
pub fn find_list(text: &str) -> Result<Option<PackageList>, EditError> {
    let assignments = find_assignments(text)?;
    if assignments.is_empty() {
        return Ok(None);
    }
    if assignments.len() > 1 {
        return Err(EditError::NotUnderstood(format!(
            "anix.packages is set {} times; keep one and try again",
            assignments.len()
        )));
    }
    let not_simple = || {
        EditError::NotUnderstood(
            "anix.packages isn't a plain list (expected: anix.packages = with pkgs; [ ... ];)"
                .into(),
        )
    };

    let mut scanner = Scanner::new(text);
    scanner.pos = assignments[0];
    scanner.skip_trivia()?;
    // Optional `with pkgs;`
    if scanner.starts_with("with")
        && !scanner
            .text
            .get(scanner.pos + 4)
            .copied()
            .is_some_and(is_name_char)
    {
        scanner.pos += 4;
        scanner.skip_trivia()?;
        let scope = scanner.read_name();
        if scope.is_empty() {
            return Err(not_simple());
        }
        scanner.skip_trivia()?;
        if scanner.peek() != Some(b';') {
            return Err(not_simple());
        }
        scanner.pos += 1;
        scanner.skip_trivia()?;
    }
    if scanner.peek() != Some(b'[') {
        return Err(not_simple());
    }
    let open = scanner.pos;
    scanner.pos += 1;

    let mut items = Vec::new();
    loop {
        scanner.skip_trivia()?;
        let start = scanner.pos;
        match scanner.peek() {
            None => return Err(Scanner::unclosed("anix.packages list")),
            Some(b']') => break,
            Some(b'(') | Some(b'[') | Some(b'{') => scanner.skip_group()?,
            Some(b'"') => {
                scanner.skip_comment_or_string()?;
            }
            Some(b'\'') if scanner.starts_with("''") => {
                scanner.skip_comment_or_string()?;
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                scanner.read_name();
            }
            Some(_) => return Err(not_simple()),
        }
        items.push(Item {
            text: text[start..scanner.pos].to_string(),
            start,
            end: scanner.pos,
        });
    }
    Ok(Some(PackageList {
        open,
        close: scanner.pos,
        items,
    }))
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, pos: usize) -> usize {
    text[pos..]
        .find('\n')
        .map(|i| pos + i)
        .unwrap_or(text.len())
}

fn only_whitespace(text: &str) -> bool {
    text.chars().all(|c| c == ' ' || c == '\t')
}

fn indentation(text: &str, pos: usize) -> String {
    let start = line_start(text, pos);
    text[start..]
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .collect()
}

/// The result of an edit: the new file text, or why nothing changed.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Changed(String),
    AlreadyThere,
    NotThere,
}

/// Add `name` to anix.packages, creating the list if there isn't one.
pub fn add(text: &str, name: &str) -> Result<Outcome, EditError> {
    check_name(name)?;
    let Some(list) = find_list(text)? else {
        return add_new_list(text, name);
    };
    if list.items.iter().any(|item| item.text == name) {
        return Ok(Outcome::AlreadyThere);
    }

    let mut result = text.to_string();
    let same_line = !text[list.open..list.close].contains('\n');
    let last = list.items.last();
    let last_on_close_line = last.is_some_and(|item| !text[item.end..list.close].contains('\n'));

    if same_line || last_on_close_line {
        // [ a b ]  ->  [ a b name ]      [a]  ->  [a name]
        match last {
            Some(item) => result.insert_str(item.end, &format!(" {name}")),
            None => {
                let before_close = text[..list.close].ends_with([' ', '\t']);
                let insert = if before_close {
                    format!("{name} ")
                } else {
                    format!(" {name} ")
                };
                result.insert_str(list.close, &insert);
            }
        }
    } else {
        // The ] has its own line: add a line above it, indented like the others.
        let indent = match last {
            Some(item) => indentation(text, item.start),
            None => format!("{}  ", indentation(text, list.close)),
        };
        let close_line = line_start(text, list.close);
        if only_whitespace(&text[close_line..list.close]) {
            result.insert_str(close_line, &format!("{indent}{name}\n"));
        } else {
            // Something else sits before ] on its line (a comment ending a group): put it after the last item.
            let at = last.map(|item| item.end).unwrap_or(list.open + 1);
            result.insert_str(at, &format!("\n{indent}{name}"));
        }
    }
    Ok(Outcome::Changed(result))
}

/// anix.nix has no anix.packages yet: add the line just before the file's last `}`.
fn add_new_list(text: &str, name: &str) -> Result<Outcome, EditError> {
    let mut offset = 0;
    let mut last_brace_line = None;
    for line in text.split_inclusive('\n') {
        if line.trim() == "}" {
            last_brace_line = Some(offset);
        }
        offset += line.len();
    }
    let Some(at) = last_brace_line else {
        return Err(EditError::NotUnderstood(
            "can't find the closing } of the file to add anix.packages".into(),
        ));
    };
    let mut result = text.to_string();
    result.insert_str(at, &format!("  anix.packages = with pkgs; [ {name} ];\n"));
    Ok(Outcome::Changed(result))
}

/// Remove every `name` from anix.packages. Nothing else in the file changes.
pub fn remove(text: &str, name: &str) -> Result<Outcome, EditError> {
    check_name(name)?;
    let Some(list) = find_list(text)? else {
        return Ok(Outcome::NotThere);
    };
    let matches: Vec<&Item> = list.items.iter().filter(|item| item.text == name).collect();
    if matches.is_empty() {
        return Ok(Outcome::NotThere);
    }

    let mut result = text.to_string();
    // Back to front, so earlier positions stay valid.
    for item in matches.iter().rev() {
        let (from, to) = removal_span(text, item);
        result.replace_range(from..to, "");
    }
    Ok(Outcome::Changed(result))
}

/// What to cut to remove one item: its own line if it's alone there, else the
/// item and the spaces on one side of it.
fn removal_span(text: &str, item: &Item) -> (usize, usize) {
    let start_of_line = line_start(text, item.start);
    let end_of_line = line_end(text, item.end);
    if only_whitespace(&text[start_of_line..item.start])
        && only_whitespace(&text[item.end..end_of_line])
    {
        let to = if end_of_line < text.len() {
            end_of_line + 1
        } else {
            end_of_line
        };
        return (start_of_line, to);
    }
    let bytes = text.as_bytes();
    let mut to = item.end;
    while to < bytes.len() && (bytes[to] == b' ' || bytes[to] == b'\t') {
        to += 1;
    }
    let next = bytes.get(to).copied();
    if to > item.end && next != Some(b']') && next != Some(b'\n') {
        // `a name b` -> `a b`
        return (item.start, to);
    }
    // `a name ]` or `a name` at the end of a line: take the spaces before it.
    let mut from = item.start;
    while from > 0 && (bytes[from - 1] == b' ' || bytes[from - 1] == b'\t') {
        from -= 1;
    }
    if bytes.get(from.wrapping_sub(1)) == Some(&b'[') {
        // `[ name ]` -> `[ ]`: keep one space inside the brackets.
        return (item.start, to);
    }
    (from, item.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(outcome: Result<Outcome, EditError>) -> String {
        match outcome {
            Ok(Outcome::Changed(text)) => text,
            other => panic!("expected a change, got {other:?}"),
        }
    }

    const ONE_LINE: &str =
        "{ pkgs, ... }:\n{\n  anix.enable = true;\n  anix.packages = with pkgs; [ gcc vim ];\n}\n";

    #[test]
    fn names() {
        for good in [
            "firefox",
            "python3",
            "kdePackages.kate",
            "nerd-fonts.fira-code",
            "_7zz",
            "foo'",
        ] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in [
            "", "c++", "g c", "a..b", ".a", "a.", "3d", "in", "with", "x;rm", "\"x\"", "a/b", "é",
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn add_to_one_line_list() {
        assert_eq!(
            changed(add(ONE_LINE, "git")),
            ONE_LINE.replace("[ gcc vim ]", "[ gcc vim git ]")
        );
        assert_eq!(add(ONE_LINE, "vim"), Ok(Outcome::AlreadyThere));
        let empty = ONE_LINE.replace("[ gcc vim ]", "[ ]");
        assert_eq!(
            changed(add(&empty, "git")),
            ONE_LINE.replace("[ gcc vim ]", "[ git ]")
        );
        let tight = ONE_LINE.replace("[ gcc vim ]", "[]");
        assert_eq!(
            changed(add(&tight, "git")),
            ONE_LINE.replace("[ gcc vim ]", "[ git ]")
        );
    }

    // Old bug: "." matched any character, so g.c counted as already there.
    #[test]
    fn dots_are_not_wildcards() {
        assert_eq!(
            changed(add(ONE_LINE, "g.c")),
            ONE_LINE.replace("vim ]", "vim g.c ]")
        );
        assert_eq!(remove(ONE_LINE, "g.c"), Ok(Outcome::NotThere));
    }

    // Old bug: a list split over lines was silently left alone.
    #[test]
    fn add_to_multi_line_list() {
        let text = "{\n  anix.packages = with pkgs; [\n    firefox\n    vim\n  ];\n}\n";
        assert_eq!(
            changed(add(text, "git")),
            "{\n  anix.packages = with pkgs; [\n    firefox\n    vim\n    git\n  ];\n}\n"
        );
        let empty = "{\n  anix.packages = with pkgs; [\n  ];\n}\n";
        assert_eq!(
            changed(add(empty, "git")),
            "{\n  anix.packages = with pkgs; [\n    git\n  ];\n}\n"
        );
        let trailing = "{\n  anix.packages = with pkgs; [\n    firefox ];\n}\n";
        assert_eq!(
            changed(add(trailing, "git")),
            "{\n  anix.packages = with pkgs; [\n    firefox git ];\n}\n"
        );
    }

    #[test]
    fn add_creates_the_list() {
        let text = "{ pkgs, ... }:\n{\n  anix.enable = true;\n  services.x = {\n  };\n}\n";
        assert_eq!(
            changed(add(text, "git")),
            "{ pkgs, ... }:\n{\n  anix.enable = true;\n  services.x = {\n  };\n  anix.packages = with pkgs; [ git ];\n}\n"
        );
    }

    #[test]
    fn remove_from_one_line_list() {
        assert_eq!(
            changed(remove(ONE_LINE, "gcc")),
            ONE_LINE.replace("[ gcc vim ]", "[ vim ]")
        );
        assert_eq!(
            changed(remove(ONE_LINE, "vim")),
            ONE_LINE.replace("[ gcc vim ]", "[ gcc ]")
        );
        let single = ONE_LINE.replace("[ gcc vim ]", "[ vim ]");
        assert_eq!(
            changed(remove(&single, "vim")),
            ONE_LINE.replace("[ gcc vim ]", "[ ]")
        );
        let tight = ONE_LINE.replace("[ gcc vim ]", "[gcc vim]");
        assert_eq!(
            changed(remove(&tight, "vim")),
            ONE_LINE.replace("[ gcc vim ]", "[gcc]")
        );
        assert_eq!(
            changed(remove(&tight, "gcc")),
            ONE_LINE.replace("[ gcc vim ]", "[vim]")
        );
        let twice = ONE_LINE.replace("[ gcc vim ]", "[ vim gcc vim ]");
        assert_eq!(
            changed(remove(&twice, "vim")),
            ONE_LINE.replace("[ gcc vim ]", "[ gcc ]")
        );
        assert_eq!(remove(ONE_LINE, "git"), Ok(Outcome::NotThere));
    }

    // Old bug: remove also edited comments, other lists and spacing elsewhere.
    #[test]
    fn remove_touches_only_the_list() {
        let text = "{\n  ## put git here\n  anix.packages = with pkgs; [ git ];\n  environment.systemPackages = with pkgs; [ git curl ];\n  anix.fonts = with pkgs; [ noto   ];\n}\n";
        assert_eq!(
            changed(remove(text, "git")),
            text.replace("[ git ];", "[ ];")
        );
    }

    #[test]
    fn remove_from_multi_line_list() {
        let text =
            "{\n  anix.packages = with pkgs; [\n    firefox\n    vim # editor\n    git\n  ];\n}\n";
        assert_eq!(
            changed(remove(text, "git")),
            "{\n  anix.packages = with pkgs; [\n    firefox\n    vim # editor\n  ];\n}\n"
        );
        // A trailing comment stays with its line.
        assert_eq!(
            changed(remove(text, "vim")),
            "{\n  anix.packages = with pkgs; [\n    firefox\n    # editor\n    git\n  ];\n}\n"
        );
    }

    #[test]
    fn comments_strings_and_groups_are_understood() {
        let text = "{\n  # anix.packages = with pkgs; [ old ];\n  /* anix.packages = [ x ]; */\n  x = \"anix.packages = [ y ];\";\n  anix.packages = with pkgs; [ (python3.withPackages (ps: [ ps.vim ])) /* vim */ git ];\n}\n";
        let list = find_list(text).unwrap().unwrap();
        let names: Vec<&str> = list.items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(names, ["(python3.withPackages (ps: [ ps.vim ]))", "git"]);
        assert_eq!(remove(text, "vim"), Ok(Outcome::NotThere));
        assert_eq!(changed(remove(text, "git")), text.replace(" git ];", " ];"));
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        let twice = "{\n  anix.packages = [ a ];\n  anix.packages = [ b ];\n}\n";
        assert!(matches!(
            add(twice, "git"),
            Err(EditError::NotUnderstood(_))
        ));
        let computed = "{\n  anix.packages = lib.optionals x [ a ];\n}\n";
        assert!(matches!(
            remove(computed, "a"),
            Err(EditError::NotUnderstood(_))
        ));
        let unclosed = "{\n  anix.packages = with pkgs; [ a \n}\n";
        assert!(matches!(
            add(unclosed, "git"),
            Err(EditError::NotUnderstood(_))
        ));
        assert!(matches!(
            add("no braces", "git"),
            Err(EditError::NotUnderstood(_))
        ));
        assert!(matches!(add(ONE_LINE, "c++"), Err(EditError::BadName(_))));
    }

    #[test]
    fn plain_list_without_with() {
        let text = "{\n  anix.packages = [ pkgs.git ];\n}\n";
        assert_eq!(
            changed(add(text, "pkgs.vim")),
            "{\n  anix.packages = [ pkgs.git pkgs.vim ];\n}\n"
        );
    }
}
