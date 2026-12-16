"""Offline MCP follow-up checks against synthetic tickets and a temporary Codex transcript."""
import argparse
import json
from pathlib import Path
import subprocess
import time
from urllib.error import HTTPError

from sandbox import environment, isolated, remember


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def mcp(binary, root, name, *, expect_error=False, **arguments):
    init = dict(protocolVersion="2024-11-05", capabilities={},
                clientInfo=dict(name="evidence-check", version="1"))
    requests = [("initialize", init), ("tools/call", dict(name=name, arguments=arguments))]
    wire = "".join(json.dumps(dict(jsonrpc="2.0", id=i, method=m, params=p)) + "\n"
                   for i, (m, p) in enumerate(requests, 1))
    output = subprocess.check_output([binary, "--config", root / "config.yaml", "mcp"],
                                     env=environment(root), input=wire, encoding="utf-8", timeout=20)
    response = json.loads(output.splitlines()[-1])
    failed = "error" in response or response.get("result", {}).get("isError", False)
    require(bool(failed) == expect_error, (name, response))
    if not failed:
        text = response["result"]["content"][0]["text"]
        return text if name == "memory_recall" else json.loads(text)


def check_search(binary):
    with isolated(binary) as (temp, api, _):
        root = Path(temp)
        project = str(root / "a")
        ids = [remember(api, project, f"Atlaspilot delivery step {n} passed.", "fixture")
               for n in range(12)]
        foreign = remember(api, str(root / "b"), "Atlaspilot confidential delivery step.", "fixture")
        args = dict(query="atlaspilot", workspace_path=project, top_k=5)
        seen = []
        for expected in (5, 5, 2, 0):
            extras = dict(exclude_memory_ids=seen) if seen else {}
            answer = mcp(binary, root, "memory_recall", **args, **extras)
            found = [mid for mid in ids if mid in answer]
            require(len(found) == expected and set(found).isdisjoint(seen), (found, seen, answer))
            require(foreign not in answer and "confidential" not in answer, "scope leak")
            if not expected:
                require("No additional evidence" in answer, answer)
            seen.extend(found)
        for invalid in (None, "one", [""], [" spaced "], [23], ["x" * 257], ["id"] * 33):
            mcp(binary, root, "memory_recall", **args, exclude_memory_ids=invalid, expect_error=True)
            try:
                api("recall", dict(**args, exclude_memory_ids=invalid))
            except HTTPError as err:
                require(err.code in (400, 422), err.code)
            else:
                raise AssertionError("HTTP accepted an invalid exclusion")
        got = api("recall", dict(**args, exclude_memory_ids=[foreign, "unknown"] + 30 * [ids[0]]))
        result = {h["memory_id"] for h in got["memory_hits"]}
        require(len(result) == 5 and result <= set(ids[1:]), result)
        print("MCP returned 5 + 5 + 2 new tickets, then stopped. Scope and HTTP/MCP bounds passed.")


def check_chain(binary):
    """Each query uses a lead from the preceding evidence. Do not guess a missing owner."""
    with isolated(binary) as (temp, api, _):
        root = Path(temp)
        scope = dict(workspace_path=str(root / "one"))
        steps = [
            ("上次账单导出那个灰度是怎么回事", "账单导出的灰度规则记在蓝鲸清单里。"),
            ("蓝鲸清单 回滚开关", "蓝鲸清单由林工维护，回滚开关叫松塔。"),
            ("松塔开关 什么时候关闭", "松塔开关只在错误率连续五分钟超过百分之一时关闭。"),
        ]
        ids = [remember(api, scope["workspace_path"], text, "codex") for _, text in steps]
        foreign = remember(api, str(root / "two"), "松塔开关的阈值是百分之十五。", "codex")
        seen = []
        for (query, text), mid in zip(steps, ids):
            preview = mcp(binary, root, "memory_recall", **scope, query=query, top_k=1,
                          exclude_memory_ids=seen)
            require(mid in preview and foreign not in preview and "百分之十五" not in preview, preview)
            evidence = mcp(binary, root, "memory_evidence", **scope, memory_id=mid)
            require(evidence["full_content"] == text, evidence)
            seen.append(mid)
        gap = mcp(binary, root, "memory_recall", **scope, query="松塔开关由谁关闭",
                  top_k=1, exclude_memory_ids=seen)
        require("No additional evidence" in gap, gap)
        print("Three scoped Chinese follow-ups verified. The missing owner stayed unresolved.")


def write_fixture(logs, root):
    records = [dict(type="session_meta", payload=dict(cwd=str(root)))]
    for role, text in [("user", "Where should the lighthouse records stay?"),
                       ("assistant", "Store them in the local vault."),
                       ("user", "Keep the originals there until Friday."),
                       ("assistant", "I will keep those records locally.")]:
        part = dict(type="input_text" if role == "user" else "output_text", text=text)
        records.append(dict(type="response_item", payload=dict(type="message", role=role, content=[part])))
    (logs / "rollout-evidence.jsonl").write_text(
        "".join(json.dumps(row) + "\n" for row in records), encoding="utf-8")


def check_source(binary):
    with isolated(binary, codex_fixture=write_fixture) as (temp, api, _):
        root = Path(temp)
        session = "codex:rollout-evidence"
        target = dict(session_id=session, workspace_path=temp)
        deadline = time.monotonic() + 20
        while True:
            try:
                page = mcp(binary, root, "session_read", **target)
                break
            except AssertionError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(.4)
        turn = page["turns"][2]
        note = mcp(binary, root, "session_save_annotation", **target, confirm=True,
                   text="Keep the lighthouse originals locally until Friday.",
                   turn_index=turn["turn_index"], source_signature=turn["source_signature"])
        lookup = dict(memory_id=note["memory_id"], workspace_path=temp)
        evidence = mcp(binary, root, "memory_evidence", **lookup)
        require(evidence["source_status"] == "matched", evidence)
        for field, expected in (("read_cursor", turn), ("context_cursor", page["turns"][0])):
            read = mcp(binary, root, "session_read", **target, cursor=evidence[field])
            require(read["turns"][0]["turn_index"] == expected["turn_index"], read)
            cited = next(t for t in read["turns"] if t["turn_index"] == turn["turn_index"])
            require(cited["source_signature"] == evidence["source_signature"], cited)
        mcp(binary, root, "memory_evidence", memory_id=note["memory_id"],
            workspace_path=str(root / "foreign"), expect_error=True)
        path = root / "logs" / "rollout-evidence.jsonl"
        path.write_text(path.read_text(encoding="utf-8").replace("Friday", "Sunday"), encoding="utf-8")
        changed = mcp(binary, root, "memory_evidence", **lookup)
        require(changed["source_status"] == "changed", changed)
        require(not {"read_cursor", "context_cursor", "source_signature"}.intersection(changed), changed)
        print("The verified quote and preceding exchange round-tripped. Changed sources lost their cursors.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    executable = parser.parse_args().binary.resolve()
    check_search(executable)
    check_chain(executable)
    check_source(executable)
