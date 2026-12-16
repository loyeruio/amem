"""Black-box check for English recall with a noisy second project."""
from pathlib import Path
import sys

from sandbox import isolated, remember


def check(binary, reverse):
    with isolated(binary) as (root, api, _):
        project, other = str(Path(root) / "A"), str(Path(root) / "B")
        target = "Erin: I left my telescope at home on the balcony."
        docs = [(other, f"Erin stored the telescope after the trip in locker number {i}.")
                for i in range(80)]
        docs.extend((project, f"Erin: Did you enjoy the weather during test {i}?") for i in range(22))
        docs.append((project, target))
        if reverse:
            docs.reverse()
        local = {}
        for scope, text in docs:
            key = remember(api, scope, text, "scope-check")
            if scope == project:
                local[key] = text
        for question, expected in [
            ("Where did Erin store the telescope after the trip?", target),
            ("Where did we go?", None),
            ("telescope balcony", target),
        ]:
            result = api("recall", dict(query=question, workspace_path=project,
                         source_agent="scope-check", top_k=5, wiki_top_k=0,
                         include_session_excerpt=False, deep_search=False))
            # A foreign memory ID also fails the check.
            hits = [local[m["memory_id"]] for m in result["memory_hits"]]
            if (hits[0] if hits else None) != expected:
                raise AssertionError(f"Unexpected first hit for {question!r}, reverse={reverse}")


if __name__ == "__main__":
    for reverse in (False, True):
        check(Path(sys.argv[1]), reverse)
    print("Question, empty response and exact keywords passed in both orders.")
