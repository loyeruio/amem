"""Check Amem's Windows release memory with a repeatable local library."""

import argparse
from contextlib import closing
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import struct
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.request import Request, urlopen


MIB = 1024**2
MEMORIES = 3_000
CUES = 9_000
DIMENSIONS = 4_096
ENDPOINT = "http://127.0.0.1:1/v1"
MODEL = "amem-memory-check"
IDLE_COMMIT_LIMIT = 110 * MIB
PEAK_WORKING_SET_LIMIT = 150 * MIB
SETTLED_GROWTH_LIMIT = 25 * MIB


class ProcessMemory(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("page_faults", wintypes.DWORD)] + [
        (field, ctypes.c_size_t)
        for field in (
            "peak_working_set", "working_set", "peak_paged_pool", "paged_pool",
            "peak_nonpaged_pool", "nonpaged_pool", "pagefile", "peak_pagefile",
            "private_commit",
        )
    ]


def memory_sampler(pid):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    read = kernel.K32GetProcessMemoryInfo
    read.argtypes = (wintypes.HANDLE, ctypes.POINTER(ProcessMemory), wintypes.DWORD)
    read.restype = wintypes.BOOL

    def sample():
        handle = kernel.OpenProcess(0x1000, False, pid)
        if not handle:
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            counters = ProcessMemory(size=ctypes.sizeof(ProcessMemory))
            if not read(handle, ctypes.byref(counters), counters.size):
                raise ctypes.WinError(ctypes.get_last_error())
            return counters
        finally:
            kernel.CloseHandle(handle)

    return sample


def seed_library(path):
    schema = Path(__file__).resolve().parents[1] / "src" / "storage" / "schema.sql"
    model_key = hashlib.sha256(f"{ENDPOINT}\n{MODEL}\n{DIMENSIONS}".encode()).hexdigest()
    vector = struct.pack("<f", 1) + bytes(4 * (DIMENSIONS - 1))
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript(schema.read_text(encoding="utf-8"))
        db.executemany(
            """INSERT INTO memories
                 (id, compact_code, compact_line, content_sha256, scope, source_agent,
                  last_accessed_at, created_at, updated_at)
               VALUES (?, 'g:code:6:d', ?, ?, 'global', 'memory-check', 1, 1, 1)""",
            ((f"m{i}", f"Verified library record {i}", f"hash-{i}") for i in range(MEMORIES)),
        )
        db.executemany(
            """INSERT INTO cues
                 (id, term, norm_term, embedding, embedding_dim, embedding_model,
                  degree, embed_status, created_at)
               VALUES (?, ?, ?, ?, ?, ?, 3, 'ready', 1)""",
            ((f"c{i}", f"term-{i}", f"term-{i}", vector, DIMENSIONS, model_key)
             for i in range(CUES)),
        )
        db.executemany(
            """INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, updated_at)
               VALUES ('cue', ?, 'memory', ?, 'contains', 1)""",
            ((f"c{(i + j) % CUES}", f"m{i % MEMORIES}") for i in range(CUES)
             for j in (0, 11, 29)),
        )


def run_check(executable, directory):
    data = directory / "data"
    data.mkdir()
    seed_library(data / "memory.db")
    config = directory / "config.yaml"
    config.write_text(json.dumps({
        "collector": {"enabled": False},
        "embedding": {"enabled": False, "model": MODEL, "base_url": ENDPOINT, "dimensions": DIMENSIONS},
        "reranker": {"enabled": False},
        "llm": {"enabled": False},
        "wiki": {"dir": str(directory / "wiki"), "git_versioning": False},
    }), encoding="utf-8")
    env = {key: value for key, value in os.environ.items() if not key.startswith("AMEM_")}
    env.update(AMEM_PERSONAL_HOME=str(directory), AMEM_PERSONAL_DATA_DIR=str(data))
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    base_url = f"http://127.0.0.1:{port}"

    def request(path, body=None):
        token = (data / "daemon.token").read_text(encoding="utf-8").strip()
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        payload = None if body is None else json.dumps(body).encode()
        with urlopen(Request(base_url + path, headers=headers, data=payload), timeout=15) as response:
            return json.load(response)

    with (directory / "server.log").open("w+b") as log:
        process = subprocess.Popen(
            [str(executable), "--config", str(config), "up", "--port", str(port)],
            env=env, stdout=log, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            deadline = time.monotonic() + 35
            while time.monotonic() < deadline and process.poll() is None:
                try:
                    request("/v1/health")
                    break
                except (FileNotFoundError, URLError):
                    time.sleep(0.25)
            else:
                log.seek(0)
                raise RuntimeError("The memory fixture did not start. " + log.read().decode(errors="replace"))
            sample = memory_sampler(process.pid)
            time.sleep(1)
            idle = sample()
            for _ in range(4):
                request("/v1/graph/snapshot?scope=all&limit=800")
                graph = request("/v1/graph/snapshot?scope=all&limit=0")
                if len(graph["nodes"]) != MEMORIES + CUES:
                    raise RuntimeError("The large graph request omitted fixture nodes.")
                request("/v1/recall", {"query": "verified record", "source_agent": "memory-check",
                                       "top_k": 10, "local_only": True})
            time.sleep(3)
            settled = sample()
        finally:
            process.terminate()
            process.wait(timeout=15)

    growth = settled.private_commit - idle.private_commit
    print(f"Idle working set: {idle.working_set / MIB:.1f} MiB")
    print(f"Idle private commit: {idle.private_commit / MIB:.1f} MiB")
    print(f"Peak working set: {settled.peak_working_set / MIB:.1f} MiB")
    print(f"Settled private commit growth: {growth / MIB:+.1f} MiB")
    limits = (
        ("Idle private commit", idle.private_commit, IDLE_COMMIT_LIMIT),
        ("Peak working set", settled.peak_working_set, PEAK_WORKING_SET_LIMIT),
        ("Settled private commit growth", growth, SETTLED_GROWTH_LIMIT),
    )
    for name, value, limit in limits:
        if value > limit:
            raise SystemExit(f"{name} exceeds the {limit / MIB:.0f} MiB release limit.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path, help="Path to a Windows release build")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="amem-memory-check-") as work:
        run_check(args.executable.resolve(strict=True), Path(work))
