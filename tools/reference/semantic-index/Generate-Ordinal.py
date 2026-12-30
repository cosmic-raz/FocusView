"""Emit factual reference ordinal mappings; no .NET SDK source is copied."""
import argparse
import json
from pathlib import Path

p = argparse.ArgumentParser()
p.add_argument("facts", type=Path)
p.add_argument("output", type=Path)
a = p.parse_args()
facts = json.loads(a.facts.read_text(encoding="utf8"))
assert facts["runtime"] == "8.0.30"
pairs = facts["upper"]
assert pairs == sorted(pairs) and len({x for x, _ in pairs}) == len(pairs)
assert facts["exceptions"] == [[383, 83]]
assert all(0 <= x <= 0x10FFFF and 0 <= y <= 0x10FFFF for x, y in pairs)
a.output.write_text(
    "// Generated factual .NET 8.0.30 OrdinalIgnoreCase mappings.\n"
    "// Reproduce with tools/reference/semantic-index; no SDK source is copied.\n"
    "pub const UPPER: &[(u32,u32)] = &[\n"
    + "".join(f"    (0x{x:X},0x{y:X}),\n" for x, y in pairs)
    + "];\n", encoding="utf8")
