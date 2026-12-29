"""Translate anix.sh's usage() and do_learn() into crates/anix/src/help.rs.

Usage: python3 tools/anix_help_gen.py <Abora-OS>/scripts/core/anix.sh crates/anix/src/help.rs && cargo fmt
"""
import re, shlex, sys

src = open(sys.argv[1]).read()

def body(name):
    start = src.index(f"\n{name}() {{\n") + 1
    end = src.index("\n}\n", start)
    return src[start:end].split("\n")[1:]

COLORS = {"$ABORA_WHITE": "WHITE", "$ABORA_NC": "NC", "$ABORA_CYAN": "CYAN", "$ABORA_BLUE": "BLUE",
          "$ABORA_DIM": "DIM", "$ABORA_YELLOW": "YELLOW", "$ABORA_GREEN": "GREEN", "$ABORA_ACCENT": "ACCENT"}
VARS = {"anix_version": "config.version", "config_dir": "config.dir_text()",
        "flake_config_name": "config.flake_config_name", "anix_file": "config.anix_file_text()"}

def rust_str(text):
    """A Rust string literal for text."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'

def text_expr(word):
    """A shell word with ${var}s -> (format string piece, args)."""
    pieces, args = [], []
    pos = 0
    for m in re.finditer(r"\$\{([a-z_]+)\}|\$([a-z_]+)", word):
        pieces.append(word[pos:m.start()].replace("{", "{{").replace("}", "}}"))
        name = m.group(1) or m.group(2)
        if name not in VARS:
            raise SystemExit(f"unknown variable {name} in {word!r}")
        pieces.append("{}")
        args.append(VARS[name])
        pos = m.end()
    pieces.append(word[pos:].replace("{", "{{").replace("}", "}}"))
    if "$" in word.replace("${", "").replace("$", "", 0) and not args and "$" in word:
        raise SystemExit(f"unhandled $ in {word!r}")
    return "".join(pieces), args

def call_text(word):
    fmt, args = text_expr(word)
    if not args:
        return rust_str(word)
    return "&format!(" + rust_str(fmt).replace("\\\\", "\\") + "".join(", " + a for a in args) + ")"

def printf(words):
    fmt, values = words[0], words[1:]
    out, args = [], []
    i = 0
    while i < len(fmt):
        c = fmt[i]
        if c == "\\" and i + 1 < len(fmt):
            nxt = fmt[i + 1]
            out.append({"n": "\n", "\\": "\\", "t": "\t"}[nxt])
            i += 2
            continue
        if c == "%":
            m = re.match(r"%(-?\d*)([bs%])", fmt[i:])
            spec, kind = m.group(1), m.group(2)
            i += len(m.group(0))
            if kind == "%":
                out.append("%")
                continue
            value = values.pop(0)
            if value in COLORS:
                out.append("{" + COLORS[value] + "}")
                continue
            piece, extra = text_expr(value)
            if spec:
                width = int(spec)
                assert width < 0 and not extra, value
                out.append(value.ljust(-width).replace("{", "{{").replace("}", "}}"))
            else:
                out.append(piece)
                args.extend(extra)
            continue
        out.append(c.replace("{", "{{").replace("}", "}}"))
        i += 1
    assert not values, values
    text = "".join(out)
    macro = "print!"
    if text.endswith("\n"):
        macro, text = "println!", text[:-1]
    if macro == "println!" and not text and not args:
        return "    println!();"
    return f"    {macro}(" + rust_str(text) + "".join(", " + a for a in args) + ");"

def translate(lines):
    rust = []
    for raw in lines:
        line = raw.strip()
        if not line:
            continue
        if line == "if abora_backend >/dev/null; then":
            rust.append("    if crate::abora_backend_exists() {")
            continue
        if line == "fi":
            rust.append("    }")
            continue
        words = shlex.split(line)
        cmd, rest = words[0], words[1:]
        if cmd == "abora_banner":
            rust.append(f"    ui::banner({call_text(rest[0])}, {call_text(rest[1])});")
        elif cmd == "abora_dim_line":
            rust.append(f"    ui::dim_line({call_text(rest[0])});")
        elif cmd == "abora_card_start":
            rust.append(f"    ui::card_start({call_text(rest[0])});")
        elif cmd == "abora_card_end":
            rust.append("    ui::card_end();")
        elif cmd == "printf":
            rust.append(printf(rest))
        else:
            raise SystemExit(f"unknown line: {line}")
    return rust

out = ['''//! `anix help` and `anix learn`: their text, translated line for line from
//! anix.sh's usage() and do_learn() by a script, so nothing was retyped.

@@IMPORTS@@

use crate::config::Config;
''']
for name, fn in (("usage", "help"), ("do_learn", "learn")):
    lines = translate(body(name))
    param = "config: &Config" if any("config." in l for l in lines) else ""
    out.append(f"pub fn {fn}({param}) {{")
    out.extend(lines)
    out.append("}\n")
code = "\n".join(out)
used = sorted({c for c in COLORS.values() if "{" + c + "}" in code})
code = code.replace("@@IMPORTS@@", "use abora_core::ui::{self, " + ", ".join(used) + "};")
open(sys.argv[2], "w").write(code)
print("ok")
