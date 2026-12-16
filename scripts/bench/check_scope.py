"""Black-box check for English recall with a noisy second project."""
from pathlib import Path
import sys

from sandbox import isolated, remember


def check(binary, reverse):
    target = "Erin: I left my telescope at home on the balcony."
    # Both inflections must fit in the same five slots. Only the *other*
    # project has a literal occurrence of the base form.
    forms = ["Rin: I deployed the scheduler on Tuesday.",
             "Rin: We are deploying the gateway today."]
    local = {}

    def seed(root, api):
        project, other = str(Path(root) / "A"), str(Path(root) / "B")
        docs = [(other, f"Erin stored the telescope after the trip in locker number {i}.")
                for i in range(80)]
        docs.extend((project, f"Erin: Did you enjoy the weather during test {i}?") for i in range(22))
        docs.append((project, target))
        # A rare speaker name alone would answer the question in this tiny corpus.
        docs.extend((project, f"Rin: The build is ready for stage {i}.") for i in range(25))
        docs.extend((project, text) for text in forms)
        docs.append((other, "Rin: We deploy the secret service."))
        if reverse:
            docs.reverse()
        for scope, text in docs:
            key = remember(api, scope, text, "scope-check")
            if scope == project:
                local[key] = text
        return len(docs)

    with isolated(binary, seed=seed) as (root, api, _):
        project = str(Path(root) / "A")

        def recall(question):
            result = api("recall", dict(query=question, workspace_path=project,
                         source_agent="scope-check", top_k=5, wiki_top_k=0,
                         include_session_excerpt=False, deep_search=False))
            # A foreign memory ID also fails the check.
            return [local[m["memory_id"]] for m in result["memory_hits"]]

        for question, expected in [
            ("Where did Erin store the telescope after the trip?", target),
            ("Where did we go?", None),
            ("telescope balcony", target),
        ]:
            hits = recall(question)
            if (hits[0] if hits else None) != expected:
                raise AssertionError(f"Unexpected first hit for {question!r}, reverse={reverse}")

        for query, expected in [("What did Rin deploy?", forms),
                                ("deploy", []), ("deployed", forms[:1])]:
            if sorted(recall(query)) != sorted(expected):
                raise AssertionError(f"Unexpected hits for {query!r}, reverse={reverse}")


if __name__ == "__main__":
    for reverse in (False, True):
        check(Path(sys.argv[1]), reverse)
    print("Scope, empty response, inflections and exact keywords passed in both orders.")
