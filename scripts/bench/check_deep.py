"""Exercise project filtering, semantic verification and fallback without downloading a model."""
import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
from threading import Thread

from sandbox import isolated, remember


QUERY = "Where did Nora put the telescope after packing?"


def vector(text):
    # Give more than eight out-of-project records a higher cosine than the answer.
    if text == QUERY or "foreign" in text.lower():
        return [1., 0.] + [0.] * 382
    if "juniper" in text.lower() and "locker" in text.lower():
        return [.8, .6] + [0.] * 382
    return [0., 1.] + [0.] * 382


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append(self.path)
        if self.path == "/v1/embeddings":
            result = dict(data=[dict(index=i, embedding=vector(s))
                                for i, s in enumerate(data["input"])])
        elif self.path == "/v1/rerank":
            docs = data["documents"]
            self.server.documents.extend(docs)
            if self.server.mode == "failure":
                self.send_error(503)
                return
            def score(doc):
                if "juniper" in doc.lower():
                    return .94 if self.server.mode == "accept" else 0.
                return .88
            result = dict(results=[dict(index=i, relevance_score=score(d))
                                   for i, d in enumerate(docs)])
        else:
            self.send_error(404)
            return
        body = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def check(binary, server):
    base = f"http://127.0.0.1:{server.server_port}/v1"
    models = dict(embedding=dict(base_url=base, model="fixture", dimensions=384),
                  reranker=dict(base_url=base, model="fixture"))
    server.calls, server.documents = [], []
    ids = {}

    def seed(root, api):
        project = str(Path(root) / "A")
        ids["direct"] = remember(api, project, "Nora put the telescope in a trunk after packing.", "test")
        ids["detail"] = remember(api, project, "Brass scope stored inside the Juniper locker.", "test")
        foreign = str(Path(root) / "B")
        for i in range(12):
            remember(api, foreign, f"Foreign collection item {i} is a telescope.", "test")
        return 14

    with isolated(binary, models, seed=seed) as (root, api, _):
        api("consolidate", dict(compact=False, distill=False))
        server.calls.clear()
        def search(deep=True, local=False, seen=()):
            result = api("recall", dict(query=QUERY, workspace_path=str(Path(root) / "A"),
                         source_agent="test", top_k=5, wiki_top_k=0, deep_search=deep,
                         local_only=local, include_session_excerpt=False, exclude_memory_ids=seen))
            return {r["memory_id"]: r["triggered_by"] for r in result["memory_hits"]}, result["degraded_mode"]

        server.mode = "accept"
        direct = {ids["direct"]}
        for hits, _ in (search(deep=False), search(local=True)):
            if set(hits) != direct or server.calls:
                raise AssertionError(("local query", hits, server.calls))
        for mode in ("accept", "reject", "failure"):
            server.mode = mode
            server.documents.clear()
            hits, degraded = search()
            docs = " ".join(server.documents).lower()
            if "foreign" in docs or "juniper" not in docs:
                raise AssertionError(("project boundary or missing candidate", mode, docs, hits))
            if mode == "accept":
                if set(hits) != set(ids.values()) or "memory_vector" not in hits[ids["detail"]]:
                    raise AssertionError(("missing verified evidence", hits))
            elif set(hits) != direct:
                raise AssertionError(("unverified evidence", mode, hits))
            if degraded != (mode == "failure"):
                raise AssertionError(("degradation", mode, degraded))
            print(f"{mode} passed, {len(hits)} hits, degraded={degraded}")
        server.mode = "accept"
        server.documents.clear()
        hits, degraded = search(seen=[ids["direct"]])
        docs = " ".join(server.documents).lower()
        if degraded or set(hits) != {ids["detail"]} or "foreign" in docs or "trunk" in docs:
            raise AssertionError(("follow-up exposed excluded text", hits, docs))
        print("Verified the model saw only new, in-scope evidence.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    with HTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            check(parser.parse_args().binary, server)
        finally:
            server.shutdown()
            thread.join()
