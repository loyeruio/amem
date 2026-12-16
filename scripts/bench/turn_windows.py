"""Compare more ranked facts with nearby original turns, on identical starting hits."""
import argparse
from collections import Counter
import json
from pathlib import Path

from locomo import DATA_BLOB, dataset, turns
from sandbox import fingerprint, isolated, remember


def expand(first, wide, sessions, positions, text):
    """No question labels. Stay in the source session and count unique memories."""
    forward, exchange, vicinity, same = [], [], [], set()
    for key in first:
        session, i = positions[key]
        seq = sessions[session]
        same.update(seq)
        vicinity.extend(seq[max(0, i - 2):i + 3])
        if i + 1 < len(seq):
            forward.append(seq[i + 1])
        step = 1 if text[key].rstrip().endswith(("?", "？")) else -1
        if 0 <= i + step < len(seq):
            exchange.append(seq[i + step])

    def supplement(extra):
        return list(dict.fromkeys([*first, *extra, *wide]))[:10]

    candidates = supplement(exchange)
    return dict(first=first, wide=wide, forward=supplement(forward), exchange=candidates,
                matched=candidates[:len(wide)], vicinity=set(vicinity), same_session=same)


def collect(binary, group):
    ids, text, positions, sessions = {}, {}, {}, {}

    def seed(root, api):
        for turn, body in turns(group["conversation"]):
            mid = remember(api, root, body, "locomo")
            ids[turn] = mid
            session = turn.split(":")[0]
            seq = sessions.setdefault(session, [])
            # For duplicates only the first occurrence is a visible anchor.
            positions.setdefault(mid, (session, len(seq)))
            text.setdefault(mid, body)
            seq.append(mid)
        return len(text)

    rows = []
    with isolated(binary, seed=seed) as (root, api, _):
        def lookup(query, limit):
            result = api("recall", dict(query=query, workspace_path=root, source_agent="amem-eval",
                         top_k=limit, wiki_top_k=0, local_only=True, include_session_excerpt=False))
            hits = [m["memory_id"] for m in result["memory_hits"]]
            if (result["degraded_mode"] or result.get("wiki_hits") or len(hits) > limit
                    or len(set(hits)) != len(hits) or not set(hits) <= text.keys()):
                raise ValueError("Unexpected recall response")
            return hits

        for i, question in enumerate(group["qa"], 1):
            labels = set(question.get("evidence", []))
            if question["category"] == 5 or not labels or not labels <= ids.keys():
                continue
            first = lookup(question["question"], 5)
            wide = lookup(question["question"], 10)
            arms = expand(first, wide, sessions, positions, text)
            gold = {ids[turn] for turn in labels}
            hits = {k: len(gold.intersection(v)) for k, v in arms.items()}
            rows.append(dict(key=f"{group['sample_id']}#{i}", required=len(gold), hits=hits,
                             sessions=len({turn.split(":")[0] for turn in labels}),
                             slots={k: len(v) for k, v in arms.items()}))
    return rows


def summarize(rows):
    def results(arm):
        done = {r["key"] for r in rows if r["hits"][arm] == r["required"]}
        wide = {r["key"] for r in rows if r["hits"]["wide"] == r["required"]}
        return dict(complete=len(done), gained=len(done - wide), lost=len(wide - done),
                    hits=sum(r["hits"][arm] for r in rows), slots=sum(r["slots"][arm] for r in rows))

    missing = Counter()
    for r in rows:
        h, n = r["hits"], r["required"]
        if h["first"] == n:
            missing["complete"] += 1
        elif h["vicinity"] == n:
            missing["within_two"] += 1
        elif h["same_session"] == n:
            missing["farther_in_session"] += 1
        else:
            missing["outside_reached_sessions"] += 1
    return dict(n=len(rows), location=missing, arms={k: results(k) for k in rows[0]["hits"]})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "dataset", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve()
    rows = []
    for group in dataset(args.dataset):
        rows.extend(collect(binary, group))
        print(group["sample_id"], len(rows), flush=True)
    report = dict(dataset_blob=DATA_BLOB, binary_sha256=fingerprint(binary), rows=rows)
    report["summary"] = dict(all=summarize(rows), single=summarize([r for r in rows if r["required"] == 1]),
                             multi=summarize([r for r in rows if 2 <= r["required"] <= 5]))
    for selection in ("within", "across"):
        subset = [r for r in rows if 2 <= r["required"] <= 5 and
                  (r["sessions"] == 1) == (selection == "within")]
        if subset:
            report["summary"][selection] = summarize(subset)
    args.output.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps(report["summary"]))


if __name__ == "__main__":
    main()
