"""Ephemeral Amem daemon. No collector, personal index or cloud calls by default."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import runpy
import socket
import tempfile

workspace = runpy.run_path(str(Path(__file__).parent.parent / "check-workspace.py"))["workspace"]


def fingerprint(binary):
    with binary.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def environment(root):
    temp = str(root)
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith(
        ("AMEM_", "OPENAI_", "ANTHROPIC_", "DEEPSEEK_", "BENCH_"))}
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "AMEM_PERSONAL_HOME",
                "AMEM_PERSONAL_VAULT_DIR", "CODEX_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
        env[key] = temp
    env.update(CI="1", AMEM_PERSONAL_DATA_DIR=str(root / "data"), AMEM_NO_AUTO_OPEN="1")
    return env


@contextmanager
def isolated(binary, models=None, *, seed=None, codex_fixture=None):
    with tempfile.TemporaryDirectory(prefix="amem-eval-") as temp:
        root = Path(temp)
        env = environment(root)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        config = root / "config.yaml"
        settings = dict(daemon=dict(host="127.0.0.1", port=port),
                        collector=dict(enabled=False, sources=[]),
                        wiki=dict(dir=str(root / "wiki"), git_versioning=False),
                        llm=dict(enabled=False), embedding=dict(enabled=False),
                        reranker=dict(enabled=False))
        if codex_fixture is not None:
            logs = root / "logs"
            logs.mkdir()
            codex_fixture(logs, root)
            settings["collector"] = dict(enabled=True, sources=[dict(adapter="codex", path=str(logs))])
        expected = 0
        if seed is not None:
            # Explicit writes can return while background graph rebuilds are still
            # in flight. Read a fresh snapshot on startup, without retries or sleeps.
            # Build the fixture offline. Model runs embed after restarting, once
            # all rows exist, instead of queuing a background job per write.
            config.write_text(json.dumps(settings), encoding="utf-8")
            with workspace(binary.resolve(), config, env, port) as writer:
                if writer("health")["memories_active"] != 0:
                    raise RuntimeError("Expected an empty evaluation workspace")
                expected = seed(temp, writer)
        for role, options in (models or {}).items():
            key = "BENCH_" + role.upper() + "_KEY"
            env[key] = "offline-loopback"
            settings[role] = dict(enabled=True, api_key_env=key, **options)
        config.write_text(json.dumps(settings), encoding="utf-8")
        with workspace(binary.resolve(), config, env, port) as api:
            health = api("health")
            if health["memories_active"] != expected:
                raise RuntimeError("Unexpected number of memories in the evaluation workspace")
            yield temp, api, health["version"]


def remember(api, project, text, agent, **options):
    response = api("remember", dict(content=text, scope="project", workspace_path=project,
                                    source_agent=agent, ingest_mode="explicit", **options))
    return response["memory_id"]
