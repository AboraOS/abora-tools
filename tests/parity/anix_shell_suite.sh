#!/usr/bin/env bash
# Run the Shell anix's own behaviour tests (scripts/core/tests/anix.test.sh in
# the main Abora repo) against the Rust anix.
#
# In a copy of the Abora repo, scripts/anix.sh (normally a symlink to
# core/anix.sh) becomes a wrapper that runs the Rust anix, with
# ABORA_ANIX_SHELL pointing at core/anix.sh for commands not ported yet.
# Every test that runs `scripts/anix.sh ...` then tests the Rust version.
#
# Usage: anix_shell_suite.sh <rust anix> <Abora-OS checkout> [test file...]
# Default test files: scripts/core/tests/anix.test.sh and abora.test.sh
set -euo pipefail

rust_anix="$(realpath "$1")"
abora_os="$(realpath "$2")"
shift 2
tests=("$@")
[[ ${#tests[@]} -gt 0 ]] || tests=(scripts/core/tests/anix.test.sh scripts/core/tests/abora.test.sh)

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cp -a "$abora_os/." "$work/repo"
cp -a "$abora_os/." "$work/plain"
cd "$work/repo"

rm -f scripts/anix.sh
cat > scripts/anix.sh <<EOF
#!/usr/bin/env bash
export ABORA_ANIX_SHELL="$work/repo/scripts/core/anix.sh"
exec "$rust_anix" "\$@"
EOF
chmod +x scripts/anix.sh

# Checks the Rust anix fails on purpose, each with its reason. Any other
# failure fails this script, and so does one of these starting to pass (then
# it no longer belongs here).
expected_failures=(
    # Reads scripts/anix.sh's source text (now this wrapper), not what anix does.
    "runtime: ANIX terminal menus survive a failing action and return to the menu"
    # The Rust anix reads anix.nix the way Nix does, so it edits a list over
    # several lines instead of refusing it.
    "runtime: anix package add refuses a multi-line list instead of claiming success"
    # The Rust anix replaces a computed value (lib.mkDefault "UTC") with the
    # one asked for, instead of refusing.
    "runtime: anix set reports an edit it couldn't make instead of claiming success"
)

status=0
for test_file in "${tests[@]}"; do
    echo "== $test_file (Rust anix)"
    output="$(bash "$test_file" 2>&1)" || true
    printf '%s\n' "$output"
    while IFS= read -r line; do
        name="${line#\[fail\] }"
        known=0
        for expected in "${expected_failures[@]}"; do
            [[ "$name" == "$expected" ]] && known=1
        done
        if [[ $known -eq 0 ]]; then
            echo "UNEXPECTED FAILURE: $name"
            status=1
        fi
    done < <(grep '^\[fail\] ' <<<"$output")

    # The same checks must have run as with the Shell anix: a test file that
    # stopped halfway would otherwise just have fewer failures.
    plain_output="$(cd "$work/plain" && bash "$test_file" 2>&1)" || true
    names() { grep -E '^\[(ok|fail)\] ' | sed -E 's/^\[(ok|fail)\] +//' | sort; }
    if ! diff <(names <<<"$plain_output") <(names <<<"$output") >/dev/null; then
        echo "DIFFERENT CHECKS RAN than with the Shell anix:"
        diff <(names <<<"$plain_output") <(names <<<"$output") || true
        status=1
    fi

    if [[ "$test_file" == scripts/core/tests/anix.test.sh ]]; then
        for expected in "${expected_failures[@]}"; do
            if ! grep -qxF "[fail] $expected" <<<"$output"; then
                echo "EXPECTED FAILURE NOW PASSES (remove it from the list): $expected"
                status=1
            fi
        done
    fi
done
if [[ $status -eq 0 ]]; then
    echo "Same checks as the Shell anix; all pass except the ${#expected_failures[@]} expected ones"
fi
exit "$status"
