"""Compare matched five-result LoCoMo runs, counting both recovered and lost evidence."""
import argparse
import json
from pathlib import Path


def load(path):
    report = json.loads(path.read_text(encoding="utf-8"))
    settings = {k: report[k] for k in (
        "dataset_blob", "reverse", "local_only", "probe", "restart_after_ingest",
        "excluded", "index_facts")}
    settings["models"] = report.get("models", {}).get("revisions")
    if report["probe"] or report["summary"]["degraded"]:
        raise ValueError(f"Expected a clean top-five run in {path}")
    rows = {}
    for group in report["groups"]:
        settings[group["sample"]] = (group["turns"], group["memories"], group["indexed_facts"])
        for row in group["rows"]:
            key = group["sample"], row["number"]
            if key in rows or not 0 <= row["slots"] <= 5:
                raise ValueError(f"Invalid or duplicate question {key}")
            rows[key] = row
    return settings, rows


def compare(before, after):
    previous, a = load(before)
    current, b = load(after)
    if previous != current or a.keys() != b.keys() or not a:
        raise ValueError("Runs differ in retrieval setup, indexed coverage or question set")
    for key in a:
        if any(a[key][k] != b[key][k] for k in ("category", "evidence", "bm25")):
            raise ValueError(f"Different evidence or control score for {key}")

    def tally(keys):
        def results(rows):
            scores = [rows[k]["amem"] for k in keys]
            return dict(any_hit=sum(s["hit"] for s in scores),
                        complete=sum(s["complete"] for s in scores),
                        turns=sum(round(rows[k]["evidence"] * rows[k]["amem"]["recall"]) for k in keys))

        delta = [b[k]["amem"]["complete"] - a[k]["amem"]["complete"] for k in keys]
        return dict(questions=len(keys), evidence=sum(a[k]["evidence"] for k in keys),
                    before=results(a), after=results(b),
                    gained=delta.count(1), lost=delta.count(-1))

    return dict(all_questions=tally(list(a)),
                multiple=tally([k for k in a if 2 <= a[k]["evidence"] <= 5]),
                by_evidence={n: tally([k for k in a if a[k]["evidence"] == n])
                             for n in sorted({r["evidence"] for r in a.values()})})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    print(json.dumps(compare(args.before, args.after), indent=2))
