"""Offline LoCoMo evidence retrieval. See docs/BENCHMARKS.md for the protocol."""
import argparse
from collections import Counter
from contextlib import closing
from contextlib import nullcontext
import hashlib
import json
import math
from pathlib import Path
import re
import sqlite3
import time

from minilm import local_models
from sandbox import fingerprint, isolated, remember

DATA_BLOB = "d95b872480b413d935821fdc3c84f8a8f5f29e73"


def dataset(path):
    raw = path.read_bytes()
    blob = hashlib.sha1(b"blob %d\0" % len(raw) + raw).hexdigest()
    if blob != DATA_BLOB:
        raise ValueError(f"Expected LoCoMo blob {DATA_BLOB}, got {blob}")
    return json.loads(raw)


def turns(conversation):
    sessions = [key for key in conversation if re.fullmatch(r"session_\d+", key)]
    for key in sorted(sessions, key=lambda s: int(s.split("_")[-1])):
        for turn in conversation[key]:
            yield turn["dia_id"], turn["speaker"] + ": " + turn["text"]


def words(text):
    return re.findall(r"[a-z0-9]+", text.lower())


class BM25:
    """Independent token baseline with k1=1.2, b=0.75 and stable input-order ties."""

    def __init__(self, documents):
        self.counts = {key: Counter(words(value)) for key, value in documents.items()}
        self.df = Counter(word for counts in self.counts.values() for word in counts)
        self.mean = sum(sum(c.values()) for c in self.counts.values()) / len(self.counts)

    def search(self, question):
        weights = {w: math.log((len(self.counts) + 1) / (self.df[w] + 0.5))
                   for w in words(question)}
        scores = {}
        for key, counts in self.counts.items():
            norm = 1.2 * (0.25 + 0.75 * sum(counts.values()) / self.mean)
            score = sum(weight * 2.2 * counts[w] / (counts[w] + norm)
                        for w, weight in weights.items() if w in counts)
            if score:
                scores[key] = score
        return sorted(scores, key=scores.get, reverse=True)[:5]


def measure(hits, gold):
    ranks = [rank for rank, key in enumerate(hits, 1) if key in gold]
    return dict(hit=int(bool(ranks)), complete=int(len(ranks) == len(gold)),
                recall=len(ranks) / len(gold), rr=1 / ranks[0] if ranks else 0,
                empty=int(not hits))


def aggregate(rows, method):
    if not rows:
        return {}
    scores = [row[method] for row in rows]
    return dict(n=len(rows), hit=sum(s["hit"] for s in scores),
                complete=sum(s["complete"] for s in scores),
                empty=sum(s["empty"] for s in scores),
                mean_recall=sum(s["recall"] for s in scores) / len(rows),
                mrr=sum(s["rr"] for s in scores) / len(rows))


def prepare_vectors(api, project, count, fill):
    # Only the temporary database created by sandbox.isolated is inspected.
    path = Path(project) / "data" / "memory.db"
    total = 0
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        while True:
            api("consolidate", dict(compact=False, distill=False))
            current = db.execute("SELECT COUNT(*) FROM memory_embeddings").fetchone()[0]
            if api("health")["cues_pending_embed"]:
                raise RuntimeError("Embedding queue still pending after consolidation")
            if not fill or current == count:
                return current
            if current <= total or current > count:
                raise RuntimeError(f"Fact vector preparation stalled at {current}/{count}")
            total = current


def followup_controls(api, project, query, first, allowed, plan, key):
    """Run controls without labels. The caller decides whether and what to ask next."""
    def ask(text, limit, seen):
        response = api("recall", dict(query=text, workspace_path=project,
                       source_agent="amem-eval", top_k=limit, wiki_top_k=0, local_only=True,
                       include_session_excerpt=False, exclude_memory_ids=seen))
        ids = [hit["memory_id"] for hit in response["memory_hits"]]
        if (response["degraded_mode"] or len(ids) > limit or len(set(ids)) != len(ids)
                or not set(ids) <= allowed or not set(ids).isdisjoint(seen)):
            raise ValueError(f"Unexpected follow-up results for {key}")
        return ids

    controls = {"wide": ask(query, 10, []), "repeat": first + ask(query, 5, first)}
    if key in plan:
        follow = plan[key]
        # Isolate query reformulation from the caller's stop decision.
        controls["same_budget"] = controls["repeat"] if follow else first
        controls["guided"] = first + ask(follow, 5, first) if follow else first
    return controls


def followup_summary(rows, plan):
    selected = [r for r in rows if "guided" in r]
    if len(selected) != len(plan):
        raise ValueError("Expected exactly one scored question per pilot decision")

    followups = sum(bool(q) for q in plan.values())

    def arm(subset, method):
        extra = {"repeat": len(subset), "same_budget": followups, "guided": followups}
        slots = "slots" if method == "amem" else method + "_slots"
        return dict(aggregate(subset, method), calls=len(subset) + extra.get(method, 0),
                    slots=sum(r[slots] for r in subset),
                    turns=sum(round(r[method]["recall"] * r["evidence"]) for r in subset))

    return dict(multiple={m: arm([r for r in rows if 2 <= r["evidence"] <= 5], m)
                          for m in ("amem", "wide", "repeat")},
                pilot={m: arm(selected, m) for m in ("amem", "wide", "repeat", "same_budget", "guided")},
                followups=followups)


def evaluate(args, group, models, excluded):
    limit = 32 if args.probe else 5
    docs = list(turns(group["conversation"]))
    if len(dict(docs)) != len(docs):
        raise ValueError("Repeated dialogue ID")
    if args.reverse:
        docs.reverse()

    ids = {}

    def seed(project, writer):
        for key, text in docs:
            ids[key] = remember(writer, project, text, "locomo")
        return len(set(ids.values()))

    settings = models.settings if models else None
    with isolated(args.binary, settings, seed=seed) as (project, api, version):
        unique = {}
        for key, text in docs:
            unique.setdefault(ids[key], text)
        control = BM25(unique)
        prefix = set(list(unique)[:30])
        vectors = prepare_vectors(api, project, len(unique), args.index_facts) if models else 0
        rows = []
        for i, case in enumerate(group["qa"], 1):
            labels = set(case.get("evidence", []))
            if case["category"] == 5:
                excluded["adversarial"] += 1
                continue
            if not labels or not labels <= ids.keys():
                excluded["invalid" if labels else "empty"] += 1
                continue
            gold = {ids[label] for label in labels}
            query = case["question"]
            start = time.perf_counter()
            result = api("recall", dict(query=query, workspace_path=project,
                         source_agent="amem-eval", top_k=limit, wiki_top_k=5, local_only=args.local_only,
                         include_session_excerpt=False, deep_search=bool(models)))
            ms = round((time.perf_counter() - start) * 1000, 3)
            hits = [m["memory_id"] for m in result["memory_hits"]]
            if result.get("wiki_hits") or not set(hits) <= unique.keys() or len(hits) > limit:
                raise ValueError("Unexpected result scope or size")
            # A separate invocation diagnoses reachable evidence at 32. Always
            # score the five-result prefix, never count extra slots as hits.
            prefix_hits = hits[:5]
            row = dict(number=i, category=case["category"], evidence=len(gold),
                       amem=measure(prefix_hits, gold), bm25=measure(control.search(query), gold),
                       ms=ms, degraded=result["degraded_mode"], slots=len(prefix_hits),
                       early=len(prefix.intersection(prefix_hits)))
            row["vector_slots"] = sum("memory_vector" in hit.get("triggered_by", [])
                                      for hit in result["memory_hits"][:5])
            if args.followups is not None:
                key = f"{group['sample_id']}#{i}"
                controls = followup_controls(api, project, query, prefix_hits, unique.keys(),
                                             args.followups, key)
                for mode, found in controls.items():
                    row[mode] = measure(found, gold)
                    row[mode + "_slots"] = len(found)
            if args.probe:
                row["at32"] = measure(hits, gold)
            rows.append(row)
        return dict(sample=group["sample_id"], turns=len(docs), memories=len(unique),
                    version=version, indexed_facts=vectors, rows=rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "dataset", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--sample", help="Run just this sample_id")
    parser.add_argument("--reverse", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--local-only", action="store_true")
    mode.add_argument("--probe", action="store_true",
                      help="Separate offline diagnostic at 32 results. Do not use its latency as top-five latency.")
    mode.add_argument("--models", type=Path, help="Directory of local MiniLM models")
    parser.add_argument("--followups", type=Path, metavar="PLAN",
                        help="Separate local-only ten-slot controls and a fixed caller plan")
    parser.add_argument("--index-facts", action="store_true",
                        help="Prepare all temporary fact embeddings with the local models before scoring")
    args = parser.parse_args()
    if args.followups is not None:
        if not args.local_only:
            parser.error("--followups requires --local-only")
        plan = json.loads(args.followups.read_text(encoding="utf-8"))
        if (not isinstance(plan, dict) or not plan or any(
                q is not None and (not isinstance(q, str) or not q.strip()) for q in plan.values())):
            parser.error("Expected sample#question keys with a focused query or null to stop")
        args.followups = plan
    if args.index_facts and not args.models:
        parser.error("--index-facts requires --models")
    data = [g for g in dataset(args.dataset) if not args.sample or g["sample_id"] == args.sample]
    if not data:
        parser.error("Unknown sample")
    report = dict(binary_sha256=fingerprint(args.binary), dataset_blob=DATA_BLOB,
                  reverse=args.reverse, local_only=args.local_only, probe=args.probe,
                  restart_after_ingest=True, index_facts=args.index_facts,
                  excluded=Counter(), groups=[])
    backend = local_models(args.models) if args.models else nullcontext()
    with backend as models:
        for group in data:
            run = evaluate(args, group, models, report["excluded"])
            report["groups"].append(run)
            print(run["sample"], aggregate(run["rows"], "amem"), flush=True)
        if models:
            report["models"] = models.stats()
    rows = [row for group in report["groups"] for row in group["rows"]]
    times = sorted(row["ms"] for row in rows)
    multiple = [r for r in rows if 2 <= r["evidence"] <= 5]
    report["summary"] = dict(
        amem=aggregate(rows, "amem"), bm25=aggregate(rows, "bm25"),
        single=aggregate([r for r in rows if r["evidence"] == 1], "amem"),
        multiple=aggregate(multiple, "amem"),
        degraded=sum(r["degraded"] for r in rows),
        p95_ms=times[math.ceil(len(times) * 0.95) - 1],
        early=sum(r["early"] for r in rows), slots=sum(r["slots"] for r in rows))
    if args.probe:
        report["summary"]["multiple_at32"] = aggregate(multiple, "at32")
    if args.followups is not None:
        report["followups"] = followup_summary(rows, args.followups)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(report["summary"])


if __name__ == "__main__":
    main()
