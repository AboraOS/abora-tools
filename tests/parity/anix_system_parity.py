#!/usr/bin/env python3
"""Compare the Rust anix and the Shell anix on the commands that rebuild,
snapshot and show the system.

Each case builds a sandbox: an anix.nix (or none), maybe a flake.nix with
profiles, maybe a Git snapshot repo (clean or with unsaved changes), maybe
system generation links, anix's own settings file, and fake nixos-rebuild,
nix, nix-env and nix-collect-garbage programs. The fakes write down how they
were called and succeed or fail as the case says (with the kind of error
Nix prints: an unknown option, an unfree package, a syntax error, a missing
package, a network failure).

Then 1 to 4 random commands run against two copies of it: show, status,
version, wallpapers, generations, config, save, init, apply, test, boot,
diff, switch, rollback, the package commands, help, learn, docs,
quickstart, service (fake systemctl, made-up unit names), history/undo
(fake abora-abt), plans and languages (run, apply-plan, validate-plan,
diff-plan, language: JSON, .anix and YAML plans, a fake adapter, broken
manifests; abora-plan-tool is taken from $ABORA_PLAN_TOOL, or from beside
the Rust anix), nixos (an Abora flake, a stable-release file, a failing
or working `nix flake update`), doctor, and the terminal menus (`--gui`,
with typed answers).

After every command both must agree on the exit code, stdout and stderr
(sandbox paths and random temp names replaced by placeholders). At the end
they must have called the fake programs in the same way, and left the same
anix.nix, settings file and snapshot history.

Not tested here: `gc`, `profiles`, and `doctor` when there is a flake.nix. The Shell anix puts the system folders
(/usr/bin and so on) before the PATH it is given, so for commands it runs as
the user (not through ANIX_ROOT_PATH) it would find the machine's real Nix
instead of the fakes: `gc user` would really collect garbage, and `profiles`
would run a real `nix eval` (and doctor a real `nix flake show`). anix.test.sh
covers `profiles` with its own fakes.

Usage: anix_system_parity.py <rust anix> <scripts/core/anix.sh> [cases] [seed]
Needs bash and git on PATH.
"""

import difflib
import json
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

FAKE_REBUILD = r"""#!/usr/bin/env bash
printf 'nixos-rebuild %s\n' "$*" >> "$FAKE_DIR/calls"
action="$1"
if [[ -f "$FAKE_DIR/rebuild-fails-$action" || -f "$FAKE_DIR/rebuild-fails" ]]; then
    cat "$FAKE_DIR/rebuild-error" >&2
    exit "$(cat "$FAKE_DIR/rebuild-code" 2>/dev/null || echo 1)"
fi
echo "building the system configuration..."
echo "fake rebuild: done" >&2
"""

FAKE_NIX = r"""#!/usr/bin/env bash
printf 'nix %s\n' "$*" >> "$FAKE_DIR/calls"
case "$1 $2" in
    "profile list") cat "$FAKE_DIR/profile.json" 2>/dev/null; exit 0 ;;
    "profile add")
        [[ "${3:-}" == --help ]] && { [[ -f "$FAKE_DIR/old-nix" ]] && exit 1; exit 0; } ;;
esac
if [[ "$1" == eval ]]; then exit 1; fi
if [[ -f "$FAKE_DIR/nix-fails" ]]; then
    cat "$FAKE_DIR/nix-error" >&2
    exit 1
fi
echo "nix: ok"
"""

FAKE_NIX_ENV = r"""#!/usr/bin/env bash
printf 'nix-env %s\n' "$*" >> "$FAKE_DIR/calls"
[[ -f "$FAKE_DIR/generations" ]] && cat "$FAKE_DIR/generations"
exit 0
"""

FAKE_SYSTEMCTL = r"""#!/usr/bin/env bash
printf 'systemctl %s\n' "$*" >> "$FAKE_DIR/calls"
[[ "${2:-}" == abora-failing-unit* || "${3:-}" == abora-failing-unit* ]] && exit 3
echo "fake systemctl: ok"
"""

FAKE_ABT = r"""#!/usr/bin/env bash
printf 'abora-abt %s\n' "$*" >> "$FAKE_DIR/calls"
[[ "$1" == undo && "${2:-}" == bad ]] && { echo "abora-abt: no transaction bad" >&2; exit 2; }
echo "fake abt: $1"
"""

FAKE_GC = r"""#!/usr/bin/env bash
printf 'nix-collect-garbage %s\n' "$*" >> "$FAKE_DIR/calls"
echo "0 store paths deleted"
"""

NIX_ERRORS = [
    "error: The option `anix.nosuch' does not exist. Definition values:\n- In `/etc/nixos/anix.nix'\n",
    "error: The option `abora' does not exist.\n",
    "error: Package 'steam' has an unfree license ('unfreeRedistributable'), refusing to evaluate.\n",
    "line 1\nline 2\nerror: syntax error, unexpected '}'\n  at /etc/nixos/anix.nix:12:1\nline 5\n\nline 7\n",
    "\n".join(f"build line {i}" for i in range(30)) + "\n",
    "error: flake 'flake:nixpkgs' does not provide attribute 'packages.x86_64-linux.nosuch'\n",
    "error: unable to download 'https://cache.nixos.org/x': Could not resolve host\n",
    "",
]

PROFILE_LISTS = [
    None,
    {"elements": {"hello": {}, "cowsay": {}}},
    {"elements": [{"attrPath": "legacyPackages.x86_64-linux.htop"}, {"attrPath": "a."}]},
    {"elements": {}},
    "not json",
]

SECRET_LINES = ["  # password = \"hunter2\";", "  services.x.apiKey = 1;", "  token: abc"]


def random_command(rng: random.Random) -> list[str]:
    profiles = ["abora", "gaming", "minimal", "bad name", "--now", ""]
    choice = rng.randrange(34)
    if choice >= 31:
        return [rng.choice(["--gui", "gui"]), "<stdin>" + random_menu_input(rng)]
    if choice >= 26:
        return random_plan_command(rng)
    if choice in (23, 24):
        return ["nixos" if rng.random() < 0.8 else "release"] + rng.choice(
            [[], ["status"], ["stable"], ["unstable"], ["stable"], ["unstable"], ["help"], ["bogus"]])
    if choice == 25:
        return ["doctor"] + rng.choice([[], ["--fix"], ["--repair"], ["--bad"]])
    if choice == 19:
        return [rng.choice(["help", "--help", "-h", "learn", "commands", "docs", "doc"])]
    if choice == 20:
        return ["quickstart"]
    if choice == 21:
        return ["service"] + rng.choice([[], ["status"], ["restart", "abora-test-unit"], ["enable", "abora-test-unit"],
                                         ["stop", "abora-failing-unit"], ["explode", "abora-test-unit"]])
    if choice == 22:
        return rng.choice([["history"], ["transactions", "--json"], ["undo"], ["undo", "t-1"], ["undo", "bad"],
                           ["undo", "--keep-edits", "t-2"], ["undo", "a", "b"]])
    if choice == 0:
        return [rng.choice(["show", "status", "version", "-v", "wallpapers", "init"])]
    if choice == 1:
        return [rng.choice(["generations", "gens"])]
    if choice == 2:
        return rng.choice([["config"], ["config", "show"], ["config", "tool", "show"],
                           ["config", "set", "snapshots.push", rng.choice(["true", "off", "maybe", "1"])],
                           ["config", "set", "other.key", "x"], ["config", "set"], ["config", "bogus"]])
    if choice == 3:
        return ["save"] + rng.choice([[], ["my snapshot"], ["x; y"]])
    if choice in (4, 5):
        return ["apply"]
    if choice == 6:
        return [rng.choice(["test", "boot", "diff"])] + rng.choice([[], ["nix"], ["nix", rng.choice(profiles)], ["other"]])
    if choice in (7, 8):
        args = ["switch"]
        for _ in range(rng.randint(0, 3)):
            args.append(rng.choice(["nix", "gaming", "--now", "--fast", "bad name"]))
        return args
    if choice in (9, 10):
        args = ["rollback"]
        for _ in range(rng.randint(0, 3)):
            args.append(rng.choice(["nix", "gaming", "--now", "other", "--x"]))
        return args
    if choice == 11:
        return [rng.choice(["status", "show"])]
    if choice == 12:
        return ["package", rng.choice(["list", "ls", ""])]
    if choice == 13:
        return [rng.choice(["package install", "install", "package get"])][0].split() + \
            rng.sample(["hello", "cowsay", "firefox", "github:owner/tool", "bad..name", "-x", "htop"], rng.randint(0, 2))
    if choice == 14:
        return [rng.choice(["package uninstall", "uninstall"])][0].split() + \
            rng.sample(["hello", "htop", "firefox", "nosuch", "a..b"], rng.randint(0, 2))
    if choice == 15:
        return ["package", rng.choice(["upgrade", "update"])] + rng.sample(["hello", "bad..x"], rng.randint(0, 1))
    if choice == 16:
        return rng.choice([["package", "search", "fire"], ["search"], ["search", "a", "b"], ["package", "find"]])
    if choice == 17:
        return ["package", "keep"] + rng.sample(["hello", "firefox", "3d!"], rng.randint(0, 1))
    return [rng.choice(["tinypm", "grab"])]


PLAN_OPS = [
    {"op": "set", "key": "hostname", "value": "planbox"},
    {"op": "package.add", "name": "firefox"},
    {"op": "package.add", "name": "ripgrep"},
    {"op": "package.remove", "name": "htop"},
    {"op": "set", "key": "timezone", "value": "Europe/Paris"},
    {"op": "set", "key": "timezone", "value": "Not/AZone"},
    {"op": "set", "key": "desktop", "value": "plasma"},
    {"op": "set", "key": "nosuch", "value": "x"},
    {"op": "set", "key": "hostname", "value": ""},
    {"op": "enable", "feature": "bluetooth"},
    {"op": "enable", "feature": "gaming.steam"},
    {"op": "enable", "feature": "gaming.kernel"},
    {"op": "disable", "feature": "gaming.steam"},
    {"op": "disable", "feature": "audio"},
    {"op": "enable", "feature": "teleporter"},
    {"op": "package.add", "name": "fire"},
    {"op": "package.remove", "name": "nosuch"},
    {"op": "package.add", "name": "bad name"},
    {"op": "explode"},
]

NATIVE_LINES = ["set hostname nativebox", "set gc.dates Sun 03:00:00", "enable bluetooth", "disable openssh",
                "enable gaming.steam", "package add git", "package remove htop", "# a comment", "",
                "set timezone UTC"]
BAD_NATIVE_LINES = ["package frob x", "launch rockets", "enable"]

YAML_PLANS = ["set:\n  hostname: yamlbox\nenable: [bluetooth]\npackages:\n  add: [git]\n",
              "disable:\n  - openssh\n", "set: &a\n  hostname: x\n", "nonsense: [1\n", ""]

ADAPTER = """#!/usr/bin/env bash
printf '%s' "$(cat "$FAKE_DIR/adapter-output")"
[[ ! -e "$FAKE_DIR/adapter-fails" ]]
"""


def random_menu_input(rng: random.Random, can_push: bool = True, has_anix_file: bool = True) -> str:
    """Typed answers for `anix --gui`. Never "Profiles > List" or the profile
    pickers (3-7): with a flake.nix those make the Shell anix run real Nix.

    Without a Git remote to push to, no snapshot saves (Snapshots > Save,
    Maintenance > Apply): the Shell menu runs each action with `set -e` off,
    so a failed push doesn't stop it there, where the Rust one stops like the
    command does. Without an anix.nix, no values that are refused: the Shell
    creates the file before refusing, the Rust one doesn't."""
    bad = ["bad host", "nope"] if has_anix_file else []
    bad_package = ["bad..name"] if has_anix_file else []
    keys = []
    for _ in range(rng.randint(1, 4)):
        top = rng.choice(["1", "2", "3", "4", "5", "6", "7", "8", "9", "x", ""])
        keys.append(top)
        if top == "" or top not in "2345678":
            if top == "1":
                keys.append("")
            if top == "":
                break
            continue
        for _ in range(rng.randint(0, 2)):
            if top == "2":
                pick = rng.choice(["1", "2", "3", "6", "8", "9", "2"])
                keys.append(pick)
                if pick != "9":
                    good = {"2": "newhost", "3": "Europe/Paris", "6": "plasma", "8": "zsh"}.get(pick, "")
                    keys.append(rng.choice(["newhost", "", "Europe/Paris", "plasma", "zsh"] + bad
                                           if has_anix_file else [good, ""]) if pick != "1" else "")
                    if keys[-1] != "" or pick == "1":
                        keys.append("")
            elif top == "3":
                pick = rng.choice(["1", "3", "6", "10", "11"])
                keys.append(pick)
                if pick != "11":
                    keys.append(rng.choice(["on", "off", "maybe", "y"]))
                    if keys[-1] != "maybe":
                        keys.append("")
            elif top == "4":
                # Not Rollback (8): when it fails, the Shell menu (set -e off)
                # still says "Rollback complete."; the CLI test covers it.
                keys += [rng.choice(["2", "9"]), ""]
            elif top == "5":
                pick = rng.choice(["1", "2", "3", "4"] if can_push else ["1", "3", "4"])
                keys.append(pick)
                if pick == "2":
                    keys.append(rng.choice(["", "menu snapshot"]))
                keys.append("")
            elif top == "6":
                pick = rng.choice(["1", "3", "4", "2", "5"])
                keys.append(pick)
                if pick != "1":
                    keys.append(rng.choice(["hello", "", "firefox"] + bad_package))
                keys.append("")
            elif top == "7":
                keys += [rng.choice(["1", "2", "3", "4", "5"] if can_push else ["1", "2", "3", "5"]), ""]
            elif top == "8":
                keys += [rng.choice(["1", "2", "4", "7"]), ""]
        keys.append(rng.choice(["0", "0", ""]))
    if rng.random() < 0.8:
        keys.append("0")
    text = "\n".join(keys) + "\n"
    return text if rng.random() < 0.9 else text.rstrip("\n")


def random_plan_command(rng: random.Random) -> list[str]:
    plan = rng.choice(["plan.json", "plan.json", "plan.json", "plan.anix", "plan.anix", "plan.yaml", "plan.yml", "plan.toml", "plan.cfg",
                       "noext", "missing.json"])
    extra = rng.sample(["--yes", "-y", "--language", "--bogus"], rng.choice([0, 0, 1, 1, 2]))
    if "--language" in extra:
        extra.insert(extra.index("--language") + 1, rng.choice(["anix", "yaml", "toml", "nosuch", "broken"]))
    choice = rng.randrange(6)
    if choice == 0:
        return ["run", "<ROOT>/plans/" + plan] + extra
    json_plan = "<ROOT>/plans/" + rng.choice(["plan.json", "plan.json", "plan.json", "noext", plan])
    if choice == 1:
        return ["apply-plan", json_plan] + rng.choice([[], ["--yes"], ["-y"], ["--no"]])
    if choice == 2:
        return ["validate-plan"] + rng.choice([[json_plan], [json_plan], []])
    if choice == 3:
        return ["diff-plan"] + rng.choice([["<ROOT>/plans/" + plan], []])
    if choice == 4:
        return [rng.choice(["language", "lang"])] + rng.choice([[], ["list"], ["list"], ["bogus"]])
    return ["language", "use"] + rng.sample(["anix", "yaml", "toml", "nosuch", "broken"], rng.randint(0, 1))


def write_plans(root: Path, rng: random.Random) -> None:
    plans = root / "plans"
    plans.mkdir()
    def plan_json() -> str:
        # Mostly plans that pass the checks, so applying them gets tested too.
        pool = PLAN_OPS[:12] if rng.random() < 0.7 else PLAN_OPS
        pool = [op for op in pool if op.get("value") != "" and op.get("key") != "nosuch"
                and op.get("feature") != "teleporter"] if pool is not PLAN_OPS else pool
        ops = rng.sample(pool, rng.randint(1, 4)) if rng.random() < 0.95 else []
        plan = {"planVersion": rng.choice(["1", "1", "1", "1", 1, "2"]), "language": rng.choice(["test", "", "toml"]),
                "operations": ops}
        if rng.random() < 0.05:
            del plan["operations"]
        return json.dumps(plan, indent=rng.choice([None, 2]))
    (plans / "plan.json").write_text(plan_json() if rng.random() < 0.9 else "{ not json")
    native = rng.sample(NATIVE_LINES, rng.randint(1, 4))
    if rng.random() < 0.25:
        native.insert(rng.randrange(len(native) + 1), rng.choice(BAD_NATIVE_LINES))
    (plans / "plan.anix").write_text("\n".join(native) + "\n")
    (plans / "plan.yaml").write_text(rng.choice(YAML_PLANS))
    (plans / "plan.yml").write_text(rng.choice(YAML_PLANS))
    (plans / "plan.toml").write_text("hostname = 'x'\n")
    (plans / "plan.cfg").write_text("x\n")
    (plans / "noext").write_text(plan_json())
    (root / "fake/adapter-output").write_text(plan_json() if rng.random() < 0.8 else "garbage")
    if rng.random() < 0.15:
        (root / "fake/adapter-fails").write_text("")
    write_fake(root / "bin/toml-adapter", ADAPTER)
    for dir_name in ("user-languages", "system-languages"):
        (root / dir_name).mkdir()
    def manifest(id_: str, command: list[str], extensions: list[str], version="1") -> str:
        return json.dumps({"id": id_, "name": id_.upper() + " plans", "planVersion": version,
                           "extensions": extensions, "command": command})
    where = lambda: root / rng.choice(["user-languages", "system-languages"])  # noqa: E731
    if rng.random() < 0.8:
        (where() / "toml.json").write_text(manifest("toml", ["toml-adapter"], [".toml"]))
    if rng.random() < 0.5:
        (where() / "broken.json").write_text(manifest("broken", ["no-such-adapter-cmd"], [".cfg"]))
    if rng.random() < 0.3:
        (where() / "old.json").write_text(manifest("old", ["toml-adapter"], [".old"], version="0"))
    if rng.random() < 0.3:
        (where() / "bad.json").write_text("{ nope")
    if rng.random() < 0.2:
        (where() / "empty.json").write_text(json.dumps({"id": "empty", "planVersion": "1", "command": []}))
    if rng.random() < 0.3:
        (root / "user-languages/toml-again.json").write_text(manifest("toml", ["toml-adapter"], [".toml"]))


def write_fake(path: Path, text: str) -> None:
    path.write_text(text)
    path.chmod(0o755)


def make_sandbox(root: Path, rng: random.Random) -> None:
    etc = root / "etc"
    etc.mkdir(parents=True)
    (root / "home").mkdir()
    (root / "tmp").mkdir()
    fake = root / "fake"
    fake.mkdir()
    bin_dir = root / "bin"
    bin_dir.mkdir()
    write_fake(bin_dir / "nixos-rebuild", FAKE_REBUILD)
    write_fake(bin_dir / "nix", FAKE_NIX)
    write_fake(bin_dir / "nix-collect-garbage", FAKE_GC)
    write_fake(bin_dir / "systemctl", FAKE_SYSTEMCTL)
    if rng.random() < 0.7:
        write_fake(bin_dir / "abora-abt", FAKE_ABT)
    if rng.random() < 0.7:
        write_fake(bin_dir / "nix-env", FAKE_NIX_ENV)
    if rng.random() < 0.5:
        (fake / "generations").write_text("   1   2026-01-01 10:00:00\n   2   2026-02-01 10:00:00   (current)\n")

    if rng.random() < 0.8:
        text = TEMPLATE
        for name, value in [("hostname", "box"), ("timezone", "UTC"), ("keyboard_console", "us"),
                            ("keyboard_xkb", "us"), ("desktop", rng.choice(["gnome", "plasma", "nonsense"])),
                            ("wallpaper", "titlis-alps.jpg")]:
            text = text.replace("${" + name + "}", value)
        # (No setting missing its `;`: the Rust anix refuses every edit of such
        # a file, where the Shell one edits lines other than the broken one.)
        if rng.random() < 0.2:
            text = text.replace('anix.hostname = "box";', 'anix.hostname = "box"; # mine')
        if rng.random() < 0.1:
            text = text.replace("anix.enable = true;", "anix.enable = true;\n  abora = { };")
        if rng.random() < 0.2:
            text = text.replace("anix.packages = with pkgs; [ ];", "anix.packages = with pkgs; [ firefox htop ];")
        if rng.random() < 0.15:
            text = text.replace("anix.allowUnfree = true;", "anix.allowUnfree = false;")
        if rng.random() < 0.2:
            text = text.replace("anix.services.audio = true;", "anix.services.audio = lib.mkDefault true ;")
        (etc / "anix.nix").write_text(text)
    if rng.random() < 0.5:
        desktop = rng.choice(["gnome", "plasma"])
        (etc / "abora-local.nix").write_text(f'{{ ... }}:\n{{\n  abora.desktop = "{desktop}";\n}}\n')
    if rng.random() < 0.3:
        branch = rng.choice(["nixos-25.11", "nixos-unstable", "nixos-25.05", "main", ""])
        description = "Abora installed system" if rng.random() < 0.85 else "My own flake"
        (etc / "flake.nix").write_text(
            "{\n"
            f'  description = "{description}";\n'
            f'  inputs.nixpkgs.url = "github:NixOS/nixpkgs/{branch}"; # Abora pins this\n'
            "  outputs = { self, nixpkgs }: { };\n}\n")
        if rng.random() < 0.5:
            (etc / "abora").mkdir()
            (etc / "abora/nixos-release").write_text(branch + "\n")
    elif rng.random() < 0.5:
        names = rng.sample(["abora", "gaming", "minimal", "work"], rng.randint(1, 3))
        body = "\n".join(f"    {n} = nixpkgs.lib.nixosSystem {{ }};" for n in names)
        (etc / "flake.nix").write_text("{\n  outputs = { nixpkgs, ... }: {\n" + body + "\n  };\n}\n")
    if rng.random() < 0.3:
        (etc / "flake.lock").write_text("{}\n")
    if rng.random() < 0.15:
        (etc / "secrets.nix").write_text("{\n" + rng.choice(SECRET_LINES) + "\n}\n")
    if rng.random() < 0.4:
        state = etc / ".anix"
        state.mkdir()
        (state / "config").write_text(rng.choice(["snapshots.push=false\n", "snapshots.push = true\n",
                                                  "other=1\n", "snapshots.push=false"]))
    if rng.random() < 0.5:
        env = {**os.environ, "HOME": str(root / "home")}
        subprocess.run(["git", "-C", str(etc), "-c", "init.defaultBranch=main", "init", "-q"], check=True, env=env)
        subprocess.run(["git", "-C", str(etc), "add", "-A"], check=True, env=env)
        subprocess.run(["git", "-C", str(etc), "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "first",
                        "--allow-empty"], check=True, env=env)
        if rng.random() < 0.5:
            (etc / "extra.nix").write_text("{ }\n")
        if rng.random() < 0.5:
            remote = root / "remote.git"
            subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True, env=env)
            # Relative, so each side's copy pushes to its own copy of the remote.
            subprocess.run(["git", "-C", str(etc), "remote", "add", "origin", "../remote.git"], check=True, env=env)
            subprocess.run(["git", "-C", str(etc), "push", "-q", "-u", "origin", "HEAD"], check=True, env=env,
                           capture_output=True)
    profiles = root / "profiles"
    profiles.mkdir()
    for number in rng.sample([1, 2, 3, 10, 11], rng.randint(0, 4)):
        (profiles / f"system-{number}-link").write_text("")
    if rng.random() < 0.3:
        (profiles / "system").write_text("")
    if rng.random() < 0.5:
        os.symlink("/nix/store/abc-nixos-system", root / "current-system")
    if rng.random() < 0.3:
        wallpapers = root / "wallpapers"
        wallpapers.mkdir()
        for name in rng.sample(["a.jpg", "b.png", "c d.jpg"], rng.randint(1, 3)):
            (wallpapers / name).write_text("x")

    if rng.random() < 0.35:
        (fake / "rebuild-fails" if rng.random() < 0.5 else fake / f"rebuild-fails-{rng.choice(['switch', 'dry-build', 'test'])}").write_text("")
        (fake / "rebuild-error").write_text(rng.choice(NIX_ERRORS))
        (fake / "rebuild-code").write_text(str(rng.choice([1, 2, 100])))
    if rng.random() < 0.8:
        (root / "nixos-stable").write_text(rng.choice(["nixos-25.11\n", " nixos-25.05 ", "nixos-unstable", "25.11"]))
    write_plans(root, rng)
    profile_list = rng.choice(PROFILE_LISTS)
    if profile_list is not None:
        (fake / "profile.json").write_text(profile_list if isinstance(profile_list, str) else json.dumps(profile_list))
    if rng.random() < 0.3:
        (fake / "nix-fails").write_text("")
        (fake / "nix-error").write_text(rng.choice(NIX_ERRORS))
    if rng.random() < 0.2:
        (fake / "old-nix").write_text("")


def sandbox_env(root: Path, shell_anix: str, assume_yes: bool, plan_tool: str) -> dict[str, str]:
    path = f"{root / 'bin'}:{os.environ['PATH']}"
    env = {
        "PATH": path,
        "ANIX_ROOT_PATH": path,
        "HOME": str(root / "home"),
        "TMPDIR": str(root / "tmp"),
        "TERM": "dumb",
        "LC_ALL": "C.UTF-8",
        "FAKE_DIR": str(root / "fake"),
        "ANIX_NO_SUDO": "1",
        "ABORA_NO_ABT": "1",
        "ABORA_VERSION": "test",
        "ANIX_VERSION": "9.9.9",
        "ANIX_SYSTEM_CONFIG": str(root / "etc"),
        "ANIX_WALLPAPER_DIR": str(root / "wallpapers"),
        "ANIX_SYSTEM_PROFILE": str(root / "profiles/system"),
        "ANIX_CURRENT_SYSTEM": str(root / "current-system"),
        "ANIX_NIX_BIN": str(root / "bin/nix"),
        "ANIX_ABORA_BACKEND": str(root / "no-backend"),
        "ANIX_NIXOS_STABLE_FILE": str(root / "nixos-stable"),
        # The layer doctor; without this, Abora's own doctor (abora.sh) takes over.
        "ANIX_DOCTOR_LAYER_ONLY": "1",
        "ABORA_ANIX_SHELL": shell_anix,
        "ABORA_PLAN_TOOL_BIN": plan_tool,
        "ANIX_USER_LANGUAGE_DIR": str(root / "user-languages"),
        "ANIX_SYSTEM_LANGUAGE_DIR": str(root / "system-languages"),
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    if assume_yes:
        env["ANIX_ASSUME_YES"] = "1"
    return env


TEMP_NAME = re.compile(r"(anix-[a-z-]+|tmp)\.[A-Za-z0-9]{6,10}")


def normalize(text: str, root: Path) -> str:
    return TEMP_NAME.sub(r"\1.XXXXXX", text.replace(str(root), "<ROOT>"))


def run(program: list[str], args: list[str], env: dict[str, str], root: Path) -> tuple[int, str, str]:
    typed = None
    if args and args[-1].startswith("<stdin>"):
        typed = args[-1][len("<stdin>"):]
        args = args[:-1]
    done = subprocess.run(program + args, env=env, input=typed if typed is not None else "",
                          capture_output=True, text=True, timeout=120)
    return done.returncode, normalize(done.stdout, root), normalize(done.stderr, root)


def final_state(root: Path) -> dict[str, str]:
    state = {}
    for name in ["etc/anix.nix", "etc/.anix/config", "fake/calls", "etc/flake.nix", "etc/flake.lock",
                 "etc/abora/nixos-release"]:
        path = root / name
        state[name] = normalize(path.read_text(), root) if path.exists() else "<missing>"
    log = subprocess.run(["git", "-C", str(root / "etc"), "log", "--format=%s|%an|%ae"],
                         capture_output=True, text=True, env={**os.environ, "HOME": str(root / "home")})
    state["git log"] = log.stdout if log.returncode == 0 else "<no repo>"
    status = subprocess.run(["git", "-C", str(root / "etc"), "status", "--porcelain"],
                            capture_output=True, text=True, env={**os.environ, "HOME": str(root / "home")})
    state["git status"] = status.stdout if status.returncode == 0 else "<no repo>"
    return state


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 64
    rust = str(Path(sys.argv[1]).resolve())
    shell_anix = str(Path(sys.argv[2]).resolve())
    cases = int(sys.argv[3]) if len(sys.argv) > 3 else 200
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else random.randrange(1 << 30)
    rng = random.Random(seed)
    plan_tool = os.environ.get("ABORA_PLAN_TOOL") or str(Path(rust).parent / "abora-plan-tool")
    if not os.access(plan_tool, os.X_OK):
        print(f"No abora-plan-tool at {plan_tool}; set ABORA_PLAN_TOOL to it.")
        return 64
    print(f"{cases} cases, seed {seed}")

    failures = 0
    commands_run = 0
    commands_ok = 0
    for case in range(cases):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp) / "base"
            make_sandbox(base, rng)
            sides = {}
            for side in ("rust", "shell"):
                sides[side] = Path(tmp) / side
                shutil.copytree(base, sides[side], symlinks=True)
            assume_yes = rng.random() < 0.6
            commands = [random_command(rng) for _ in range(rng.randint(1, 4))]
            if (base / "etc/flake.nix").exists():
                # doctor would run the machine's real `nix flake show` on it (see above).
                commands = [["show"] if c[0] == "doctor" else c for c in commands]
            can_push = (base / "remote.git").exists()
            has_anix_file = (base / "etc/anix.nix").exists()
            commands = [[c[0], "<stdin>" + random_menu_input(rng, can_push, has_anix_file)]
                        if c[0] in ("--gui", "gui") else c for c in commands]
            if (base / "etc/flake.nix").exists():
                # The same for the menu's Maintenance > Doctor (7, then 2 or 3).
                commands = [[c[0], c[1].replace("7\n2\n", "7\n5\n").replace("7\n3\n", "7\n5\n")]
                            if c[0] in ("--gui", "gui") else c for c in commands]

            problems = []
            for args in commands:
                commands_run += 1
                rust_args = [a.replace("<ROOT>", str(sides["rust"])) for a in args]
                shell_args = [a.replace("<ROOT>", str(sides["shell"])) for a in args]
                got_rust = run([rust], rust_args, sandbox_env(sides["rust"], shell_anix, assume_yes, plan_tool),
                               sides["rust"])
                got_shell = run(["bash", shell_anix], shell_args,
                                sandbox_env(sides["shell"], shell_anix, assume_yes, plan_tool), sides["shell"])
                commands_ok += got_rust[0] == 0
                if got_rust != got_shell:
                    report = [f"anix {args!r}: exit rust {got_rust[0]}, shell {got_shell[0]}"]
                    for label, ours, theirs in (("stdout", got_rust[1], got_shell[1]),
                                                ("stderr", got_rust[2], got_shell[2])):
                        if ours != theirs:
                            diff = difflib.unified_diff(theirs.splitlines(), ours.splitlines(),
                                                        f"shell {label}", f"rust {label}", lineterm="", n=1)
                            report.extend(repr(line) for line in diff)
                    problems.append("\n".join(report))
                    break
            if not problems:
                rust_state, shell_state = final_state(sides["rust"]), final_state(sides["shell"])
                for name in rust_state:
                    if rust_state[name] != shell_state[name]:
                        problems.append(f"{name} differs\n--- rust\n{rust_state[name]}\n--- shell\n{shell_state[name]}")

            if problems:
                failures += 1
                if failures <= 4:
                    print(f"\nCase {case} (assume_yes={assume_yes}), commands {commands!r}:")
                    for problem in problems:
                        print(problem)

    print(f"\n{cases - failures}/{cases} cases identical "
          f"({commands_run} commands, {commands_ok} of them succeeded)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
