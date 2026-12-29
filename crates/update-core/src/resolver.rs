//! The channel decision behind `abora update` (Update/Resolver.vanta).
//!
//! All I/O (git ls-remote for tags and branches) stays with the caller: this only
//! makes the decision.

use crate::version;

/// A resolved update: the git ref to install, and why it was picked.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub reference: String,
    pub reason: &'static str,
}

fn found(reference: &str, reason: &'static str) -> Option<Found> {
    Some(Found {
        reference: reference.to_string(),
        reason,
    })
}

/// `^v?` + current version as a line match, where "." in the version matches any
/// character: exactly how the original awk filter (and its C# port) treated it.
fn matches_version_line(tag: &str, current_version: &str) -> bool {
    let tag: Vec<char> = tag.chars().collect();
    let pattern: Vec<char> = current_version.chars().collect();
    matches_at(&tag, &pattern, 0) || (tag.first() == Some(&'v') && matches_at(&tag, &pattern, 1))
}

fn matches_at(tag: &[char], pattern: &[char], offset: usize) -> bool {
    if offset + pattern.len() > tag.len() {
        return false;
    }
    pattern
        .iter()
        .enumerate()
        .all(|(index, &expected)| expected == '.' || expected == tag[offset + index])
}

/// True when `version` can be used as a version-line pattern: letters, digits,
/// ".", "_" and "-". Anything else would have been a regex operator originally.
pub fn valid_version_pattern(version: &str) -> bool {
    version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

fn matching_version_line<'a>(tags: &[&'a str], current_version: &str) -> Vec<&'a str> {
    tags.iter()
        .copied()
        .filter(|tag| !tag.is_empty() && matches_version_line(tag, current_version))
        .collect()
}

fn demo_tags<'a>(tags: &[&'a str]) -> Vec<&'a str> {
    tags.iter()
        .copied()
        .filter(|tag| version::is_demo_release_tag(tag))
        .collect()
}

fn demo_channel(tags: &[&str], current_version: &str) -> Option<Found> {
    let demo = demo_tags(tags);
    let mut tag = version::latest_tag(matching_version_line(&demo, current_version));
    if tag.is_empty() {
        tag = version::latest_tag(demo.iter().copied());
    }
    if tag.is_empty() {
        return None;
    }
    found(&tag, "demo channel selected latest demo/dev tag")
}

fn stable_channel(tags: &[&str], current_version: &str, edge_exists: bool) -> Option<Found> {
    if tags.is_empty() && edge_exists {
        return found(
            "edge",
            "stable channel could not read release tags; using edge",
        );
    }

    let mut final_tags = Vec::new();
    let mut not_older = Vec::new();
    for &tag in tags {
        if version::is_final_release_tag(tag) {
            final_tags.push(tag);
            if !version::version_less_than(&version::tag_base_version(tag), current_version) {
                not_older.push(tag);
            }
        }
    }

    let final_tag = version::latest_tag(not_older);
    if !final_tag.is_empty() {
        return found(
            &final_tag,
            "stable channel selected latest final tag not older than installed version",
        );
    }

    let demo_tag = version::latest_tag(matching_version_line(&demo_tags(tags), current_version));
    if !demo_tag.is_empty() {
        return found(
            &demo_tag,
            "stable channel found no final tag for this release line; using matching demo/dev tag",
        );
    }

    if !final_tags.is_empty() {
        return found(
            "edge",
            "stable channel has no final tag newer than installed version; using edge",
        );
    }
    None
}

/// The ref to update to, or None when no ref can be resolved.
pub fn resolve(
    channel: &str,
    current_version: &str,
    tags: &[&str],
    edge_exists: bool,
    fallback_mode: bool,
    fallback_ref: &str,
    pre_alpha_ref: &str,
) -> Option<Found> {
    if fallback_mode {
        return found(fallback_ref, "explicit fallback requested");
    }
    match channel {
        "pre-alpha" | "prealpha" => found(pre_alpha_ref, "pre-alpha build requested explicitly"),
        "edge" | "unstable" => found("edge", "edge channel tracks nightly builds"),
        "demo" | "dev" => demo_channel(tags, current_version),
        "stable" | "" => stable_channel(tags, current_version, edge_exists),
        // The caller prints the "Unknown channel" warning: that's UI, not a decision.
        _ => found("edge", "unknown channel fallback to edge"),
    }
}

/// Whether updating from `current_version` to `selected_ref` may proceed
/// (Update/Guard.vanta).
pub fn guard_allows(current_version: &str, selected_ref: &str, allow_downgrade: bool) -> bool {
    if selected_ref == "edge" || allow_downgrade {
        return true;
    }
    !version::version_less_than(&version::tag_base_version(selected_ref), current_version)
}
