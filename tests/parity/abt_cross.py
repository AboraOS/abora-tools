#!/usr/bin/env python3
"""Cross-version and hostile-input checks for ABT.

    python3 tests/parity/abt_cross.py target/debug/abora-abt path/to/abora-abt.py

While installed systems move from the Python ABT to the Rust one, both can meet the same
state directory (/var/lib/abora/abt): a transaction begun by one may be committed or undone
by the other. These checks run that both ways, plus inputs a real config can contain
(spaces, newlines and non-ASCII in file names, empty directories, symlinks) and requests
that must be refused. Prints [ok]/[fail] lines and exits 1 if any check failed.
"""

from __future__ import annotations

import json
import os
import sys
import tarfile
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import abt_parity as parity  # noqa: E402  (the FakeSystem from the shared behaviour tests)

if len(sys.argv) != 3:
    print(__doc__)
    sys.exit(2)
RUST = [str(Path(sys.argv[1]).resolve())]
PYTHON = [sys.executable, str(Path(sys.argv[2]).resolve())]
CHECKS = []


def check(name):
    def register(function):
        CHECKS.append((name, function))
        return function
    return register


def run(system, command, *args):
    parity.ABT_COMMAND[:] = command
    return system.abt(*args)


def odd_config(config: Path) -> dict[str, str]:
    """Files a real /etc/nixos can hold that are easy to get wrong."""
    files = {
        "with space.nix": "{ a = 1; }\n",
        "ünïcödé.nix": "{ b = 2; }\n",
        "new\nline.nix": "{ c = 3; }\n",
        "deep/er/still/x.nix": "{ d = 4; }\n",
        "-starts-with-dash.nix": "{ e = 5; }\n",
    }
    for name, body in files.items():
        (config / name).parent.mkdir(parents=True, exist_ok=True)
        (config / name).write_text(body)
    (config / "empty-dir").mkdir()
    (config / "link-to-flake.nix").symlink_to("flake.nix")
    return files


def assert_config(config: Path, files: dict[str, str]) -> None:
    for name, body in files.items():
        assert (config / name).read_text() == body, f"{name!r} changed"
    assert (config / "empty-dir").is_dir(), "the empty directory was lost"
    assert os.readlink(config / "link-to-flake.nix") == "flake.nix", "the symlink changed"
    assert (config / "flake.nix").read_text() == "{ original = true; }\n"


for first_name, first, second_name, second in (("Python", PYTHON, "Rust", RUST), ("Rust", RUST, "Python", PYTHON)):

    @check(f"cross: begun by {first_name}, failed commit by {second_name} restores the config")
    def _(first=first, second=second):
        tmp, system = parity.fake_system()
        with tmp:
            files = odd_config(system.config)
            began = run(system, first, "begin", "--name", "cross", "--config", str(system.config))
            tx_id = began.stdout.strip().splitlines()[-1]
            (system.config / "flake.nix").write_text("{ broken = true; }\n")
            (system.config / "added later.nix").write_text("{ }\n")
            done = run(system, second, "commit", tx_id, "--", "false")
            assert began.returncode == 0 and done.returncode == 1, done.stdout
            assert_config(system.config, files)
            assert not (system.config / "added later.nix").exists()
            assert system.transactions()[0]["state"] == "rolled-back"

    @check(f"cross: committed by {first_name}, undone by {second_name}")
    def _(first=first, second=second):
        tmp, system = parity.fake_system()
        with tmp:
            files = odd_config(system.config)
            edit = f'echo "{{ new = true; }}" > "{system.config}/flake.nix"'
            done = run(system, first, "run", "--name", "upgrade", "--config", str(system.config),
                       "--", *system.switch_command(2, edit))
            tx_id = system.transactions()[0]["id"]
            undone = run(system, second, "undo", tx_id)
            assert done.returncode == 0 and undone.returncode == 0, undone.stdout
            assert system.transactions()[0]["state"] == "undone"
            assert system.running() == str(system.generation(1))
            assert_config(system.config, files)

    @check(f"cross: a pending transaction opened by {first_name} is reused by {second_name}")
    def _(first=first, second=second):
        tmp, system = parity.fake_system()
        with tmp:
            a = run(system, first, "pending", "--name", "anix set", "--config", str(system.config))
            b = run(system, second, "pending", "--name", "anix set", "--config", str(system.config))
            assert a.stdout.strip().splitlines()[-1] == b.stdout.strip().splitlines()[-1], (a.stdout, b.stdout)

    @check(f"cross: {second_name} lists and shows what {first_name} wrote")
    def _(first=first, second=second):
        tmp, system = parity.fake_system()
        with tmp:
            run(system, first, "run", "--name", "listed", "--config", str(system.config), "--", *system.switch_command(2))
            tx = system.transactions()[0]
            listed = run(system, second, "list")
            shown = run(system, second, "show", tx["id"])
            assert tx["id"] in listed.stdout and "1 → 2" in listed.stdout, listed.stdout
            assert json.loads(shown.stdout) == tx, "show changed the transaction"


for name, command in (("Rust", RUST), ("Python", PYTHON)):

    @check(f"hostile ({name}): odd file names survive a rollback")
    def _(command=command):
        tmp, system = parity.fake_system()
        with tmp:
            files = odd_config(system.config)
            breakage = (f'rm -rf "{system.config}/deep" "{system.config}/empty-dir"; '
                        f'echo x > "{system.config}/with space.nix"')
            done = run(system, command, "run", "--name", "breaks", "--config", str(system.config),
                       "--verify", "false", "--", *system.switch_command(2, breakage))
            assert done.returncode == 1, done.stdout
            assert_config(system.config, files)

    @check(f"hostile ({name}): the snapshot is root-only and leaves .git out")
    def _(command=command):
        tmp, system = parity.fake_system()
        with tmp:
            run(system, command, "begin", "--name", "x", "--config", str(system.config))
            tx = system.transactions()[0]
            snapshot = system.root / "state" / tx["id"] / "config.tar.gz"
            assert snapshot.stat().st_mode & 0o777 == 0o600, oct(snapshot.stat().st_mode)
            with tarfile.open(snapshot) as archive:
                names = archive.getnames()
            assert not any(n == ".git" or n.startswith(".git/") or n.startswith("./.git") for n in names), names

    @check(f"hostile ({name}): a missing config directory is refused before anything runs")
    def _(command=command):
        tmp, system = parity.fake_system()
        with tmp:
            marker = system.root / "applied"
            done = run(system, command, "run", "--name", "x", "--config", str(system.root / "nope"), "--", "touch", str(marker))
            assert done.returncode == 2 and not marker.exists(), done.stdout
            assert system.transactions()[0]["state"] == "rejected"

    @check(f"hostile ({name}): bad requests exit 2 and change nothing")
    def _(command=command):
        tmp, system = parity.fake_system()
        with tmp:
            for args in (("run", "--name", "x"), ("run", "--", "true"), ("commit", "x", "--", "true"),
                         ("bogus",), ("run", "--wat", "--", "true"), ("show",), ("show", "a", "b"),
                         ("pending", "--name", "x"), ("begin",), ("run", "--name")):
                done = run(system, command, *args)
                assert done.returncode == 2, (args, done.returncode, done.stdout)
            assert system.running() == str(system.generation(1))


def main() -> int:
    failed = False
    for name, function in CHECKS:
        try:
            function()
        except parity.Skip as skip:
            print(f"[ok]   {name} (skipped: {skip})")
        except Exception:
            failed = True
            print(f"[fail] {name}")
            for line in traceback.format_exc().rstrip().splitlines():
                print(f"              {line}")
        else:
            print(f"[ok]   {name}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
