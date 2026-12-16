"""Create an answer-free local LoCoMo sheet, then score a separate response file."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re

from locomo import DATA_BLOB, dataset, turns
from sandbox import fingerprint, isolated, remember


def sample(group):
    known = set()
    for name in ("followup_plan.json", "followup_multi.json"):
        known.update(json.loads(Path(__file__).with_name(name).read_text(encoding="utf-8")))
    docs = dict(turns(group["conversation"]))
    buckets = [[], []]
    for number, question in enumerate(group["qa"], 1):
        key = f"{group['sample_id']}#{number}"
        evidence = set(question.get("evidence", []))
        if (key in known or question["category"] == 5 or not 1 <= len(evidence) <= 5
                or not evidence <= docs.keys()):
            continue
        digest = hashlib.sha256(f"answer-check-v1/{group['sample_id']}/{number}".encode()).digest()
        buckets[int(len(evidence) > 1)].append((digest, key, question))
    return {key: q for _, key, q in sorted(min(b) for b in buckets)}


def previews(binary, group):
    ids = {}

    def seed(root, api):
        for turn, text in turns(group["conversation"]):
            mid = remember(api, root, text, "locomo")
            ids.setdefault(mid, []).append(turn)
        return len(ids)

    result = {}
    with isolated(binary, seed=seed) as (root, api, _):
        for key, task in sample(group).items():
            response = api("recall", dict(query=task["question"], workspace_path=root,
                           source_agent="amem-eval", top_k=5, wiki_top_k=0, local_only=True,
                           include_session_excerpt=False))
            hits = response["memory_hits"]
            if response["degraded_mode"] or len(hits) > 5 or response.get("wiki_hits"):
                raise RuntimeError("Unexpected retrieval conditions")
            records = {ids[m["memory_id"]][0]: m["compact_line"] for m in hits}
            if len(records) != len(hits):
                raise RuntimeError("Duplicate memory")
            result[key] = dict(question=task["question"], records=records)
    return result


def normalize(text):
    return re.findall(r"\b\w+\b", re.sub(r"\b(a|an|the)\b", " ", text.lower()))


def grade(task, records, reply, canonical):
    value, citations = reply["answer"], reply["sources"]
    if (value is not None and not isinstance(value, str) or not isinstance(citations, list)
            or len(set(citations)) != len(citations) or not set(citations) <= records.keys()):
        raise ValueError("Use a string or null and distinct visible references")
    if (value is None and citations) or (value is not None and not value.strip()):
        raise ValueError("Use null and no citations to abstain")
    expected = normalize(str(task["answer"]))
    actual = normalize(value or "")
    count = sum((Counter(expected) & Counter(actual)).values())
    evidence = {canonical[k] for k in task["evidence"]}
    visible = {canonical[k] for k in records}
    cited = {canonical[k] for k in citations}
    exact = bool(actual and actual == expected)
    return dict(required=len(evidence), available=evidence <= visible, answered=value is not None,
                exact=exact, f1=2 * count / (len(expected) + len(actual)) if count else 0,
                cited_all=evidence <= cited, grounded_exact=exact and cited == evidence)


def score_sheet(groups, sheet, answers):
    tasks = {k: q for g in groups for k, q in sample(g).items()}
    if sheet["dataset_blob"] != DATA_BLOB or not tasks.keys() == sheet["tasks"].keys() == answers.keys():
        raise ValueError("Mismatched sheet or answer IDs")
    results = {}
    for group in groups:
        docs = dict(turns(group["conversation"]))
        for key, task in sample(group).items():
            entry = sheet["tasks"][key]
            records = entry["records"]
            if entry["question"] != task["question"] or len(records) > 5 or not records.keys() <= docs.keys():
                raise ValueError("Unexpected question or sources")
            for turn, preview in records.items():
                source = " ".join(docs[turn].split())
                body = preview.partition("] F:")[2]
                if not body or (body != source and not (
                        body.endswith("…") and len(body) > 1 and source.startswith(body[:-1]))):
                    raise ValueError("Preview does not match its cited turn")
            results[key] = grade(task, records, answers[key], docs)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, required=True)
    parser.add_argument("--sheet", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--binary", type=Path, help="Create local sheet containing dataset excerpts")
    mode.add_argument("--answers", type=Path, help="Score saved replies against that sheet")
    args = parser.parse_args()
    groups = dataset(args.dataset)
    if args.binary:
        sheet = dict(dataset_blob=DATA_BLOB, binary_sha256=fingerprint(args.binary),
                     tasks={k: v for g in groups for k, v in previews(args.binary.resolve(), g).items()})
        with args.sheet.open("x", encoding="utf-8") as file:
            json.dump(sheet, file, indent=2)
    else:
        result = score_sheet(groups, json.loads(args.sheet.read_text(encoding="utf-8")),
                             json.loads(args.answers.read_text(encoding="utf-8")))
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
