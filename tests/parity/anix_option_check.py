#!/usr/bin/env python3
"""Check `abora-anix-edit option set` against what Nix itself reads.

    python3 tests/parity/anix_option_check.py target/debug/abora-anix-edit [cases] [seed]

Generates anix.nix files shaped like the ones anix writes (settings, comments,
a package list, a computed value or a nested attribute set now and then) and
sets a random setting to a random value: hostile strings (quotes, backslashes,
"${", line breaks, sed characters, non-ASCII), bools and numbers, new settings
and existing ones. Then nix-instantiate evaluates every file before and after,
and each result is checked:

  - the setting now holds exactly the value given
  - every other setting evaluates to the same value as before
  - every comment line is still there
  - `option get` prints the value back

Refusals are allowed only where they're expected (a setting that is part of a
group) and must leave the file untouched. Needs nix-instantiate on PATH.
"""

from __future__ import annotations

import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

if len(sys.argv) < 2:
    print(__doc__)
    sys.exit(2)
TOOL = sys.argv[1]
CASES = int(sys.argv[2]) if len(sys.argv) > 2 else 300
SEED = int(sys.argv[3]) if len(sys.argv) > 3 else 2027

KEYS = ["hostname", "timezone", "keyboard.xkb", "keyboard.console", "desktop", "shell",
        "gaming.enable", "gaming.steam", "services.openssh", "garbageCollect.dates", "newThing"]
HOSTILE = ['abora', 'my box', 'Europe/Paris', 'us,de', 'a"b', 'back\\slash', 'x${builtins.abort "no"}', '$ {',
           'line\nbreak', 'weekly\ne touch /tmp/PWNED #', 'us&de', 'us@x', 'a|b', 'é ü 漢', '"; anix.x = 1; #',
           "''", '\t', '', '$${x}', 'end\\']


def nix_value(rng: random.Random) -> tuple[str, object]:
    """A value as the file states it, and what Nix should read for it."""
    kind = rng.choice(["str", "str", "bool", "int"])
    if kind == "bool":
        value = rng.choice([True, False])
        return ("true" if value else "false"), value
    if kind == "int":
        value = rng.randint(-5, 500)
        return str(value), value
    value = rng.choice(["abora", "UTC", "gnome", "zsh", "us"])
    return json.dumps(value), value


def make_file(rng: random.Random) -> tuple[str, set[str]]:
    keys = rng.sample(KEYS, rng.randint(2, len(KEYS) - 1))
    lines, comments, refused = [], [], set()
    for key in keys:
        if rng.random() < 0.4:
            comment = f"  ## Setting {key}. Command: anix set {key} <value>"
            lines.append(comment)
            comments.append(comment)
        source, _ = nix_value(rng)
        style = rng.random()
        if style < 0.08:
            source = f"lib.mkDefault {source}" if source.startswith('"') else source
        elif style < 0.12:
            # Its own ";" must not end the value: it is read whole and replaced like any other.
            source = f"let v = {source}; in v"
        trailing = rng.choice(["", "", " # note"])
        lines.append(f"  anix.{key} = {source};{trailing}")
    if rng.random() < 0.3:
        lines.append("  anix.packages = with pkgs; [ git vim ];")
    if rng.random() < 0.2:
        lines.append("  services.foo = { anix.hostname = \"inner\"; enable = true; };")
    rng.shuffle(lines)
    header = "{ pkgs, lib, ... }:" if rng.random() < 0.5 else "{ pkgs, ... }:\nlet lib = { mkDefault = x: x; }; in"
    return header + "\n{\n" + "\n".join(lines) + "\n}\n", refused


EVAL = """let
  f = import {path};
  lib = {{ mkDefault = x: x; }};
in (if (builtins.functionArgs f) ? lib then f {{ pkgs = {{ git = "git"; vim = "vim"; }}; inherit lib; }}
    else f {{ pkgs = {{ git = "git"; vim = "vim"; }}; }})"""


def evaluate(path: Path) -> object:
    done = subprocess.run(["nix-instantiate", "--eval", "--strict", "--json", "--expr", EVAL.format(path=path)],
                          capture_output=True, text=True)
    return json.loads(done.stdout) if done.returncode == 0 else None


def lookup(tree: object, key: str) -> object:
    node = tree.get("anix", {}) if isinstance(tree, dict) else {}
    for part in key.split("."):
        if not isinstance(node, dict) or part not in node:
            return "<unset>"
        node = node[part]
    return node


def without(tree: dict, key: str) -> dict:
    tree = json.loads(json.dumps(tree))
    node = tree.get("anix", {})
    parts = key.split(".")
    for part in parts[:-1]:
        node = node.get(part, {})
    node.pop(parts[-1], None)
    # Drop groups left empty by the removal, so "added" and "absent" compare equal.
    def prune(n):
        if isinstance(n, dict):
            for k in list(n):
                prune(n[k])
                if n[k] == {}:
                    del n[k]
    prune(tree)
    return tree


def main() -> int:
    rng = random.Random(SEED)
    work = Path(tempfile.mkdtemp(prefix="anix-option-check-"))
    failures, refused_ok, changed = [], 0, 0
    for index in range(CASES):
        text, refusable = make_file(rng)
        key = rng.choice(KEYS)
        kind = rng.choice(["string", "string", "string", "bool", "int"])
        value: object
        if kind == "string":
            value = rng.choice(HOSTILE)
            arg = value
        elif kind == "bool":
            value = rng.choice([True, False])
            arg = "true" if value else "false"
        else:
            value = rng.randint(-1000, 100000)
            arg = str(value)
        path = work / f"{index}.nix"
        path.write_text(text)
        before = evaluate(path)
        if before is None:
            failures.append((index, "generated file doesn't evaluate (test bug)"))
            continue
        done = subprocess.run([TOOL, "option", "set", str(path), key, kind, arg], capture_output=True, text=True)
        after_text = path.read_text()
        if done.returncode == 2:
            if key in refusable and after_text == text:
                refused_ok += 1
            else:
                failures.append((index, f"refused unexpectedly: {done.stderr.strip()}"))
            continue
        if done.returncode not in (0, 3):
            failures.append((index, f"exit {done.returncode}: {done.stderr.strip()}"))
            continue
        changed += done.returncode == 0
        after = evaluate(path)
        problems = []
        if after is None:
            problems.append("result does not evaluate")
        else:
            if lookup(after, key) != value:
                problems.append(f"anix.{key} is {lookup(after, key)!r}, expected {value!r}")
            if without(after, key) != without(before, key):
                problems.append("another setting changed")
        for line in text.splitlines():
            if line.strip().startswith("##") and line not in after_text:
                problems.append(f"comment lost: {line.strip()}")
        got = subprocess.run([TOOL, "option", "get", str(path), key], capture_output=True, text=True)
        shown = got.stdout[:-1] if got.stdout.endswith("\n") else got.stdout
        expected_shown = value if isinstance(value, str) else json.dumps(value)
        if got.returncode != 0 or shown != expected_shown:
            problems.append(f"option get printed {shown!r} (exit {got.returncode})")
        if problems:
            failures.append((index, "; ".join(problems)))

    status = "ok" if not failures else "fail"
    print(f"[{status}]   option set: {CASES - len(failures)} of {CASES} cases right "
          f"({changed} changed, {refused_ok} refused as expected)")
    for index, problem in failures[:10]:
        print(f"         case {index}: {problem}  ({work}/{index}.nix)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
