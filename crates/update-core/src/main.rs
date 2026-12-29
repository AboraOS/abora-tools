//! abora-update-core: the decisions behind `abora update`.
//!
//! The Rust port of tools/abora-update (Vanta) from the Abora-OS repo. The Shell
//! updater calls it for decisions and keeps doing the I/O (git, files, UI).
//!
//!   resolve-ref --channel <c> --current-version <v> [--tags "<space separated>"]
//!               [--edge-exists] [--fallback-mode] [--fallback-ref <ref>]
//!               [--pre-alpha-ref <ref>]
//!       exit 0: prints "<effective ref>\t<reason>"
//!       exit 1: no ref could be resolved for the channel; prints nothing
//!
//!   guard-downgrade --current-version <v> --selected-ref <ref> [--allow-downgrade]
//!       exit 0: the update may proceed; exit 2: blocked, it would be a downgrade
//!
//! Usage errors exit 64 (EX_USAGE), like the Vanta and C# versions before it.

#![forbid(unsafe_code)]

mod resolver;
mod version;

use std::process::exit;

/// Print a usage error and exit 64.
fn usage_error(message: &str) -> ! {
    eprintln!("{message}");
    exit(64);
}

/// Flags that take no value.
fn is_switch(flag: &str) -> bool {
    matches!(
        flag,
        "--edge-exists" | "--fallback-mode" | "--allow-downgrade"
    )
}

/// The parsed options: `--flag value` pairs (in order) and the switches given.
struct Args {
    values: Vec<(String, String)>,
    switches: Vec<String>,
}

impl Args {
    /// Accepts only `--switch` and `--flag value`, like the Vanta and C# parsers.
    /// Unknown flags are allowed and ignored.
    fn parse(args: &[String]) -> Args {
        let mut values = Vec::new();
        let mut switches = Vec::new();
        let mut pending: Option<&str> = None;
        for arg in args {
            if let Some(name) = pending.take() {
                values.push((name.to_string(), arg.clone()));
                continue;
            }
            if !arg.starts_with("--") {
                usage_error(&format!("Unexpected argument: {arg}"));
            }
            if is_switch(arg) {
                switches.push(arg.clone());
            } else {
                pending = Some(arg);
            }
        }
        if let Some(name) = pending {
            usage_error(&format!("Missing value for {name}"));
        }
        Args { values, switches }
    }

    /// The value of `--name value` (the last one given), if it was given.
    fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .rev()
            .find(|(flag, _)| flag == name)
            .map(|(_, value)| value.as_str())
    }

    fn value_or_empty(&self, name: &str) -> &str {
        self.value(name).unwrap_or("")
    }

    fn require(&self, name: &str) -> &str {
        match self.value(name) {
            Some(value) => value,
            None => usage_error(&format!("Missing required option: {name}")),
        }
    }

    fn switch(&self, name: &str) -> bool {
        self.switches.iter().any(|flag| flag == name)
    }
}

/// "v1 v2\tv3\n" -> ["v1", "v2", "v3"]
fn split_tags(text: &str) -> Vec<&str> {
    text.split([' ', '\t', '\n', '\r'])
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn resolve_ref(args: &Args) {
    let channel = args.require("--channel");
    let current_version = args.require("--current-version");
    if !resolver::valid_version_pattern(current_version) {
        usage_error(&format!(
            "Unsupported characters in --current-version: {current_version}"
        ));
    }
    let pre_alpha_ref = args.value("--pre-alpha-ref").unwrap_or("edge");
    let result = resolver::resolve(
        channel,
        current_version,
        &split_tags(args.value_or_empty("--tags")),
        args.switch("--edge-exists"),
        args.switch("--fallback-mode"),
        args.value_or_empty("--fallback-ref"),
        pre_alpha_ref,
    );
    match result {
        Some(found) => println!("{}\t{}", found.reference, found.reason),
        None => exit(1),
    }
}

fn guard_downgrade(args: &Args) {
    let current_version = args.require("--current-version");
    let selected_ref = args.require("--selected-ref");
    if !resolver::guard_allows(
        current_version,
        selected_ref,
        args.switch("--allow-downgrade"),
    ) {
        exit(2);
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = argv.split_first() else {
        usage_error("Usage: abora-update <resolve-ref|guard-downgrade> [options]");
    };
    match command.as_str() {
        "resolve-ref" => resolve_ref(&Args::parse(rest)),
        "guard-downgrade" => guard_downgrade(&Args::parse(rest)),
        _ => usage_error(&format!("Unknown command: {command}")),
    }
}

/// The checks from tools/abora-update/tests.vanta, one for one.
#[cfg(test)]
mod tests {
    use super::resolver::{guard_allows, resolve};
    use super::version::*;

    fn reference(result: Option<super::resolver::Found>) -> String {
        result
            .map(|found| found.reference)
            .unwrap_or_else(|| "<none>".into())
    }

    #[test]
    fn version() {
        assert_eq!(tag_base_version("v4.1-DEMO2"), "4.1");
        assert_eq!(tag_base_version("v3.14"), "3.14");
        assert_eq!(tag_base_version("4.0"), "4.0");
        assert_eq!(tag_base_version("v4.0-EVEREST-ALPHA"), "4.0");
        assert_eq!(tag_base_version("edge"), "edge");

        assert!(is_final_release_tag("v4.0"));
        assert!(is_final_release_tag("v3.14"));
        assert!(!is_final_release_tag("v4.0-EVEREST-ALPHA"));
        assert!(!is_final_release_tag("edge"));
        assert!(!is_final_release_tag("4.0"));

        assert!(is_demo_release_tag("v4.0-EVEREST-ALPHA"));
        assert!(is_demo_release_tag("v4.1-DEMO2"));
        assert!(is_demo_release_tag("v4.1-rc1"));
        assert!(!is_demo_release_tag("v3.14"));
        assert!(!is_demo_release_tag("edge"));

        assert!(version_less_than("3.14", "4.0"));
        assert!(!version_less_than("4.0", "3.14"));
        assert!(!version_less_than("4.0", "4.0"));
        assert!(version_less_than("4.9", "4.10"), "numerically");
        assert!(
            !version_less_than("test-prealpha", "4.0"),
            "non-numeric refs never sort as older"
        );
        assert!(
            version_less_than("4.0", "test-prealpha"),
            "numeric sorts before non-numeric"
        );

        assert_eq!(latest_tag(["v2.5.0", "v3.14"]), "v3.14");
        assert_eq!(latest_tag([]), "");
    }

    #[test]
    fn resolver() {
        let none: [&str; 0] = [];
        assert_eq!(
            reference(resolve(
                "stable",
                "3.14",
                &["v2.5.0", "v3.14"],
                false,
                false,
                "",
                "edge"
            )),
            "v3.14"
        );
        assert_eq!(
            reference(resolve(
                "stable",
                "3.14",
                &["v2.5.0"],
                false,
                false,
                "",
                "edge"
            )),
            "edge"
        );
        let no_tags = resolve("stable", "4.0", &none, true, false, "", "edge").unwrap();
        assert_eq!(no_tags.reference, "edge");
        assert!(no_tags.reason.contains("could not read release tags"));
        assert_eq!(
            reference(resolve("stable", "4.0", &none, false, false, "", "edge")),
            "<none>"
        );
        assert_eq!(
            reference(resolve(
                "demo",
                "4.0",
                &["v4.0-EVEREST-ALPHA", "v3.14"],
                false,
                false,
                "",
                "edge"
            )),
            "v4.0-EVEREST-ALPHA"
        );
        assert_eq!(
            reference(resolve(
                "stable",
                "4.0",
                &["v4.0-EVEREST-ALPHA"],
                false,
                false,
                "",
                "edge"
            )),
            "v4.0-EVEREST-ALPHA"
        );
        assert_eq!(
            reference(resolve("edge", "4.0", &["v99.0"], false, false, "", "edge")),
            "edge"
        );
        assert_eq!(
            reference(resolve(
                "unstable",
                "4.0",
                &["v99.0"],
                false,
                false,
                "",
                "edge"
            )),
            "edge"
        );
        assert_eq!(
            reference(resolve(
                "pre-alpha",
                "4.0",
                &none,
                false,
                false,
                "",
                "some-branch"
            )),
            "some-branch"
        );
        assert_eq!(
            reference(resolve(
                "stable", "3.14", &none, false, true, "v2.5.0", "edge"
            )),
            "v2.5.0"
        );
        assert_eq!(
            reference(resolve("bogus", "4.0", &none, false, false, "", "edge")),
            "edge"
        );
        assert_eq!(
            reference(resolve(
                "stable",
                "3.14",
                &["v2.5.0", "v3.14-DEMO", "v3.14"],
                false,
                false,
                "",
                "edge"
            )),
            "v3.14"
        );
    }

    #[test]
    fn guard() {
        assert!(!guard_allows("4.0", "v3.14", false));
        assert!(guard_allows("4.0", "v3.14", true));
        assert!(guard_allows("4.0", "edge", false));
        assert!(guard_allows("3.14", "v4.0", false));
        assert!(guard_allows("4.0", "test-prealpha", false));
    }
}
