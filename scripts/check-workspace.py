"""Smoke-test the embedded personal workspace without a browser or model."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import URLError
from urllib.request import build_opener, ProxyHandler, Request


@contextmanager
def workspace(binary, config, env, port):
    service = subprocess.Popen(
        [binary, "--config", config, "up", "--port", str(port)], env=env,
    )
    origin = f"http://127.0.0.1:{port}"
    client = build_opener(ProxyHandler({}))
    token = config.parent / "data" / "daemon.token"

    def api(path, body=None):
        req = Request(origin + "/v1/" + path,
                      data=json.dumps(body).encode() if body else None,
                      headers={"Authorization": "Bearer " + token.read_text().strip(),
                               "Content-Type": "application/json"})
        with client.open(req, timeout=5) as response:
            return json.load(response)

    try:
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and service.poll() is None:
            try:
                with client.open(origin, timeout=3) as page:
                    html = page.read()
                break
            except URLError:
                time.sleep(0.2)
        else:
            raise RuntimeError("Personal workspace did not start")
        if b"<title>Amem</title>" not in html or b"/assets/" not in html:
            raise RuntimeError("Missing embedded workspace")
        yield api
    finally:
        service.terminate()
        try:
            service.wait(timeout=5)
        except subprocess.TimeoutExpired:
            service.kill()
            service.wait()


def verify_mcp(cli, config, env, version, memory_id, fact, caution):
    requests = [
        ("initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                        "clientInfo": {"name": "release-check", "version": "1"}}),
        ("tools/list", {}),
        ("tools/call", {"name": "memory_evidence", "arguments": {
            "memory_id": memory_id, "workspace_path": str(config.parent)}}),
    ]
    body = "".join(json.dumps(dict(jsonrpc="2.0", id=i, method=name, params=params)) + "\n"
                   for i, (name, params) in enumerate(requests, 1))
    output = subprocess.check_output([str(cli), "--config", str(config), "mcp"],
                                     env=env, input=body, text=True, encoding="utf-8", timeout=30)
    hello, listing, response = (json.loads(line)["result"] for line in output.splitlines())
    if hello["serverInfo"]["version"] != version:
        raise RuntimeError("MCP version does not match the workspace")
    tools = {t["name"]: t for t in listing["tools"]}
    if not tools["memory_evidence"]["annotations"]["readOnlyHint"]:
        raise RuntimeError("Expected read-only evidence lookup")
    if not {"order", "tail"}.issubset(tools["session_read"]["inputSchema"]["properties"]):
        raise RuntimeError("Missing session navigation options")
    if response.get("isError"):
        raise RuntimeError("MCP could not reach the restarted workspace")
    evidence = json.loads(response["content"][0]["text"])
    if (evidence["memory_id"] != memory_id or evidence["full_content"] != fact
            or evidence["gotcha"] != caution or evidence["incomplete_fields"]):
        raise RuntimeError("MCP evidence lost part of an explicit memory")
    print(f"Verified live MCP evidence and {len(tools)} tools")


def check(binary, directory, mcp_cli=None):
    config = directory / "config.yaml"
    env = {key: value for key, value in os.environ.items() if not key.startswith("AMEM_")}
    env.update(AMEM_PERSONAL_HOME=str(directory), AMEM_PERSONAL_DATA_DIR=str(directory / "data"))
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    config.write_text(json.dumps({
        "daemon": {"port": port}, "collector": {"enabled": False},
        "embedding": {"enabled": False}, "reranker": {"enabled": False}, "llm": {"enabled": False},
        "wiki": {"dir": str(directory / "wiki"), "git_versioning": False},
    }), encoding="utf-8")

    def cli(command):
        return subprocess.check_output([binary, "--config", config, command], env=env,
                                       text=True, encoding="utf-8", timeout=15)

    version = cli("--version").strip().removeprefix("amem ")
    with workspace(binary, config, env, port) as api:
        mode = api("mode")
        if mode["mode"] != "personal" or any(
            obj.get("version") != version for obj in (mode, api("health"), api("personal/settings"))
        ) or f"version={version} |" not in cli("status"):
            raise RuntimeError("Workspace and CLI versions disagree")
        fact = "Lighthouse launch checklist. " * 9 + "Check the beacon."
        caution = "Only after reviewing the checklist. " * 5 + "Wait for approval."
        record = api("remember", {"content": fact, "gotcha": caution, "scope": "project",
                                  "workspace_path": str(directory), "ingest_mode": "explicit",
                                  "keywords": ["lighthouse"], "source_agent": "release-check"})
    with workspace(binary, config, env, port) as api:
        result = api("recall", {"query": "lighthouse", "source_agent": "release-check",
                                "workspace_path": str(directory), "local_only": True})
        if record["memory_id"] not in {hit["memory_id"] for hit in result["memory_hits"]}:
            raise RuntimeError("Saved memory not recalled after restart")
        verify_mcp(mcp_cli or binary, config, env, version, record["memory_id"], fact, caution)
    print(f"Amem {version} workspace, CLI status and recall after restart verified")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="amem-workspace-") as tmp:
        check(Path(sys.argv[1]).resolve(), Path(tmp), sys.argv[2] if len(sys.argv) > 2 else None)
