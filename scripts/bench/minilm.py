"""Optional CPU models for Amem's embedding and reranking HTTP clients."""
import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import threading
from urllib.request import urlopen

try:
    import numpy as np
    import onnxruntime as ort
    from tokenizers import Tokenizer
except ImportError as error:
    missing = str(error)
else:
    missing = None

# Repository, immutable revision, tokenizer and quantized graph SHA-256.
MODELS = {
    "embedding": ("all-MiniLM-L6-v2", "751bff37182d3f1213fa05d7196b954e230abad9",
                  "da0e79933b9ed51798a3ae27893d3c5fa4a201126cef75586296df9b4d2c62a0",
                  "afdb6f1a0e45b715d0bb9b11772f032c399babd23bfc31fed1c170afc848bdb1"),
    "reranker": ("ms-marco-MiniLM-L-6-v2", "a09144355adeed5f58c8ed011d209bf8ee5a1fec",
                 "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
                 "e9d8ebf845c413e981c175bfe49a3bfa9b3dcce2a3ba54875ee5df5a58639fbe"),
}


def assets(root, role, download=False):
    name, revision, tokenizer, graph = MODELS[role]
    paths = []
    for filename, expected in [("tokenizer.json", tokenizer), ("onnx/model_quantized.onnx", graph)]:
        target = root / name / Path(filename).name
        if not target.exists() and download:
            target.parent.mkdir(parents=True, exist_ok=True)
            with urlopen(f"https://huggingface.co/Xenova/{name}/resolve/{revision}/{filename}",
                         timeout=90) as response:
                data = response.read()
            if hashlib.sha256(data).hexdigest() != expected:
                raise ValueError(f"Bad download for {target}")
            target.write_bytes(data)
        if hashlib.sha256(target.read_bytes()).hexdigest() != expected:
            raise ValueError(f"Unexpected weights or tokenizer in {target}")
        paths.append(str(target))
    return paths


class Encoder:
    def __init__(self, root, role):
        tokenizer, graph = assets(root, role)
        self.tokens = Tokenizer.from_file(tokenizer)
        self.tokens.enable_padding()
        self.tokens.enable_truncation(max_length=256)
        options = ort.SessionOptions()
        options.intra_op_num_threads = 2
        self.session = ort.InferenceSession(graph, options, providers=["CPUExecutionProvider"])

    def __call__(self, texts):
        batch = self.tokens.encode_batch(texts)
        inputs = {key: np.array([getattr(row, attr) for row in batch], dtype=np.int64)
                  for key, attr in [("input_ids", "ids"), ("attention_mask", "attention_mask"),
                                    ("token_type_ids", "type_ids")]}
        output = self.session.run(None, inputs)[0]
        if output.ndim == 2:
            return 1 / (1 + np.exp(-output[:, 0]))
        mask = inputs["attention_mask"][:, :, None]
        pooled = (output * mask).sum(axis=1) / mask.sum(axis=1)
        return pooled / np.linalg.norm(pooled, axis=1, keepdims=True)


class Backend:
    def __init__(self, root):
        self.embed = Encoder(root, "embedding")
        self.rerank = Encoder(root, "reranker")
        self.counts = Counter()
        self.settings = {}

    def stats(self):
        return dict(calls=dict(self.counts), revisions={k: v[1] for k, v in MODELS.items()})

    def predict(self, route, request):
        if route == "/v1/embeddings":
            vectors = self.embed(request["input"])
            self.counts["embedding"] += 1
            self.counts["texts"] += len(vectors)
            return dict(data=[dict(index=i, embedding=v.tolist()) for i, v in enumerate(vectors)])
        if route == "/v1/rerank":
            scores = self.rerank([(request["query"], d) for d in request["documents"]])
            self.counts["reranker"] += 1
            return dict(results=[dict(index=i, relevance_score=float(v)) for i, v in enumerate(scores)])
        raise ValueError("Unknown endpoint")


@contextmanager
def local_models(root):
    if missing:
        raise RuntimeError(f"Install scripts/bench/requirements.txt ({missing})")
    backend = Backend(root)

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            length = int(self.headers.get("Content-Length", 0))
            if not 0 < length <= 2_000_000 or self.headers.get("Authorization") != "Bearer offline-loopback":
                self.send_error(400)
                return
            try:
                result = backend.predict(self.path, json.loads(self.rfile.read(length)))
            except Exception:
                backend.counts["errors"] += 1
                self.send_error(500)
                raise
            body = json.dumps(result).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        base = f"http://127.0.0.1:{server.server_port}/v1"
        backend.settings = {role: dict(model=names[0], base_url=base) for role, names in MODELS.items()}
        backend.settings["embedding"]["dimensions"] = 384
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield backend
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Fetch and verify the optional local models")
    parser.add_argument("--download", required=True, type=Path)
    directory = parser.parse_args().download
    for role in MODELS:
        assets(directory, role, download=True)
