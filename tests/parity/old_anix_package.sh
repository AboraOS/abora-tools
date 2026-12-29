#!/usr/bin/env bash
# The package add/remove edits of `anix package` from Abora-OS scripts/core/anix.sh
# (edge d32909b), copied verbatim except that run_as_root and the UI are gone.
# Used only to compare against abora-anix-edit.
#   old_anix_package.sh <add|remove> <file> <pkg>
set -euo pipefail
action="$1" file="$2" pkg="$3"
[[ "$pkg" =~ ^[A-Za-z0-9._+-]+$ ]] || { echo "Invalid package name: ${pkg}" >&2; exit 1; }
case "$action" in
    add)
        if grep -Eq "anix\\.packages = with pkgs; \\[([^]]*[[:space:]])?${pkg}([[:space:]]|\\])" "$file"; then
            echo "already"; exit 0
        elif grep -Eq "^[[:space:]]*anix\\.packages[[:space:]]*=[[:space:]]*with pkgs; \\[" "$file"; then
            sed -i -E "s|^([[:space:]]*anix\\.packages[[:space:]]*=[[:space:]]*with pkgs; \\[)(.*)(\\];)|\\1\\2 ${pkg} \\3|" "$file"
        else
            # write_anix_raw_option "packages" "with pkgs; [ ${pkg} ]"
            sed -i -E "/^[[:space:]]*}$/i\\  anix.packages = with pkgs; [ ${pkg} ];" "$file"
        fi
        echo "added" ;;
    remove)
        sed -i -E "s@([[:space:][])${pkg}([[:space:]]|\])@\1\2@g; s@[[:space:]]+\]@ \]@g" "$file"
        echo "removed if present" ;;
esac
