#!/usr/bin/env python3
"""Run the Rust anix and the Shell anix on the same commands and compare them.

Each case starts from the same sandbox: maybe an anix.nix (the real template,
then changed at random: settings removed, comments added, odd spacing, an old
header without `pkgs`, packages already listed), maybe an abora-local.nix
from the installer, a wallpaper folder or none. Then 1 to 4 random anix
commands run against two copies of it: `set` with good and bad values for
every key, `enable`/`disable` with every feature name, and `package
add`/`remove`.

After every command the two must agree on the exit code, and print exactly
the same thing on stdout and on stderr. At the end their anix.nix files must
match once comments and spacing are ignored (the Shell writes booleans with
sed and drops a comment at the end of the line; the Rust one keeps it), and
the Rust file must evaluate with nix-instantiate. When every command was
refused, the Rust anix must have left anix.nix exactly as it was (the Shell
one creates it, or repairs its header, before it checks the command).

Usage: anix_shell_parity.py <rust anix> <scripts/core/anix.sh> [cases] [seed]
Needs bash and nix-instantiate on PATH.
"""

import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
TEMPLATE = (HERE / "../../crates/anix/src/template.nix").read_text()

PACKAGES = ["firefox", "git", "vim", "htop", "python3", "kdePackages.kate",
            "python3Packages.requests", "nerd-fonts.fira-code", "go_1_23", "neovim-unwrapped"]
BAD_PACKAGES = ["c++", "3d", "a..b", "-x", "a b", "kate.", "x;y"]
ZONES = ["Europe/Paris", "America/New_York", "Etc/GMT+5", "America/Argentina/Salta"]
WALLPAPERS = ["a.jpg", "b.png", "titlis-alps.jpg", "space name.jpg"]

SET_VALUES = {
    "hostname": ["box", "my-pc", "A1", "-bad", "bad-", "a.b", "a_b", "x" * 63],
    "timezone": ["UTC", "Europe/Paris", "Etc/GMT+5", "Mars/Olympus", "Europe", "utc", "../x/y",
                 "America/Argentina/Salta"],
    "keyboard": ["us", "de-latin1", ".us", "fr_bepo", "a/b"],
    "keyboard.console": ["us", "br-abnt2", "", "de latin1"],
    "keyboard.xkb": ["us", "us,de", "US", "us,", "latam", "us,de,fr2"],
    "desktop": ["gnome", "plasma", "calide", "none", "kde", "Gnome", "i3"],
    "wallpaper": WALLPAPERS + ["alpine-glacier.jpg", "missing.jpg", "sub"],
    "shell": ["bash", "zsh", "fish", "sh", "nu"],
    "gc.days": ["14d", "1d", "14", "d", "007d", "14 d"],
    "gc.dates": ["weekly", "daily", "Mon *-*-* 03:00:00", "Sun 03:00", "weekly;", "a|b", "x@y"],
    "garbageCollect.dates": ["monthly", "a&b"],
    "kernel": ["default", "cachyos", "zen", "Default"],
    "gaming.kernel": ["cachyos", ""],
    "nosuchkey": ["value"],
    "anix.hostname": ["x"],
}
HOSTILE = ['a"b', "a\\b", "a${b}", "line\nbreak", "tab\there", "&", "@", "a$b", "  "]

FEATURES = ["allowUnfree", "unfree", "experimentalNix", "flakes", "bluetooth", "printing",
            "printers", "flatpak", "audio", "sound", "openssh", "ssh", "thermald", "tlp", "gaming",
            "gaming.steam", "steam", "gaming.big-picture", "bigPicture", "big-picture",
            "gaming.autostart", "gaming.bigPictureAutostart", "gaming.gamescope", "gamescope",
            "gaming.controllers", "controller", "gaming.mangohud", "mangohud", "gamemode",
            "gaming.vulkan", "vulkanTools", "gaming.launchers", "launchers", "gaming.kernel",
            "kernel", "garbageCollect", "gc", "nosuchfeature", "Bluetooth", ""]


def random_command(rng: random.Random) -> list[str]:
    kind = rng.random()
    if kind < 0.45:
        key = rng.choice(list(SET_VALUES))
        if rng.random() < 0.12:
            value = rng.choice(HOSTILE)
        else:
            value = rng.choice(SET_VALUES[key])
        if rng.random() < 0.03:
            return ["set", key]
        return ["set", key, value]
    if kind < 0.75:
        return [rng.choice(["enable", "disable"]), rng.choice(FEATURES)]
    if kind < 0.97:
        action = rng.choice(["add", "add", "remove", "rm", "bogus"])
        name = rng.choice(BAD_PACKAGES) if rng.random() < 0.15 else rng.choice(PACKAGES)
        if rng.random() < 0.03:
            return ["package", action]
        return [rng.choice(["package", "pkg"]), action, name]
    return ["package", rng.choice(["help", "list"])]   # list: handed to the Shell anix


def random_anix_file(rng: random.Random) -> str:
    seeds = {"hostname": "abora", "timezone": "UTC", "keyboard_console": "us",
             "keyboard_xkb": "us", "desktop": rng.choice(["gnome", "plasma", "sway"]),
             "wallpaper": "titlis-alps.jpg"}
    text = TEMPLATE
    for name, value in seeds.items():
        text = text.replace("${" + name + "}", value)
    lines = text.split("\n")

    setting_lines = [i for i, line in enumerate(lines) if re.match(r"\s*anix\.\S+ = ", line)]
    for i in setting_lines:
        roll = rng.random()
        if roll < 0.08 and "anix.enable" not in lines[i]:
            lines[i] = ""                                     # the setting isn't there
        elif roll < 0.16:
            lines[i] += "  # " + rng.choice(["changed", "note", "set by me"])
        elif roll < 0.22:
            lines[i] = lines[i].replace(" = ", "=", 1)
        elif roll < 0.30 and lines[i].rstrip().endswith(("true;", "false;")):
            lines[i] = re.sub(r"(true|false);", rng.choice(["true;", "false;"]), lines[i])
    for i, line in enumerate(lines):
        if "anix.packages = with pkgs; [ ];" in line and rng.random() < 0.5:
            names = rng.sample(PACKAGES, rng.randint(1, 4))
            lines[i] = line.replace("[ ]", "[ " + " ".join(names) + " ]")
    text = "\n".join(lines)
    if rng.random() < 0.15:
        text = text.replace("{ pkgs, ... }:", rng.choice(["{ ... }:", "{ lib, ... }:", "{config, ...}:"]))
    return text


def random_abora_local(rng: random.Random) -> str:
    lines = ["{ ... }:", "{"]
    choices = {"hostname": ["laptop", "work-pc"], "timezone": ZONES,
               "keyboard.console": ["de-latin1", "us"], "keyboard.xkb": ["de", "us,de"],
               "desktop": ["gnome", "plasma", "hyprland", "calide"], "wallpaper": WALLPAPERS}
    for key, values in choices.items():
        if rng.random() < 0.6:
            lines.append(f'  abora.{key} = "{rng.choice(values)}";')
    lines.append("}")
    return "\n".join(lines) + "\n"


def make_sandbox(root: Path, rng: random.Random) -> None:
    etc = root / "etc"
    etc.mkdir(parents=True)
    if rng.random() < 0.75:
        (etc / "anix.nix").write_text(random_anix_file(rng))
    if rng.random() < 0.6:
        (etc / "abora-local.nix").write_text(random_abora_local(rng))
    if rng.random() < 0.6:
        wallpapers = root / "wallpapers"
        wallpapers.mkdir()
        for name in rng.sample(WALLPAPERS, rng.randint(1, len(WALLPAPERS))):
            (wallpapers / name).write_text("x")
        (wallpapers / "sub").mkdir()
        os.symlink("a.jpg", wallpapers / "link.jpg")
    zones = root / "zoneinfo"
    for zone in ZONES:
        (zones / zone).parent.mkdir(parents=True, exist_ok=True)
        (zones / zone).write_text("TZif")


def sandbox_env(root: Path, shell_anix: str, assume_yes: bool) -> dict[str, str]:
    env = {
        "PATH": os.environ["PATH"],
        "HOME": str(root / "home"),
        "LC_ALL": "C.UTF-8",
        "ANIX_NO_SUDO": "1",
        "ABORA_NO_ABT": "1",
        "ABORA_VERSION": "test",
        "ANIX_VERSION": "test",
        "ANIX_SYSTEM_CONFIG": str(root / "etc"),
        "ANIX_WALLPAPER_DIR": str(root / "wallpapers"),
        "ANIX_STATE_DIR": str(root / "state"),
        "TZDIR": str(root / "zoneinfo"),
        "ABORA_ANIX_SHELL": shell_anix,
    }
    if assume_yes:
        env["ANIX_ASSUME_YES"] = "1"
    return env


def run(program: list[str], args: list[str], env: dict[str, str]) -> tuple[int, str, str]:
    done = subprocess.run(program + args, env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True, timeout=60)
    return done.returncode, done.stdout, done.stderr


def normalized(text: str) -> str:
    """The file without comments and spacing. None of the values used here hold a '#'."""
    without_comments = re.sub(r"#[^\n]*", "", text)
    return re.sub(r"\s+", "", without_comments)


def evaluates(path: Path) -> bool:
    pkgs = "{ inter = 1; nerd-fonts = { jetbrains-mono = 1; fira-code = 1; }; " \
           "kdePackages = { kate = 1; }; python3Packages = { requests = 1; }; " \
           "firefox = 1; git = 1; vim = 1; htop = 1; python3 = 1; go_1_23 = 1; neovim-unwrapped = 1; }"
    expr = f"(import {path} {{ pkgs = {pkgs}; lib = {{}}; config = {{}}; }}).anix"
    done = subprocess.run(["nix-instantiate", "--eval", "--strict", "--json", "--expr", expr],
                          capture_output=True, text=True)
    return done.returncode == 0


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 64
    rust = str(Path(sys.argv[1]).resolve())
    shell_anix = str(Path(sys.argv[2]).resolve())
    cases = int(sys.argv[3]) if len(sys.argv) > 3 else 300
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else random.randrange(1 << 30)
    rng = random.Random(seed)
    print(f"{cases} cases, seed {seed}")

    failures = 0
    commands_run = 0
    commands_ok = 0
    for case in range(cases):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp) / "base"
            make_sandbox(base, rng)
            shutil.copytree(base, Path(tmp) / "rust", symlinks=True)
            shutil.copytree(base, Path(tmp) / "shell", symlinks=True)
            assume_yes = rng.random() < 0.5
            commands = [random_command(rng) for _ in range(rng.randint(1, 4))]

            problems = []
            rust_succeeded = False
            for args in commands:
                commands_run += 1
                got_rust = run([rust], args, sandbox_env(Path(tmp) / "rust", shell_anix, assume_yes))
                got_shell = run(["bash", shell_anix], args,
                                sandbox_env(Path(tmp) / "shell", shell_anix, assume_yes))
                commands_ok += got_rust[0] == 0
                if got_rust[0] == 0 and args[-1] not in ("help", "list"):
                    rust_succeeded = True
                if got_rust != got_shell:
                    problems.append(f"anix {args!r}\n  rust:  {got_rust!r}\n  shell: {got_shell!r}")
                    break

            rust_file = Path(tmp) / "rust/etc/anix.nix"
            shell_file = Path(tmp) / "shell/etc/anix.nix"
            if not problems:
                # The Shell anix creates anix.nix (or repairs its header) before
                # checking the command; the Rust one checks first. So when every
                # command was refused, the Rust side must have changed nothing.
                base_file = base / "etc/anix.nix"
                if not rust_succeeded:
                    before = base_file.read_text() if base_file.exists() else None
                    after = rust_file.read_text() if rust_file.exists() else None
                    if before != after:
                        problems.append("the Rust anix changed anix.nix although every command was refused")
                elif rust_file.exists() != shell_file.exists():
                    problems.append(f"anix.nix exists: rust {rust_file.exists()}, shell {shell_file.exists()}")
                elif rust_file.exists():
                    rust_text, shell_text = rust_file.read_text(), shell_file.read_text()
                    if normalized(rust_text) != normalized(shell_text):
                        problems.append(f"files differ\n--- rust\n{rust_text}\n--- shell\n{shell_text}")
                    elif rust_text != shell_text and not evaluates(rust_file):
                        problems.append(f"rust file doesn't evaluate\n{rust_text}")

            if problems:
                failures += 1
                if failures <= 5:
                    print(f"\nCase {case} (assume_yes={assume_yes}), commands {commands!r}:")
                    for problem in problems:
                        print(problem)

    print(f"\n{cases - failures}/{cases} cases identical "
          f"({commands_run} commands, {commands_ok} of them succeeded)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
