"""Replay incomplete generations once with a larger cap. Leave completed answers untouched."""
import argparse
import hashlib
import json
import os
from pathlib import Path

from answer_cases import PAIRS
from answer_store import project_store
from answers import follow, invoke, score_attempts, summary
from sandbox import fingerprint

LIMIT = 1536


def recover(row, pair, store, history, ledger):
    attempts = dict(row["attempts"])
    first, = attempts["first"]
    guided = attempts["guided"]
    if guided[0] != first or len(guided) not in (1, 2):
        raise ValueError("Invalid shared attempt")

    def materials(call):
        result = {}
        for ref in call["visible"]:
            key = ref.removesuffix("+")
            result[key] = history[key] if ref.endswith("+") else store.notes[key]
        return result

    def request(mode, docs):
        call = invoke(store, pair, docs, mode == "first", limit=LIMIT)
        ledger.append(dict(case=pair.name, after=row["after"], mode=mode,
                           tokens=call["tokens"], error=call.get("error")))
        return call

    if first.get("error") == "IncompleteResponse":
        docs = materials(first)
        first = request("first", docs)
        attempts["first"] = [first]
        attempts["guided"] = [first]
        try:
            more = follow(store, docs, first)
        except ValueError:
            attempts["guided"].append(dict(error="InvalidAction", visible=first["visible"], tokens=0, ms=0))
        else:
            if more is not None:
                attempts["guided"].append(request("guided", more))
    elif len(guided) == 2 and guided[1].get("error") == "IncompleteResponse":
        attempts["guided"] = [first, request("guided", materials(guided[1]))]
    for mode in ("wide", "history"):
        old, = attempts[mode]
        if old.get("error") == "IncompleteResponse":
            attempts[mode] = [request(mode, materials(old))]
    return score_attempts(dict(row), pair, attempts)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--use-chat", action="store_true", required=True)
    args = parser.parse_args()
    primary = args.report.read_bytes()
    data = json.loads(primary)
    binary = args.binary.resolve()
    if args.output.exists() or "replay" in data:
        parser.error("Use a primary report and a new output file")
    if not all(os.environ.get("BENCH_LLM_" + k) for k in ("BASE", "MODEL", "KEY")):
        parser.error("Set BENCH_LLM_BASE, BENCH_LLM_MODEL and BENCH_LLM_KEY")
    if (data["model"] != os.environ["BENCH_LLM_MODEL"] or data["binary_sha256"] != fingerprint(binary)
            or data["disabled_thinking"] != (os.environ.get("BENCH_DISABLE_THINKING") == "1")
            or data["summary"] != summary(data["rows"])):
        parser.error("Model, binary, settings or summary mismatch")
    for file in ("answer_cases.py", "answer_store.py", "answers.py", "handoff.py"):
        if data["inputs"][file] != hashlib.sha256(Path(__file__).with_name(file).read_bytes()).hexdigest():
            parser.error(f"Changed source: {file}")
    pairs = {p.name: p for p in PAIRS}
    rows, ledger = [], []
    for after in (False, True):
        with project_store(binary, after) as (store, _):
            history = store.history()
            for row in data["rows"]:
                if row["after"] == after:
                    rows.append(recover(row, pairs[row["case"]], store, history, ledger))
                    print(len(rows), row["case"], len(ledger), flush=True)
    data.update(rows=rows, summary=summary(rows), replay=dict(
        primary_sha256=hashlib.sha256(primary).hexdigest(), limit=LIMIT, extra_calls=ledger,
        inputs={f: hashlib.sha256(Path(__file__).with_name(f).read_bytes()).hexdigest()
                for f in ("answers.py", "retry_answers.py")}))
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(data, file, indent=2, ensure_ascii=False)
    print(json.dumps(data["summary"]))
    if any(m["issues"].get("invalid_response") for m in data["summary"].values()):
        raise SystemExit("Incomplete replay. See invalid_response counts.")


if __name__ == "__main__":
    main()
