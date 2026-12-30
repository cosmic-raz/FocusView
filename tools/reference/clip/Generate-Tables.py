"""Regenerate deterministic reference facts after reviewing the .NET license/notices.

Usage: python Generate-Tables.py dotnet-tables.json WebUtility.cs output-directory
The probe must run the pinned C# source on .NET 8.0.30. No models/media are read.
"""
from pathlib import Path
import hashlib
import json
import re
import sys

tables = json.loads(Path(sys.argv[1]).read_text(encoding="utf8"))
source = Path(sys.argv[2]).read_bytes()
assert tables["runtime"] == "8.0.30", "Review a runtime change before regenerating"
assert hashlib.sha256(source).hexdigest() == "2f30647d56e6b3605bdda5ff828766cdabaeeff6983a7a4f2cdfb681096b131f"
output = Path(sys.argv[3])
output.mkdir(parents=True, exist_ok=True)
lines = [
    "// Generated facts from the pinned C# probe on .NET 8.0.30; scalar lowercase",
    "// and UTF-16 BMP category/regex behavior. See tools/reference and THIRD-PARTY-M6.md.",
    "// .NET Foundation and Contributors / Unicode, Inc.; MIT / Unicode data terms.",
    "",
]
for key, name in [("letters", "LETTERS"), ("numbers", "NUMBERS"),
                  ("whitespace", "WHITESPACE"), ("lower", "LOWER"), ("aliases", "ALIASES")]:
    assert len(tables[key]) <= 2000
    lines.append("pub(super) const " + name + ": &[(u32,u32)] = &[")
    for pair in tables[key]:
        lines.append("(" + ",".join("0x" + format(i, "X") for i in pair) + "),")
    lines.append("];" )
(output / "dotnet_tables.rs").write_text("\n".join(lines) + "\n", encoding="utf8")
pairs = re.findall(r'ToUInt64Key\("([A-Za-z0-9]+)"\)\*/\s*(0x[0-9A-Fa-f]+),\s*(0x[0-9A-Fa-f]+)', source.decode("utf8"))
assert len(pairs) == 253
entities = sorted((name, int(lo, 16) + int(hi, 16) * 256) for name, lo, hi in pairs)
header = ("// HTML4 + apos table ported from .NET 8.0.30 WebUtility.cs (MIT).\n"
          "// Copyright (c) .NET Foundation and Contributors. Changes: Rust sorted key/value table.\n"
          "// Complete license: third_party/dotnet-LICENSE.txt.\n"
          "pub(super) const ENTITIES: &[(&str,char)] = &[\n")
(output / "entities.rs").write_text(header + "".join(
    '("' + name + '",\'\\u{' + format(code, "x") + '}\'),\n'
    for name, code in entities) + "];\n", encoding="utf8")
