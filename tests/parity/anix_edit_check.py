#!/usr/bin/env python3
"""Check abora-anix-edit against what Nix itself reads, and against the old Shell edits.

    python3 tests/parity/anix_edit_check.py target/debug/abora-anix-edit [cases] [seed]

Generates anix.nix files (one-line and multi-line lists, comments, other package
lists, dotted names, no list at all) and runs `package add` or `package remove` on
each, with both abora-anix-edit and the old sed edits (old_anix_package.sh).
Then `nix-instantiate` evaluates every result, and each is checked against what
should have happened:

  - anix.packages holds exactly the expected packages, in order
  - every other setting evaluates to the same value as before
  - every comment and every line outside the package list is unchanged

abora-anix-edit must pass every case. The old edits are only counted: the report
shows how often they did the wrong thing. Needs nix-instantiate on PATH.
"""

from __future__ import annotations

import json
import random
import re
import subprocess
import sys
import tempfile
from pathlib import Path

if len(sys.argv) < 2:
    print(__doc__)
    sys.exit(2)
NEW = sys.argv[1]
OLD = str(Path(__file__).with_name("old_anix_package.sh"))
CASES = int(sys.argv[2]) if len(sys.argv) > 2 else 400
SEED = int(sys.argv[3]) if len(sys.argv) > 3 else 2027

NAMES = ["git", "vim", "gcc", "gc", "g", "firefox", "curl", "htop", "neovim", "vim-full", "python3",
         "kdePackages.kate", "kdePackages.dolphin", "nerd-fonts.fira-code", "gnome-tweaks", "obs-studio"]
OTHER = ["git", "curl", "wget", "vim"]


def nix_list(items: list[str], rng: random.Random, indent: str) -> str:
    """The list as someone might have written it."""
    style = rng.choice(["one-line", "one-line", "tight", "multi", "multi-comments"])
    if style == "one-line":
        return "[ " + " ".join(items) + (" " if items else "") + "]"
    if style == "tight":
        return "[" + " ".join(items) + "]"
    lines = ["["]
    for item in items:
        comment = rng.choice(["", "", " # needed for work"]) if style == "multi-comments" else ""
        lines.append(f"{indent}  {item}{comment}")
    lines.append(f"{indent}]")
    return "\n".join(lines)


def make_file(rng: random.Random) -> tuple[str, list[str] | None]:
    items = rng.sample(NAMES, rng.randint(0, 5))
    has_list = rng.random() < 0.9
    body = [
        "  ## ANIX settings. Command: anix package add git",
        "  anix.enable = true;",
        '  anix.hostname = "abora";',
    ]
    if rng.random() < 0.5:
        body.append("  # remember: git and vim are installed below")
    if rng.random() < 0.5:
        others = " ".join(rng.sample(OTHER, rng.randint(1, 3)))
        body.append(f"  environment.systemPackages = with pkgs; [ {others} ];")
    if has_list:
        body.append("  anix.packages = with pkgs; " + nix_list(items, rng, "  ") + ";")
    if rng.random() < 0.5:
        body.append("  anix.fonts = with pkgs; [ noto-fonts   ];")
    body.append("  anix.services.openssh = false;")
    rng.shuffle(body)
    text = "{ pkgs, ... }:\n{\n" + "\n".join(body) + "\n}\n"
    return text, (items if has_list else None)


LIST_RE = re.compile(r"anix\.packages = with pkgs; \[[^\]]*\];")


def outside_list(text: str) -> str:
    """The file with the anix.packages statement taken out."""
    return LIST_RE.sub("<list>", text)


def evaluate(paths: list[Path]) -> list[object]:
    """What Nix reads from each file: every setting, as JSON (None if it fails to evaluate)."""
    names = sorted(set(NAMES + OTHER + ["noto-fonts"]))
    attrs = {}
    for name in names:
        node = attrs
        parts = name.split(".")
        for part in parts[:-1]:
            node = node.setdefault(part, {})
        node[parts[-1]] = name
    def to_nix(value) -> str:
        if isinstance(value, str):
            return json.dumps(value)
        return "{ " + " ".join(f'"{k}" = {to_nix(v)};' for k, v in value.items()) + " }"
    pkgs = to_nix(attrs)
    results = []
    for path in paths:
        expr = f"(import {path} {{ pkgs = {pkgs}; }})"
        done = subprocess.run(["nix-instantiate", "--eval", "--strict", "--json", "--expr", expr],
                              capture_output=True, text=True)
        results.append(json.loads(done.stdout) if done.returncode == 0 else None)
    return results


def main() -> int:
    rng = random.Random(SEED)
    work = Path(tempfile.mkdtemp(prefix="anix-edit-check-"))
    cases = []
    for index in range(CASES):
        text, items = make_file(rng)
        action = rng.choice(["add", "remove"])
        pool = (items or []) + NAMES
        name = rng.choice(pool)
        if items is None:
            expected = [name] if action == "add" else None
        elif action == "add":
            expected = items if name in items else items + [name]
        else:
            expected = [item for item in items if item != name]
        original = work / f"{index}-original.nix"
        original.write_text(text)
        results = {}
        for tool in ("new", "old"):
            path = work / f"{index}-{tool}.nix"
            path.write_text(text)
            command = [NEW, "package", action, str(path), name] if tool == "new" else [OLD, action, str(path), name]
            done = subprocess.run(command, capture_output=True, text=True)
            results[tool] = (path, done.returncode, done.stderr.strip())
        cases.append((index, action, name, text, expected, original, results))

    print(f"Evaluating {len(cases) * 3} files with nix-instantiate...")
    paths = []
    for case in cases:
        paths += [case[5], case[6]["new"][0], case[6]["old"][0]]
    values = evaluate(paths)

    failures = {"new": [], "old": []}
    for number, case in enumerate(cases):
        index, action, name, text, expected, original, results = case
        before, new_value, old_value = values[number * 3: number * 3 + 3]
        for tool, value in (("new", new_value), ("old", old_value)):
            path, code, stderr = results[tool]
            after = path.read_text()
            problems = []
            if value is None:
                problems.append("result does not evaluate")
            else:
                anix = dict(value.get("anix", {}))
                got = anix.pop("packages", None)
                if got != expected:
                    problems.append(f"anix.packages is {got}, expected {expected}")
                before_rest = {k: v for k, v in before.items()}
                before_anix = dict(before_rest.pop("anix", {}))
                before_anix.pop("packages", None)
                rest = {k: v for k, v in value.items() if k != "anix"}
                if rest != before_rest or anix != before_anix:
                    problems.append("another setting changed")
            if outside_list(after).replace("\n  <list>", "") != outside_list(text).replace("\n  <list>", "") \
                    and LIST_RE.search(text) and LIST_RE.search(after):
                problems.append("text outside the list changed")
            if tool == "new" and code not in (0, 3):
                problems.append(f"exit {code}: {stderr}")
            if problems:
                failures[tool].append((index, action, name, problems))

    print(f"[{'ok' if not failures['new'] else 'fail'}]   abora-anix-edit: "
          f"{len(cases) - len(failures['new'])} of {len(cases)} cases right")
    for index, action, name, problems in failures["new"][:10]:
        print(f"         case {index}: {action} {name}: {'; '.join(problems)}  ({work}/{index}-new.nix)")
    print(f"[info] old sed edits: {len(cases) - len(failures['old'])} of {len(cases)} cases right")
    kinds: dict[str, int] = {}
    for _, action, _, problems in failures["old"]:
        for problem in problems:
            key = f"{action}: " + re.sub(r" is .*", " wrong", problem)
            kinds[key] = kinds.get(key, 0) + 1
    for key, count in sorted(kinds.items(), key=lambda kv: -kv[1]):
        print(f"         {count:4}  {key}")
    return 1 if failures["new"] else 0


if __name__ == "__main__":
    sys.exit(main())
