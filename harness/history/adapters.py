"""Read local conversation records without opening profile credentials or tool transcripts."""
import io
import json
import re
import sqlite3
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path
from urllib.parse import unquote, urlparse


IGNORED_FOLDERS = {"tool-results", "file-history", "attachments", "debug-logs", "node_modules"}
META = {"session_meta", "session", "thread", "session-meta", "ai-title"}
VISIBLE_PARTS = {"text", "input_text", "output_text", "markdown", "message", "paragraph"}


def obj(value):
    return value if isinstance(value, dict) else {}


def parsed(value):
    if isinstance(value, (dict, list)):
        return value
    try:
        return json.loads(value)
    except (TypeError, ValueError, UnicodeError):
        return None


def time_seconds(value):
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return int(value / 1000) if value > 10_000_000_000 else int(value)
    if isinstance(value, str):
        try:
            return int(datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp())
        except (OSError, ValueError, OverflowError):
            return None
    return None


def workspace_value(value):
    if not isinstance(value, str) or not value.strip():
        return None
    if value.startswith("file:"):
        uri = urlparse(value)
        path = unquote(uri.path)
        return path[1:] if re.match(r"^/[A-Za-z]:/", path) else path
    return value


def text(value):
    if isinstance(value, str):
        return value
    if isinstance(value, list):
        return "\n".join(part for item in value if (part := text(item)))
    if isinstance(value, dict):
        purpose = value.get("type")
        if isinstance(purpose, str) and purpose not in VISIBLE_PARTS:
            return ""
        for name in ("text", "content", "message", "value", "parts"):
            if name in value and (result := text(value[name])):
                return result
    return ""


def clean(text_value):
    value = text_value.replace("\x00", "").strip()
    folded = value[:100].casefold()
    if not folded or folded.startswith((
        "<environment_context>", "<system-reminder>", "<developer>", "# agents.md instructions ",
        "chunk id:", "process exited with code ", "script completed\nwall time", "original token count:",
    )):
        return ""
    if value.startswith("{"):
        row = obj(parsed(value))
        if "chunk_id" in row and any(key in row for key in ("exit_code", "output", "wall_time_seconds")):
            return ""
    return value


@dataclass
class Session:
    agent: str
    key: str
    started_at: int
    updated_at: int
    title: str = ""
    workspace: str | None = None
    turns: list = field(default_factory=list)

    @classmethod
    def from_file(cls, agent, path, key=None):
        timestamp = int(path.stat().st_mtime)
        identifier = re.sub(r"(?i)\.(?:jsonl|ndjson|json|zst|zstd|db|sqlite)$", "", path.name)
        identifier = re.sub(r"(?i)\.(?:jsonl|ndjson|json)$", "", identifier)
        return cls(agent, key or identifier, timestamp, timestamp)

    def add(self, role, value, timestamp=None):
        if role not in ("user", "assistant"):
            return
        if not isinstance(value, str):
            value = text(value)
        value = clean(value)
        if not value:
            return
        stamp = time_seconds(timestamp)
        if stamp and stamp > 0:
            self.started_at = min(self.started_at, stamp)
            self.updated_at = max(stamp, self.updated_at)
        if self.turns and self.turns[-1]["role"] == role and self.turns[-1]["text"] == value:
            return
        self.turns.append({"role": role, "text": value, "timestamp": stamp})
        if role == "user" and not self.title:
            self.title = " ".join(value.split())[:140]


def records(path):
    with path.open("rb") as file:
        if path.suffix in (".zst", ".zstd"):
            import zstandard
            reader = zstandard.ZstdDecompressor().stream_reader(file, read_across_frames=True)
        else:
            reader = file
        with io.TextIOWrapper(reader, encoding="utf-8-sig", errors="replace") as lines:
            for line in lines:
                if row := obj(parsed(line)):
                    yield row


def discover(root, extensions):
    if not root.is_dir():
        return
    import os
    for folder, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d.lower() not in IGNORED_FOLDERS)
        for name in sorted(names):
            path = Path(folder) / name
            if path.suffix.lower() in extensions:
                yield path


def codex(path):
    session = Session.from_file("codex", path)
    fallback = Session.from_file("codex", path)
    for row in records(path):
        payload = obj(row.get("payload"))
        when = row.get("timestamp")
        tag = row.get("type")
        if tag in ("session_meta", "turn_context") and not session.workspace:
            session.workspace = workspace_value(payload.get("cwd"))
        if tag == "response_item" and payload.get("type") == "message":
            session.add(payload.get("role"), payload.get("content"), when)
        elif tag == "event_msg":
            event_role = {"user_message": "user", "agent_message": "assistant"}.get(payload.get("type"))
            if event_role:
                fallback.add(event_role, payload.get("message"), when)
    if not session.turns:
        session.turns, session.title = fallback.turns, fallback.title
        session.started_at = min(fallback.started_at, session.started_at)
    return session


def deepseek(path):
    session = Session.from_file("dsh", path)
    for row in records(path):
        tag = row.get("type")
        if tag == "session":
            session.key = str(row.get("id") or session.key)
            session.workspace = workspace_value(row.get("cwd"))
            session.started_at = time_seconds(row.get("createdAt")) or session.started_at
        role = {"user/message": "user", "assistant/message": "assistant"}.get(tag)
        if role:
            data = row.get("data")
            value = obj(data).get("content") or obj(data).get("message") or obj(data).get("text") or data
            session.add(role, value, row.get("time"))
    return session


def json_transcript(agent, path):
    session = Session.from_file(agent, path)
    file_key = session.key
    native_key = None
    for row in records(path):
        message = obj(row.get("message"))
        tag = row.get("type")
        if agent in ("workbuddy", "codebuddy", "claude-code") and native_key is None:
            native = row.get("sessionId")
            if isinstance(native, str) and native:
                native_key = native
                session.key = native if "subagents" not in path.parts else f"{native}/{file_key}"
        session.workspace = session.workspace or workspace_value(row.get("cwd") or message.get("cwd"))
        if tag in META:
            title = row.get("aiTitle") or row.get("title") or obj(row.get("meta")).get("title")
            if isinstance(title, str) and title.strip():
                session.title = title
        role = row.get("role") or message.get("role")
        if role and tag in (None, "user", "assistant", "message"):
            session.add(role, row.get("content") or message.get("content") or row.get("message"), row.get("timestamp") or row.get("time"))
    return session


def open_db(path):
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=1)
    db.row_factory = sqlite3.Row
    return db


def opencode(path):
    with open_db(path) as db:
        for row in db.execute("SELECT id,title,directory,time_created,time_updated FROM session ORDER BY time_created,id"):
            session = Session("opencode", row["id"], time_seconds(row["time_created"]) or 1,
                time_seconds(row["time_updated"]) or 1, row["title"] or "", workspace_value(row["directory"]))
            content = db.execute(
                "SELECT m.id,m.time_created,m.data,p.data AS part FROM message m "
                "LEFT JOIN part p ON p.message_id=m.id WHERE m.session_id=? ORDER BY m.time_created,m.id,p.time_created,p.id",
                [session.key])
            previous = None
            parts = []
            for item in content:
                if previous is not None and previous["id"] != item["id"]:
                    session.add(obj(parsed(previous["data"])).get("role"), parts, previous["time_created"])
                    parts = []
                if (part := obj(parsed(item["part"]))).get("type") == "text":
                    parts.append(part.get("text", ""))
                previous = item
            if previous is not None:
                session.add(obj(parsed(previous["data"])).get("role"), parts, previous["time_created"])
            if not session.turns:
                # V2 stores the visible message inline. Ignore tool/usage parts.
                for item in db.execute("SELECT * FROM session_message WHERE session_id=? ORDER BY id", [session.key]):
                    values = dict(item)
                    body = obj(parsed(values.get("data") or values.get("message") or values.get("content")))
                    session.add(values.get("role") or body.get("role"), body.get("parts") or body.get("content") or body.get("text"), values.get("time_created"))
            yield session


def cline(agent, path):
    session = Session.from_file(agent, path, key=path.parent.name)
    value = parsed(path.read_text(encoding="utf-8-sig"))
    for turn in value if isinstance(value, list) else []:
        turn = obj(turn)
        session.add(turn.get("role"), turn.get("content"), turn.get("timestamp") or turn.get("ts"))
    return session
