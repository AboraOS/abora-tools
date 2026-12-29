#!/usr/bin/env python3
"""Differential test: the Rust abora-update-core against the Vanta original.

    python3 tests/parity/update_core_diff.py target/debug/abora-update-core <vanta abora-update-core> [cases] [seed]

Runs both on the same arguments (the hand-picked cases below, then generated ones:
odd versions, huge numbers, non-ASCII tags, malformed and repeated flags) and
requires the same stdout, stderr and exit status for every one. Prints the first
differences and exits 1 if there are any.
"""

from __future__ import annotations

import random
import subprocess
import sys

if len(sys.argv) < 3:
    print(__doc__)
    sys.exit(2)
RUST, VANTA = sys.argv[1], sys.argv[2]
CASES = int(sys.argv[3]) if len(sys.argv) > 3 else 3000
SEED = int(sys.argv[4]) if len(sys.argv) > 4 else 2027

CHANNELS = ["stable", "", "edge", "unstable", "demo", "dev", "pre-alpha", "prealpha", "bogus", "Stable", "STABLE", "é"]
VERSIONS = ["4.0", "3.14", "4.2.5", "4.10", "4.9", "5", "5.0.0", "0", "", "4.0.", ".4", "4..0", "v4.0", "test-prealpha",
            "2147483647", "2147483648", "99999999999", "4.2147483648", "4.0-rc1", "4_0", "é4.0", "4.0 ", "a.b", "4.x"]
TAGS = ["v4.0", "v3.14", "v2.5.0", "v4.2.5", "v4.10", "v4.9", "v5.0", "v4.0-EVEREST-ALPHA", "v4.1-DEMO2", "v4.1-rc1",
        "v3.14-DEMO", "edge", "stable", "4.0", "v", "vv4.0", "v4.0.", "v.4", "v4..0", "v2147483648", "v99999999999",
        "v4.0-Pre", "v4.0-Dev3", "4.0-demo", "v4.0é-rc1", "vé4.0", "v4.0-ünïcode", "v10", "v4.0.0.0.1", "release-4.0"]
ALPHABET = "0123456789....vvv--abcdemoprlhADEMORCPx_é"


def random_tag(rng: random.Random) -> str:
    if rng.random() < 0.6:
        return rng.choice(TAGS)
    return "".join(rng.choice(ALPHABET) for _ in range(rng.randint(1, 12)))


def random_version(rng: random.Random) -> str:
    if rng.random() < 0.8:
        return rng.choice(VERSIONS)
    return "".join(rng.choice("0123456789.") for _ in range(rng.randint(1, 8)))


def random_args(rng: random.Random) -> list[str]:
    command = rng.choices(["resolve-ref", "guard-downgrade", "bogus", ""], weights=[70, 25, 3, 2])[0]
    args = [command] if command else []
    pairs: list[list[str]] = []
    if command == "resolve-ref" or rng.random() < 0.1:
        if rng.random() < 0.95:
            pairs.append(["--channel", rng.choice(CHANNELS)])
        if rng.random() < 0.95:
            pairs.append(["--current-version", random_version(rng)])
        if rng.random() < 0.85:
            separator = rng.choice([" ", " ", "\t", "\n", "  "])
            pairs.append(["--tags", separator.join(random_tag(rng) for _ in range(rng.randint(0, 6)))])
        for switch in ("--edge-exists", "--fallback-mode"):
            if rng.random() < 0.3:
                pairs.append([switch])
        if rng.random() < 0.3:
            pairs.append(["--fallback-ref", random_tag(rng)])
        if rng.random() < 0.2:
            pairs.append(["--pre-alpha-ref", random_tag(rng)])
    else:
        if rng.random() < 0.95:
            pairs.append(["--current-version", random_version(rng)])
        if rng.random() < 0.95:
            pairs.append(["--selected-ref", random_tag(rng)])
        if rng.random() < 0.3:
            pairs.append(["--allow-downgrade"])
    # Hostile extras: unknown flags, repeats, stray words, a missing value at the end.
    if rng.random() < 0.1:
        pairs.append(["--unknown", "x"])
    if rng.random() < 0.1 and pairs:
        pairs.append(list(rng.choice(pairs)))
    rng.shuffle(pairs)
    for pair in pairs:
        args.extend(pair)
    if rng.random() < 0.04:
        args.insert(rng.randint(1, len(args)) if args else 0, "stray")
    if rng.random() < 0.04:
        args.append(rng.choice(["--channel", "--tags", "--selected-ref"]))
    return args


FIXED = [
    [], ["bogus"], ["resolve-ref"], ["guard-downgrade"],
    ["resolve-ref", "--channel"], ["resolve-ref", "--channel", "stable"],
    ["resolve-ref", "--channel", "stable", "--current-version", "3.14", "--tags", "v2.5.0 v3.14"],
    ["resolve-ref", "--channel", "stable", "--current-version", "4.0", "--edge-exists"],
    ["resolve-ref", "--channel", "stable", "--current-version", "4.0"],
    ["resolve-ref", "--channel", "stable", "--current-version", "4.0", "--tags", "--edge-exists"],
    ["resolve-ref", "--fallback-mode", "x", "--channel", "stable", "--current-version", "4.0"],
    ["resolve-ref", "--channel", "stable", "--current-version", "é4.0", "--tags", "v4.0"],
    ["resolve-ref", "--channel", "stable", "--current-version", "4.0", "--tags", "vé4.0 v4.0é-rc1 v4.0-DEMO"],
    ["guard-downgrade", "--current-version", "4.0", "--selected-ref", "v3.14"],
    ["guard-downgrade", "--current-version", "4.0", "--selected-ref", "v3.14", "--allow-downgrade"],
    ["guard-downgrade", "--current-version", "4.0", "--selected-ref", "edge"],
    ["guard-downgrade", "--selected-ref", "v4.0"],
]


def run(binary: str, args: list[str]) -> tuple[int, str, str]:
    done = subprocess.run([binary, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
    return done.returncode, done.stdout.decode("utf-8", "replace"), done.stderr.decode("utf-8", "replace")


def main() -> int:
    rng = random.Random(SEED)
    cases = FIXED + [random_args(rng) for _ in range(CASES)]
    differences = []
    codes: dict[int, int] = {}
    for args in cases:
        rust, vanta = run(RUST, args), run(VANTA, args)
        codes[vanta[0]] = codes.get(vanta[0], 0) + 1
        if rust != vanta:
            differences.append((args, rust, vanta))
    summary = ", ".join(f"exit {code}: {count}" for code, count in sorted(codes.items()))
    if differences:
        print(f"[fail] {len(differences)} of {len(cases)} cases differ ({summary})")
        for args, rust, vanta in differences[:10]:
            print(f"  args:  {args!r}\n  rust:  {rust!r}\n  vanta: {vanta!r}")
        return 1
    print(f"[ok]   {len(cases)} cases give the same stdout, stderr and exit status ({summary})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
