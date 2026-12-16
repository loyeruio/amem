"""Check the first lookup after each committed write, without waits or retries."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from sandbox import isolated, remember


def check(binary, count):
    with isolated(binary) as (root, api, _):
        def write(i):
            key = f"evidenceticket{i:06d}"
            mid = remember(api, root, f"Run {key} passed validation.", "visibility")
            return key, mid

        def lookup(pair):
            key, mid = pair
            hits = api("recall", dict(query=key, workspace_path=root,
                       source_agent="visibility", top_k=5, wiki_top_k=0,
                       include_session_excerpt=False, deep_search=False))["memory_hits"]
            return [hit["memory_id"] for hit in hits] == [mid]

        def graph(pair):
            _, mid = pair
            snapshot = api("graph/snapshot?scope=all&limit=1200")
            return any(node["id"] == "memory:" + mid for node in snapshot["nodes"])

        sequential = sum(lookup(write(i)) for i in range(count))
        snapshots = sum(graph(write(count + i)) for i in range(8))
        with ThreadPoolExecutor(max_workers=6) as pool:
            batch = list(pool.map(write, range(2 * count, 3 * count)))
            parallel = sum(pool.map(lookup, batch))
        print(f"First recall {sequential}/{count}, graph {snapshots}/8, concurrent batch {parallel}/{count}")
        if (sequential, snapshots, parallel) != (count, 8, count):
            raise AssertionError("At least one acknowledged write was not immediately visible")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--count", type=int, default=64, choices=range(1, 257), metavar="1..256")
    args = parser.parse_args()
    check(args.binary, args.count)
