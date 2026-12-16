"""Scoped retrieval and source reads for the synthetic answer benchmark."""
from contextlib import contextmanager
from hashlib import sha256
import json
from pathlib import Path
import time

from answer_cases import corpus
from check_followup import mcp
from sandbox import isolated, remember


def label(key):
    # Stable neutral handles. No gold keys, machine paths or database IDs in prompts.
    return sha256(key.encode()).hexdigest()[:6]


def transcript(logs, project, key, before, current):
    rows = [dict(type="session_meta", payload=dict(cwd=str(project)))]
    for role, text in [("user", before), ("assistant", "收到。"), ("user", current)]:
        part = dict(type="input_text" if role == "user" else "output_text", text=text)
        rows.append(dict(type="response_item",
                         payload=dict(type="message", role=role, content=[part])))
    path = logs / f"rollout-{key}.jsonl"
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")


class Store:
    def __init__(self, binary, root, api, notes, preceding):
        self.binary = binary
        self.root = root
        self.api = api
        self.notes = notes
        self.preceding = preceding
        self.project = str(root / "project")
        self.ids = {}
        self.names = {label(k): k for k in notes}
        if len(self.names) != len(notes):
            raise ValueError("Duplicate citation labels")

    def tool(self, name, **args):
        return mcp(self.binary, self.root, name, workspace_path=self.project, **args)

    def annotate(self, key):
        session = "codex:rollout-" + key
        deadline = time.monotonic() + 20
        while True:
            try:
                page = self.tool("session_read", session_id=session)
                if len(page["turns"]) == 3:
                    break
            except AssertionError:
                if time.monotonic() >= deadline:
                    raise
            if time.monotonic() >= deadline:
                raise RuntimeError("Transcript was not indexed")
            time.sleep(0.25)
        turn = page["turns"][-1]
        if turn["text"] != self.notes[key]:
            raise ValueError("Fixture text mismatch")
        return self.tool("session_save_annotation", session_id=session, confirm=True,
                         turn_index=turn["turn_index"], source_signature=turn["source_signature"],
                         text=self.notes[key])["memory_id"]

    def recall(self, question, limit, seen=()):
        excluded = [self.ids[k] for k in seen]
        page = self.api("recall", dict(query=question, workspace_path=self.project,
                        source_agent="pilot-agent", top_k=limit, wiki_top_k=0, local_only=True,
                        include_session_excerpt=False, exclude_memory_ids=excluded))
        hits = page["memory_hits"]
        reverse = {mid: key for key, mid in self.ids.items()}
        result = {}
        if page["degraded_mode"] or page.get("wiki_hits") or len(hits) > limit:
            raise RuntimeError("Unexpected retrieval state")
        for hit in hits:
            key = reverse.get(hit["memory_id"])
            if key is None or key in seen or key in result:
                raise RuntimeError("Foreign, repeated or unknown memory")
            # Only pass the actual preview. Never hydrate a clipped fact from the answer key.
            preview = hit["compact_line"].split("] F:", 1)[-1]
            if self.notes[key] != preview:
                raise RuntimeError(f"Unexpected preview for {key}")
            result[key] = preview
        return result

    def context(self, key):
        evidence = self.tool("memory_evidence", memory_id=self.ids[key])
        if evidence["source_status"] != "matched" or not evidence.get("context_cursor"):
            raise ValueError("Unverified citation")
        page = self.tool("session_read", session_id=evidence["session_id"],
                         cursor=evidence["context_cursor"])
        turns = page["turns"]
        if (len(turns) != 3 or page.get("partial")
                or turns[-1]["turn_index"] != evidence["turn_index"]
                or turns[-1]["source_signature"] != evidence["source_signature"]
                or turns[0]["text"] != self.preceding[key]
                or turns[-1]["text"] != self.notes[key]):
            raise RuntimeError("Stale or unexpected conversation")
        return turns[0]["text"] + " " + turns[-1]["text"]

    def history(self):
        return {k: self.context(k) if k in self.preceding else self.notes[k]
                for k in sorted(self.notes, key=label)}

    def view(self, docs):
        return [dict(id=label(k), text=text,
                     context="available" if k in self.preceding and text == self.notes[k] else "none")
                for k, text in docs.items()]


@contextmanager
def project_store(binary, after):
    notes, previous, foreign = corpus(after)

    def write(logs, root):
        for k, text in previous.items():
            transcript(logs, root / "project", k, text, notes[k])

    with isolated(binary, codex_fixture=write) as (temp, api, version):
        root = Path(temp)
        store = Store(binary, root, api, notes, previous)
        for k in sorted(notes, key=label):
            store.ids[k] = (store.annotate(k) if k in previous else
                            remember(api, store.project, notes[k], "fixture"))
        for text in foreign:
            remember(api, str(root / "other"), text, "fixture")
        if len(set(store.ids.values())) != len(notes):
            raise RuntimeError("Fixture records unexpectedly merged")
        yield store, version
