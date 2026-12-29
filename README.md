# abora-tools

The system tools of [Abora OS](https://github.com/AboraOS/Abora-OS), in Rust. This is
the Abora 5 home of everything that changes a system or runs as root. The main
Abora repo pins this one in its `flake.lock`, so a release is always an exact set
of versions.

| Crate | Command | What it does | Status |
|---|---|---|---|
| `anix` | `anix` | anix for Abora 5. Ported: `show`, `status`, `version`, `wallpapers`, `profiles`, `generations`, `init`, `edit`, `set`, `enable`, `disable`, every `package` command, `apply`, `test`, `boot`, `diff`, `switch`, `rollback`, `save`, `config`, `gc`, `help`, `learn`, `quickstart`, `docs`, `service`, `history`, `undo`, `nixos`, `doctor`, plans and languages (`run`, `apply-plan`, `validate-plan`, `diff-plan`, `language`), and the terminal menus (`--gui`). Same checks, prompts and output; `anix.nix` edits go through `anix-edit`. Only commands `anix` doesn't know are still handed to the Shell `anix` named by `ABORA_ANIX_SHELL`, which passes them on to Abora OS's own `abora.sh` | In progress; identical to the Shell `anix` on thousands of random commands, and passes its test suites |
| `abt` | `abora-abt` | ABT, the Abora Transaction engine: every system change runs as PLAN → VALIDATE → SNAPSHOT → APPLY → VERIFY, and rolls back on failure | Ported from Python; passes the same tests, same output |
| `anix-edit` | `abora-anix-edit` | Edits `anix.nix` by reading it the way Nix does, instead of with `sed`: adds and removes packages, reads and writes settings (any text is escaped for Nix) | New; replaces the sed edits in `anix package` and `anix set` |
| `abora-core` | (library) | Code shared by every tool. Today it's the terminal UI | New |
| `abora-grab` | `grab` | Install apps from Nixpkgs or Flathub | Moved from Abora-OS `tools/` |
| `abora-plan-tool` | `abora-plan-tool` | Shape validation for ANIX Plan JSON | Moved from Abora-OS `tools/` |
| `update-core` | `abora-update-core` | The decisions behind `abora update`: which release to install, and blocking accidental downgrades | Ported from Vanta; identical on ~18,000 generated inputs |

Coming in Abora 5: the rest of `anix`, the rest of the updater and `abora-recovery`. The installer has its
own repo, [abora-installer](https://github.com/AboraOS/abora-installer), because it
runs on the install media and gets its own updates.

## Building

```sh
cargo build --workspace            # or: nix build .#default
cargo test --workspace
```

Every tool is built and tested on **x86_64 and aarch64** (see `.github/workflows/ci.yml`).

## The porting rule

A piece of Abora moves to Rust only after the old and new code give the same
results on the same inputs, including hostile ones. For ABT that's checked by:

```sh
# The Python ABT's own behaviour tests, run against both versions
python3 tests/parity/abt_parity.py target/debug/abora-abt
python3 tests/parity/abt_parity.py python3 ../Abora-OS/scripts/safety/abora-abt.py

# Transactions begun by one version and finished by the other, odd file names, bad requests
python3 tests/parity/abt_cross.py target/debug/abora-abt ../Abora-OS/scripts/safety/abora-abt.py
```

For the updater core, the Vanta original and the Rust port run side by side on the
same generated arguments (odd versions, huge numbers, non-ASCII tags, malformed
flags) and must print the same output, errors and exit status:

```sh
nix build -o vanta-update github:AboraOS/Abora-OS/edge#abora-update
python3 tests/parity/update_core_diff.py target/debug/abora-update-core vanta-update/bin/abora-update-core 5000
```

`anix-edit` is checked against Nix itself: generated `anix.nix` files (lists on
one line or several, comments, other package lists, dotted names) are edited, then
`nix-instantiate` evaluates each result to confirm the package list is exactly right
and nothing else changed. The old `sed` edits run on the same files for comparison:

```sh
python3 tests/parity/anix_edit_check.py target/debug/abora-anix-edit 700
python3 tests/parity/anix_option_check.py target/debug/abora-anix-edit 500
```

The second one sets random settings to hostile values (quotes, `${`, line breaks,
sed characters, non-ASCII text) and checks that Nix reads back exactly that value
and that nothing else changed.

The Rust `anix` runs side by side with the Shell `anix.sh` it replaces. Each case
is a sandbox (maybe an `anix.nix`, changed at random; maybe the installer's
`abora-local.nix`; a wallpaper folder or none) and one to four random commands with
good and bad values for every setting, feature and package name. Both must give the
same exit code and exactly the same output, and end with the same `anix.nix`
(ignoring comments and spacing):

```sh
nix build .#abora-anix -o anix-result
python3 tests/parity/anix_shell_parity.py anix-result/bin/anix ../Abora-OS/scripts/core/anix.sh 500
```

A second comparison covers the commands that rebuild, snapshot and show the
system (`apply`, `test`, `boot`, `diff`, `switch`, `rollback`, `save`, `status`,
the package commands...). It uses fake `nixos-rebuild`, `nix` and `nix-env`
programs that record how they're called and fail like Nix does, and a real Git
snapshot repo. It leaves out `gc`, `profiles`, and `doctor` with a `flake.nix`: the Shell
`anix` puts `/usr/bin` before the PATH it is given, so for those it would reach
the machine's real Nix.

And the Shell `anix`'s own test suites (`anix.test.sh`, `abora.test.sh`) run
against the Rust one, through a `scripts/anix.sh` that starts the Rust binary.
The script also runs them with the Shell `anix` and checks that the same checks
ran, and it lists the three checks the Rust `anix` fails on purpose:

```sh
python3 tests/parity/anix_system_parity.py anix-result/bin/anix ../Abora-OS/scripts/core/anix.sh 300
bash tests/parity/anix_shell_suite.sh anix-result/bin/anix ../Abora-OS
```

The text of `anix help` and `anix learn` isn't retyped: `tools/anix_help_gen.py`
translates it from `anix.sh` into `crates/anix/src/help.rs`.

These differences are on purpose. The Rust `anix` checks a command before changing
anything, so a refused command leaves `anix.nix` exactly as it was (the Shell one
creates the file, or repairs its header, first). And it reads `anix.nix` the way
Nix does, so it can edit files the Shell one refuses: lists over several lines, or
`anix.packages` holding comments, and replace a computed value like
`lib.mkDefault "UTC"`. When a setting is missing its `;` (which `nixos-rebuild`
would reject anyway), it refuses every edit and names the line, where the Shell
one still edited the other lines.

In the terminal menus, each action runs like the command it stands for, and
stops where that command stops. The Shell menus ran each action with `set -e`
switched off (Bash does that inside `( ... ) || true`), so after a failed step
they carried on, and could print "Rollback complete." after a failed rollback.
The Profiles menu also shows its list of profiles and its prompt; the Shell one
captured them along with the answer, so they never showed and the profile name
came out wrong. `anix package list` and `status` don't count an old-style
`nix profile` entry with no name as a package called `null`, and `anix profiles`
reads the names Nix lists correctly (the Shell one glued them into one word).

## Code style

These tools are meant to be easy to read for someone coming from C#:

- Plain loops and `if`s; iterator chains only where they're clearer.
- No lifetime annotations or heavy generics unless there's no other way.
- Owned `String`s and `.clone()` where they make the code simpler. These tools
  wait on `nixos-rebuild`, not on copying text.
- `#![forbid(unsafe_code)]` in every crate.

## License

GPL-3.0, like Abora OS. (`abora-grab` and `abora-plan-tool` still declare MIT in
their `Cargo.toml`, as they did in the main repo.)
