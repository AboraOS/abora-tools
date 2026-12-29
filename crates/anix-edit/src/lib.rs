//! Safe edits to anix.nix: the package list and `anix.<key>` settings, read
//! the way Nix reads them instead of with sed. Used by the `abora-anix-edit`
//! command and by the Rust `anix`.

#![forbid(unsafe_code)]

pub mod list;
pub mod options;
