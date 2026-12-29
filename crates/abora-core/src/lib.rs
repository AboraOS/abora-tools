//! Shared code for Abora's Rust tools.
//!
//! Today this is the terminal UI. It prints exactly what the Python tools print
//! (`scripts/support/abora_core.py` in the Abora-OS repo), so a tool can move
//! from Python to Rust without its output changing.

#![forbid(unsafe_code)]

pub mod ui;
