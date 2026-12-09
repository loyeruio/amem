"""Adapters for observed, locally readable native conversation stores."""
import re
from collections import defaultdict
from pathlib import Path

from adapters import Session, clean, json_transcript, obj, open_db, parsed, records, text, time_seconds, workspace_value


def proto_fields(value):
    def varint(offset):
        number = 0
        for shift in range(0, 70, 7):
            byte = value[offset]
            offset += 1
            number |= (byte & 127) << shift
            if byte < 128:
                return number, offset
        raise ValueError("invalid varint")

    result = defaultdict(list)
    offset = 0
    try:
        while offset < len(value):
            number, offset = varint(offset)
            tag, wire = divmod(number, 8)
            if not tag:
                return {}
            if wire == 0:
                item, offset = varint(offset)
            elif wire == 2:
                size, offset = varint(offset)
                if offset + size > len(value):
                    return {}
                item = value[offset:offset + size]
                offset += size
            elif wire in (1, 5):
                size = 8 if wire == 1 else 4
                if offset + size > len(value):
                    return {}
                item = value[offset:offset + size]
                offset += size
            else:
                return {}
            result[tag].append(item)
        return result
    except (IndexError, ValueError, TypeError):
        return {}


def first_field(value, *path):
    for field in path:
        value = next(iter(proto_fields(value).get(field, [])), b"")
        if not isinstance(value, bytes):
            return b""
    return value


def antigravity(path, summaries):
    session = Session.from_file("antigravity", path)
    if summaries.is_file():
        with open_db(summaries) as summary:
            details = summary.execute(
                "SELECT title,last_modified_time,workspace_uris FROM conversation_summaries WHERE conversation_id=?",
                [path.stem],
            ).fetchone()
            if details:
                session.title = details["title"] or ""
                session.updated_at = time_seconds(details["last_modified_time"]) or session.updated_at
                workspaces = parsed(details["workspace_uris"])
                if isinstance(workspaces, list) and workspaces:
                    session.workspace = workspace_value(workspaces[0])
    with open_db(path) as conn:
        for row in conn.execute("SELECT step_type,step_payload FROM steps WHERE step_type IN (14,15) ORDER BY idx"):
            user = row["step_type"] == 14
            payload = row["step_payload"]
            body = first_field(payload, 19, 2) if user else first_field(payload, 20, 3)
            if user and not body:
                body = first_field(payload, 19, 3, 1)
            stamp = next(iter(proto_fields(first_field(payload, 5, 1)).get(1, [])), None)
            if body:
                session.add("user" if user else "assistant", body.decode("utf-8", errors="replace"), stamp)
    return session


def grok(path):
    session = Session.from_file("grok-build", path, key=path.parent.name)
    metadata = path.parent / "meta.json"
    if metadata.is_file():
        meta = obj(parsed(metadata.read_text(encoding="utf-8")))
        session.key = str(meta.get("sessionId") or session.key)
        session.title = meta.get("title") or ""
        session.started_at = time_seconds(meta.get("createdAtMs")) or session.started_at
        session.updated_at = time_seconds(meta.get("updatedAtMs")) or session.updated_at
        workspaces = meta.get("workspacePaths")
        if isinstance(workspaces, list) and workspaces:
            session.workspace = workspace_value(workspaces[0])
    with open_db(path) as conn:
        seen = set()
        for row in conn.execute("SELECT value FROM cursorDiskKV WHERE key LIKE 'agentKv:blob:%' ORDER BY rowid"):
            value = obj(parsed(row[0]))
            role = value.get("role")
            if role not in ("user", "assistant"):
                continue
            body = text(value.get("content"))
            identity = (role, body)
            if not body or identity in seen:
                continue
            seen.add(identity)
            session.add(role, body, value.get("timestamp") or value.get("createdAt"))
    return session


def cursor(path):
    with open_db(path) as conn:
        sessions = {}
        for row in conn.execute("SELECT key,value FROM cursorDiskKV WHERE key LIKE 'composerData:%'"):
            data = obj(parsed(row["value"]))
            key = str(data.get("composerId") or row["key"].split(":", 1)[-1])
            session = Session.from_file("cursor", path, key=key)
            session.title = data.get("name") or data.get("title") or ""
            session.started_at = time_seconds(data.get("createdAt")) or session.started_at
            session.updated_at = time_seconds(data.get("lastUpdatedAt")) or session.updated_at
            session.workspace = workspace_value(data.get("workspacePath") or data.get("cwd"))
            sessions[key] = session
        for row in conn.execute("SELECT key,value FROM cursorDiskKV WHERE key LIKE 'bubbleId:%' ORDER BY rowid"):
            _, key, _ = row["key"].split(":", 2)
            if key not in sessions:
                sessions[key] = Session.from_file("cursor", path, key=key)
            data = obj(parsed(row["value"]))
            role = {1: "user", 2: "assistant"}.get(data.get("type"))
            if role:
                sessions[key].add(role, data.get("text") or data.get("content"), data.get("createdAt") or data.get("timestamp"))
        yield from sessions.values()


def journal_set(root, key, payload, append):
    current = root
    try:
        for piece in key[:-1]:
            current = current[piece]
        last = key[-1]
        if append:
            target = current[last]
            if isinstance(target, list) and isinstance(payload, list):
                target.extend(payload)
        else:
            current[last] = payload
    except (IndexError, KeyError, TypeError):
        pass


def copilot(path):
    session = Session.from_file("copilot", path)
    data = {}
    for row in records(path):
        operation, key, payload = row.get("kind"), row.get("k"), row.get("v")
        if operation == 0 and isinstance(payload, dict):
            data = {"requests": payload.get("requests", []), "meta": {
                key: payload.get(key) for key in ("sessionId", "creationDate", "customTitle")
            }}
        elif isinstance(key, list) and key:
            # Only replay conversation and title mutations. Editing attachments
            # and tool context have their own journal records.
            if key[0] == "requests":
                if len(key) <= 2 or key[2] in ("message", "response"):
                    journal_set(data, key, payload, operation == 2)
            elif key == ["customTitle"]:
                data.setdefault("meta", {})["customTitle"] = payload
    meta = data.get("meta", {})
    session.key = str(meta.get("sessionId") or session.key)
    session.title = meta.get("customTitle") or ""
    session.started_at = time_seconds(meta.get("creationDate")) or session.started_at
    workspace_file = path.parent.parent / "workspace.json"
    if workspace_file.is_file():
        location = obj(parsed(workspace_file.read_text(encoding="utf-8-sig")))
        session.workspace = workspace_value(location.get("folder") or location.get("workspace"))
    for request in data.get("requests") or []:
        turn = obj(request)
        timestamp = turn.get("timestamp")
        session.add("user", text(turn.get("message")), timestamp)
        response = turn.get("response")
        if isinstance(response, list):
            part = []
            for fragment in response:
                if isinstance(fragment, str):
                    part.append(fragment)
                elif obj(fragment).get("kind") in ("markdownContent", "markdown", "text", None):
                    part.append(text(obj(fragment).get("value")))
            session.add("assistant", "\n".join(filter(None, part)), timestamp)
    return session


def trae_summary(path):
    key = "summary-" + path.stem.removeprefix("session_memory_")
    session = Session.from_file("trae", path, key=key)
    seen = set()
    for entry in records(path):
        intent = text(entry.get("intent"))
        outcome = text(entry.get("outcome"))
        actions = text(entry.get("actions"))
        learned = text(entry.get("learned"))
        body = "\n\n".join(
            f"{label}\n{value}" for label, value in (
                ("目标", intent), ("操作", actions), ("结果", outcome), ("经验", learned)
            ) if value.strip()
        )
        identity = entry.get("message_id") or body
        if not body or identity in seen:
            continue
        seen.add(identity)
        if not session.title:
            session.title = f"TRAE 自带会话摘要 · {intent}" if intent else "TRAE 自带会话摘要"
        session.add("assistant", "来源：TRAE 自带的会话摘要。\n\n" + body, entry.get("message_summary_time"))
    return session


def local_summary(agent, path):
    session = Session.from_file(agent, path, key="summary-" + path.stem)
    session.title = f"{path.stem} · 本地归档摘要"
    document = path.read_text(encoding="utf-8-sig")
    if document.strip():
        session.add("assistant", "来源：本地归档摘要。\n\n" + document)
    return session


def markdown_export(agent, path):
    session = Session.from_file(agent, path)
    markers = re.compile(
        r"(?mi)^#{1,5}\s+(?:\d+[.)]\s*)?(用户(?:消息)?|提问|user|you|助手(?:回复)?|AI(?: 回复)?|assistant|agent)\b[^\n]*\n"
    )
    document = path.read_text(encoding="utf-8-sig")
    parts = list(markers.finditer(document))
    for index, mark in enumerate(parts):
        role = "user" if mark.group(1).lower() in ("user", "you", "用户", "用户消息", "提问") else "assistant"
        end = parts[index + 1].start() if index + 1 < len(parts) else len(document)
        if body := clean(document[mark.end():end]):
            session.add(role, body)
    return session
