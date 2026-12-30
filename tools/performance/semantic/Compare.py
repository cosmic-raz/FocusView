"""Strict matched-core comparison. No media/model access or outlier removal."""
import argparse
import json
import math
from pathlib import Path
import statistics

if not __debug__:
    raise RuntimeError("Run without Python optimization; comparison assertions must be active.")


def compare(root: Path, series: str) -> dict:
    rows = []
    checked = 0
    for count in (50_000, 250_000):
        prefix = f"{series}-" if series else ""
        names = [f"csharp-{count}-{prefix}a1", f"rust-{count}-{prefix}b1",
                 f"rust-{count}-{prefix}b2", f"csharp-{count}-{prefix}a2"]
        docs = [json.loads((root / f"{name}.json").read_text(encoding="utf-8-sig"))
                for name in names]
        for doc, name in zip(docs, names):
            assert doc["count"] == count, name
            assert doc["engine"] == ("rust" if name.startswith("rust") else "original-csharp"), name
            assert len(doc["cases"]) == 3, name
            assert doc["input_sha256"] == docs[0]["input_sha256"], name
            assert doc["input_sha256"] == {
                50_000: "AA89FE39AEDFB42A1FD2CE95FDDCC37AD8A2029E35B8E8C884CFC3DC704EFFC8",
                250_000: "F4405AB7901C8B031109579B26EAFE57D4825E9645B6C1618CBBCF7FF89B2266",
            }[count], name
            if name.startswith("csharp"):
                assert doc["runtime"] == "8.0.30", name
        for case, spec in enumerate(((100, False), (500, False), (500, True))):
            expected = docs[0]["cases"][case]["hits"]
            assert len(expected) == spec[0]
            for doc, name in zip(docs, names):
                value = doc["cases"][case]
                assert (value["k"], value["filtered"]) == spec, name
                assert value["hits"] == expected, f"rank/path/score-bit mismatch: {name}"
                assert len(value["ms"]) == len(value["allocations"]) == 15, name
                assert all(isinstance(n, (float, int)) and math.isfinite(n) and n > 0
                           for n in value["ms"]), name
                assert all(isinstance(n, int) and n >= 0 for n in value["allocations"]), name
                checked += len(expected)
            row = {"count": count, "k": spec[0], "filtered": spec[1],
                   "input_sha256": docs[0]["input_sha256"]}
            for engine, indices in (("csharp", (0, 3)), ("rust", (1, 2))):
                samples = [n for i in indices for n in docs[i]["cases"][case]["ms"]]
                allocations = [n for i in indices for n in docs[i]["cases"][case]["allocations"]]
                row[engine] = {"samples": len(samples), "median_ms": statistics.median(samples),
                               "p95_ms": sorted(samples)[math.ceil(.95 * len(samples)) - 1],
                               "allocation_min": min(allocations), "allocation_max": max(allocations)}
            # Original SemanticIndexTests' finite 50k/top-100 allocation budget.
            if count == 50_000 and spec == (100, False):
                assert row["rust"]["allocation_max"] <= 250_000, "search allocation budget exceeded"
            rows.append(row)
    return {"scope": "pure semantic core; excludes media/models/catalog/rendering and memory residency",
            "all_inputs_rank_paths_score_bits_equal": True,
            "rank_records_checked": checked, "outliers_removed": 0, "results": rows}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--series", default="")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    result = compare(args.directory, args.series)
    with args.output.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(result, stream, indent=2)
        stream.write("\n")
    print(json.dumps(result, indent=2))
