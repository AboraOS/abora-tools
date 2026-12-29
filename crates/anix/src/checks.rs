//! The rules each `anix set` value must follow, and the feature names
//! `anix enable`/`disable` know. Ported one for one from anix.sh (do_set,
//! valid_timezone, validate_desktop, validate_wallpaper, feature_to_anix_key).

use std::env;
use std::fs;
use std::path::Path;

pub const DESKTOPS: [&str; 25] = [
    "none",
    "gnome",
    "plasma",
    "hyprland",
    "sway",
    "xfce",
    "cinnamon",
    "mate",
    "budgie",
    "lxqt",
    "pantheon",
    "i3",
    "awesome",
    "openbox",
    "niri",
    "river",
    "qtile",
    "bspwm",
    "fluxbox",
    "icewm",
    "herbstluftwm",
    "cosmic",
    "mangowm",
    "lumina",
    "calide",
];

const DEFAULT_WALLPAPERS: [&str; 4] = [
    "alpine-glacier.jpg",
    "tannheimer-mountains.jpg",
    "titlis-alps.jpg",
    "aurora-lofoten.jpg",
];

pub const KNOWN_FEATURES: &str = "allowUnfree experimentalNix bluetooth printing flatpak audio openssh thermald tlp gaming gaming.steam gaming.big-picture gaming.autostart gaming.gamescope gaming.controllers gaming.mangohud gaming.gamemode gaming.vulkan gaming.launchers gaming.kernel garbageCollect";

/// `anix enable <name>` → the anix.<key> it switches.
pub fn feature_key(name: &str) -> Option<&'static str> {
    let key = match name {
        "allowUnfree" | "unfree" => "allowUnfree",
        "experimentalNix" | "flakes" => "experimentalNix",
        "bluetooth" => "services.bluetooth",
        "printing" | "printers" => "services.printing",
        "flatpak" => "services.flatpak",
        "audio" | "sound" => "services.audio",
        "openssh" | "ssh" => "services.openssh",
        "thermald" => "power.thermald",
        "tlp" => "power.tlp",
        "gaming" => "gaming.enable",
        "gaming.steam" | "steam" => "gaming.steam",
        "gaming.big-picture" | "gaming.bigPictureShortcut" | "bigPicture" | "big-picture" => {
            "gaming.bigPictureShortcut"
        }
        "gaming.autostart" | "gaming.bigPictureAutostart" => "gaming.bigPictureAutostart",
        "gaming.gamescope" | "gaming.gamescopeSession" | "gamescope" => "gaming.gamescopeSession",
        "gaming.controllers"
        | "gaming.controller"
        | "gaming.controllerSupport"
        | "controllers"
        | "controller" => "gaming.controllerSupport",
        "gaming.mangohud" | "mangohud" => "gaming.mangohud",
        "gaming.gamemode" | "gamemode" => "gaming.gamemode",
        "gaming.vulkan" | "gaming.vulkanTools" | "vulkan" | "vulkanTools" => "gaming.vulkanTools",
        "gaming.launchers" | "launchers" => "gaming.launchers",
        "gaming.kernel" | "kernel" => "gaming.kernel",
        "garbageCollect" | "gc" => "garbageCollect.enable",
        _ => return None,
    };
    Some(key)
}

/// What else switching a gaming feature on or off also switches, in order
/// (anix.sh's write_anix_gaming_dependencies). Turning Steam off turns off
/// the things that only work with Steam.
pub fn gaming_dependencies(wanted: bool, key: &str) -> Vec<(&'static str, bool)> {
    if wanted {
        match key {
            "gaming.steam" => vec![("gaming.enable", true), ("gaming.controllerSupport", true)],
            "gaming.bigPictureShortcut" | "gaming.gamescopeSession" => {
                vec![("gaming.enable", true), ("gaming.steam", true)]
            }
            "gaming.bigPictureAutostart" => vec![
                ("gaming.enable", true),
                ("gaming.steam", true),
                ("gaming.bigPictureShortcut", true),
            ],
            "gaming.controllerSupport"
            | "gaming.mangohud"
            | "gaming.gamemode"
            | "gaming.vulkanTools"
            | "gaming.launchers" => vec![("gaming.enable", true)],
            _ => Vec::new(),
        }
    } else if key == "gaming.steam" {
        vec![
            ("gaming.bigPictureShortcut", false),
            ("gaming.bigPictureAutostart", false),
            ("gaming.gamescopeSession", false),
            ("gaming.controllerSupport", false),
        ]
    } else {
        Vec::new()
    }
}

fn all_chars(text: &str, allowed: impl Fn(char) -> bool) -> bool {
    text.chars().all(allowed)
}

/// `^[a-zA-Z0-9]([a-zA-Z0-9-]*[a-zA-Z0-9])?$`
pub fn valid_hostname(value: &str) -> bool {
    !value.is_empty()
        && all_chars(value, |c| c.is_ascii_alphanumeric() || c == '-')
        && !value.starts_with('-')
        && !value.ends_with('-')
}

/// `^[A-Za-z0-9][A-Za-z0-9_.-]*$`: us, de-latin1, br-abnt2.
pub fn valid_console_keymap(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && all_chars(value, |c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')
        })
}

/// `^[a-z][a-z0-9_]*(,[a-z][a-z0-9_]*)*$`: us, us,de.
pub fn valid_xkb_layouts(value: &str) -> bool {
    value.split(',').all(|layout| {
        layout.starts_with(|c: char| c.is_ascii_lowercase())
            && all_chars(layout, |c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
            })
    })
}

/// `^[0-9]+d$`: 14d.
pub fn valid_gc_days(value: &str) -> bool {
    match value.strip_suffix('d') {
        Some(number) => !number.is_empty() && all_chars(number, |c| c.is_ascii_digit()),
        None => false,
    }
}

/// `^[A-Za-z0-9 *:,./~-]+$`: a systemd calendar time like weekly or Sun 03:00.
pub fn valid_gc_dates(value: &str) -> bool {
    !value.is_empty()
        && all_chars(value, |c| {
            c.is_ascii_alphanumeric() || matches!(c, ' ' | '*' | ':' | ',' | '.' | '/' | '~' | '-')
        })
}

/// UTC, or Region/City checked against the zoneinfo database when there is
/// one (otherwise only its shape: `^[A-Za-z_]+(/[A-Za-z0-9_+-]+)+$`).
pub fn valid_timezone(zone: &str) -> bool {
    if zone == "UTC" {
        return true;
    }
    let mut parts = zone.split('/');
    let region = parts.next().unwrap_or("");
    let region_ok =
        !region.is_empty() && all_chars(region, |c| c.is_ascii_alphabetic() || c == '_');
    let rest: Vec<&str> = parts.collect();
    let rest_ok = !rest.is_empty()
        && rest.iter().all(|part| {
            !part.is_empty()
                && all_chars(part, |c| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')
                })
        });
    if !region_ok || !rest_ok {
        return false;
    }
    let tzdir = env::var("TZDIR").unwrap_or_default();
    for dir in [tzdir.as_str(), "/etc/zoneinfo", "/usr/share/zoneinfo"] {
        if dir.is_empty() || !Path::new(dir).is_dir() {
            continue;
        }
        return Path::new(dir).join(zone).is_file();
    }
    true
}

/// The wallpapers a user can pick: the regular files in the wallpaper folder
/// (sorted), or the four defaults when there is no folder.
pub fn wallpaper_candidates(dir: &Path) -> Vec<String> {
    if !dir.is_dir() {
        return DEFAULT_WALLPAPERS
            .iter()
            .map(|name| name.to_string())
            .collect();
    }
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            // Like `find -type f`: a symlink doesn't count.
            let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
            if is_file {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostnames() {
        for good in ["abora", "a", "my-box-2", "A1"] {
            assert!(valid_hostname(good), "{good}");
        }
        for bad in ["", "-a", "a-", "a.b", "a b", "ä"] {
            assert!(!valid_hostname(bad), "{bad}");
        }
    }

    #[test]
    fn keyboards_and_cleanup() {
        assert!(valid_console_keymap("de-latin1"));
        assert!(!valid_console_keymap(".us"));
        assert!(valid_xkb_layouts("us,de"));
        assert!(!valid_xkb_layouts("us,"));
        assert!(!valid_xkb_layouts("US"));
        assert!(valid_gc_days("14d"));
        assert!(!valid_gc_days("d"));
        assert!(!valid_gc_days("14"));
        assert!(valid_gc_dates("Mon *-*-* 03:00:00"));
        assert!(!valid_gc_dates("weekly;"));
    }

    #[test]
    fn timezone_shapes() {
        assert!(valid_timezone("UTC"));
        assert!(!valid_timezone("Europe"));
        assert!(!valid_timezone("Europe/"));
        assert!(!valid_timezone("../etc"));
    }

    #[test]
    fn steam_brings_its_friends() {
        assert_eq!(
            gaming_dependencies(true, "gaming.steam"),
            vec![("gaming.enable", true), ("gaming.controllerSupport", true)]
        );
        assert!(gaming_dependencies(false, "gaming.mangohud").is_empty());
        assert_eq!(feature_key("ssh"), Some("services.openssh"));
        assert_eq!(feature_key("nope"), None);
    }
}
