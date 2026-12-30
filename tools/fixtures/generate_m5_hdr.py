"""Independent stdlib-only PNG 3 / ST.2084 disposable acceptance fixtures.

Run from any directory; generated media and reference bytes stay in artifacts.
Does not overwrite a file whose contents differ from the generated fixture.
"""
from pathlib import Path
import hashlib
import json
import struct
import sys
import zlib

REPO = Path(__file__).resolve().parents[2]
ROOT = Path(sys.argv[1]) if len(sys.argv) > 1 else REPO / "artifacts/m5-hdr-20261023"
ROOT.mkdir(parents=True, exist_ok=True)
MANIFEST = []


def chunk(kind, payload):
    return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))


def pq(nits):
    # BT.2100 inverse EOTF; production Rust uses the forward EOTF independently.
    light = (nits / 10000) ** (2610 / 16384)
    encoded = ((3424 / 4096 + (2413 / 128) * light) / (1 + (2392 / 128) * light)) ** (2523 / 32)
    return round(65535 * encoded)


def save(name, data, **facts):
    path = ROOT / name
    if path.exists() and path.read_bytes() != data:
        raise RuntimeError(f"Refusing to overwrite different bytes: {path}")
    path.write_bytes(data)
    MANIFEST.append(dict(file=name, sha256=hashlib.sha256(data).hexdigest(), bytes=len(data), **facts))


def png(width, height, pixel, *, depth=16, cicp=(9, 16, 0, 1), clli=(10000, 1000), extra=b"", exif=False):
    pack = struct.Struct(">4H" if depth == 16 else ">4B").pack
    raw = b"".join(b"\0" + b"".join(pack(*pixel(x, y)) for x in range(width)) for y in range(height))
    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, depth, 6, 0, 0, 0))
    if cicp is not None:
        out += chunk(b"cICP", bytes(cicp))
    if clli is not None:
        out += chunk(b"cLLI", struct.pack(">II", *(round(v * 10000) for v in clli)))
    if exif:
        out += chunk(b"eXIf", bytes.fromhex("49492a0008000000010012010300010000000600000000000000"))
    return out + extra + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


NITS = [0, 1, 10, 80, 100, 203, 400, 1000, 4000, 10000]
CODES = [pq(v) for v in NITS]


def ramp(x, y):
    code = CODES[x // 64]
    return code, code, code, 65535


save("01-pq-ramp.png", png(640, 180, ramp), nits=NITS, codes=CODES, max_cll=10000)
save("02-pq-no-clli.png", png(640, 180, ramp, clli=None), nits=NITS, codes=CODES)
ALPHAS = [65535, 32768, 16384, 1, 0]


def alpha(x, y):
    return pq(1000), 0, 0, ALPHAS[x // 80]


save("03-pq-alpha.png", png(400, 160, alpha, clli=(1000, 500)), alphas=ALPHAS)
save("04-pq-exif6.png", png(400, 160, alpha, clli=(1000, 500), exif=True), orientation=6)
save("reference-ramp.rgba16le", b"".join(struct.pack("<4H", *ramp(x, y)) for y in range(180) for x in range(640)))
save("reference-alpha.rgba16le", b"".join(struct.pack("<4H", *alpha(x, y)) for y in range(160) for x in range(400)))
save("05-p3-cicp.png", png(240, 150, lambda x, y: (128, 64, 32, 200), depth=8, cicp=(12, 13, 0, 1), clli=None))
save("06-srgb-cicp.png", png(240, 150, lambda x, y: (128, 64, 32, 200), depth=8, cicp=(1, 13, 0, 1), clli=None))
save("07-hlg-refused.png", png(80, 80, lambda x, y: (32768, 32768, 32768, 65535), cicp=(9, 18, 0, 1)))
bad = bytearray(png(1, 1, lambda x, y: (0, 0, 0, 65535)))
bad[45] ^= 1  # cICP CRC, keeping the payload intact.
save("08-bad-cicp-crc.png", bytes(bad))
save("09-unknown-cicp.png", png(1, 1, lambda x, y: (128, 64, 32, 200), depth=8, cicp=(99, 13, 0, 1), clli=None))
save("10-pq-8bit-refused.png", png(1, 1, lambda x, y: (128, 64, 32, 200), depth=8))
save("11-invalid-light.png", png(1, 1, lambda x, y: (0, 0, 0, 65535), clli=(100, 200)))
save("12-pq-full-refinement.png", png(5000, 40, lambda x, y: (pq(203), pq(203), pq(203), 65535), clli=(203, 203)))
save("13-pq-cancel.png", png(2000, 2000, lambda x, y: (pq(203), pq(203), pq(203), 65535), clli=(203, 203)))
save("14-pq-apng-refused.png", png(1, 1, lambda x, y: (0, 0, 0, 65535), extra=chunk(b"acTL", struct.pack(">II", 1, 0))))
save("manifest.json", (json.dumps(MANIFEST, indent=2) + "\n").encode())
print(ROOT)
