"""Discover and stream local Agent conversation history into Amem's existing stores."""
import argparse
import hashlib
import json
import os
import re
import sqlite3
import subprocess
import tempfile
from contextlib import nullcontext
from collections import Counter
from dataclasses import asdict
from pathlib import Path

from adapters import cline, codex, deepseek, discover, json_transcript, opencode
from native import antigravity, copilot, cursor, grok, local_summary, markdown_export, trae_summary

try:
    from zstandard import ZstdError
except ImportError:
    ZstdError = ImportError

ROOT = Path(__file__).resolve().parents[2]
PLAIN = {".jsonl", ".ndjson"}
COMPRESSED = {".zst", ".zstd"}


def mapped(roots, parse, extensions=PLAIN):
    for root in roots:
        for path in discover(root, extensions):
            yield path, lambda path=path: (parse(path),)


def sources(home):
    app = home / "AppData/Roaming"
    global_storage = app / "Code/User/globalStorage"
    antigravity_root = home / ".gemini/antigravity"
    grok_root = home / ".grok/agent-host-daemon"
    cursor_db = app / "Cursor/User/globalStorage/state.vscdb"

    def doubao():
        yield from mapped([home / "AppData/Local/Doubao/User Data/Default/.doubao/agent_mode/workspace"],
                          lambda path: json_transcript("doubao", path))
        yield from mapped([home / "Doubao/chats"], lambda path: local_summary("doubao", path), {".md"})

    def trae():
        yield from mapped([home / ".amem/imports/trae"], lambda path: markdown_export("trae", path), {".md"})
        for path in (home / ".trae-cn/memory/projects").glob("*/[0-9]*/session_memory_*.jsonl"):
            yield path, lambda path=path: (trae_summary(path),)

    def pi():
        roots = [home / ".pi/agent/sessions"]
        if home.resolve() == Path.home().resolve():
            roots.append(Path(os.getenv("PI_CODING_AGENT_DIR", str(ROOT / "harness/pi/agent"))) / "sessions")
        yield from mapped(dict.fromkeys(roots), lambda path: json_transcript("pi", path))

    def native_with_transcripts(agent, native_sources, transcript_root):
        yield from native_sources
        for path in discover(transcript_root, PLAIN):
            if "agent-transcripts" in path.parts:
                yield path, lambda path=path: (json_transcript(agent, path),)

    return {
        "codex": lambda: mapped([home / ".codex/sessions", home / ".codex/archived_sessions"], codex, PLAIN | COMPRESSED),
        "dsh": lambda: mapped([home / ".dsh/sessions", home / ".dsh/sessions.backup"], deepseek, PLAIN | COMPRESSED),
        "workbuddy": lambda: mapped([home / ".workbuddy/projects"], lambda p: json_transcript("workbuddy", p)),
        "claude-code": lambda: mapped([home / ".claude/projects"], lambda p: json_transcript("claude-code", p)),
        "codebuddy": lambda: mapped([home / ".codebuddy/projects"], lambda p: json_transcript("codebuddy", p)),
        "doubao": doubao,
        "antigravity": lambda: ((p, lambda p=p: (antigravity(p, antigravity_root / "conversation_summaries.db"),))
            for p in (antigravity_root / "conversations").glob("*.db")),
        "cursor": lambda: native_with_transcripts("cursor",
            ((p, lambda p=p: cursor(p)) for p in [cursor_db] if p.is_file()), home / ".cursor/projects"),
        "grok-build": lambda: native_with_transcripts("grok-build",
            ((p, lambda p=p: (grok(p),)) for p in (grok_root / "sessions").glob("*/*.sqlite")),
            grok_root / "projects"),
        "trae": trae,
        "copilot": lambda: ((p, lambda p=p: (copilot(p),))
            for p in (app / "Code/User/workspaceStorage").glob("*/chatSessions/*.jsonl")),
        "opencode": lambda: ((p, lambda p=p: opencode(p))
            for p in [home / ".local/share/opencode/opencode.db"] if p.is_file()),
        "cline": lambda: ((p, lambda p=p: (cline("cline", p),))
            for p in (global_storage / "saoudrizwan.claude-dev/tasks").glob("*/api_conversation_history.json")),
        "roo-code": lambda: ((p, lambda p=p: (cline("roo-code", p),))
            for p in (global_storage / "rooveterinaryinc.roo-cline/tasks").glob("*/api_conversation_history.json")),
        "pi": pi,
    }


def emit(report):
    print(json.dumps(report, ensure_ascii=False), flush=True)


def source_signature(files, parser_fingerprint):
    digest = hashlib.sha256()
    digest.update(parser_fingerprint)
    for path, _ in files:
        siblings = (path, path.with_name(path.name + "-wal"), path.with_name("meta.json"))
        for member in siblings:
            try:
                stat = member.stat()
            except FileNotFoundError:
                continue
            digest.update(os.fsencode(member.resolve()))
            digest.update(f":{stat.st_size}:{stat.st_mtime_ns}\n".encode("ascii"))
    return digest.hexdigest()


def checkpoint_files(agent, files):
    if agent != "codex":
        return {"all": files}
    groups = {}
    for path, read in files:
        match = re.search(r"([\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12})\.", path.name, re.I)
        key = match[1].lower() if match else "other"
        groups.setdefault(key, []).append((path, read))
    return groups


def database_identity(path):
    try:
        stat = path.stat()
    except FileNotFoundError:
        return None
    return [str(path.resolve()), stat.st_dev, stat.st_ino, getattr(stat, "st_birthtime_ns", 0)]


def run(args):
    available = sources(Path(args.profile))
    names = args.agents or list(available)
    unknown = set(names) - available.keys()
    if unknown:
        raise SystemExit("Unknown adapters: " + ", ".join(sorted(unknown)))
    checkpoint = args.checkpoint if not args.inventory and args.limit is None else None
    database = Path(os.getenv("AMEM_DATA_DIR", str(Path.home() / ".amem"))).expanduser() / "memory.db"
    saved = {}
    parser_fingerprint = hashlib.sha256()
    if checkpoint:
        for name in ("import_local.py", "adapters.py", "native.py"):
            parser_fingerprint.update(Path(__file__).with_name(name).read_bytes())
    fingerprint = parser_fingerprint.digest()
    if checkpoint and checkpoint.is_file():
        try:
            previous = json.loads(checkpoint.read_text(encoding="utf-8"))
            if database_identity(database) is not None and previous["database"] == database_identity(database):
                saved = previous["sources"]
        except (OSError, KeyError, ValueError, TypeError):
            pass
    failures = 0
    for name in names:
        files = sorted(available[name](), key=lambda entry: str(entry[0]).lower().replace("sessions.backup", "sessions~backup"))
        if args.limit:
            files = files[:args.limit]
        checkpoint_key = f"{Path(args.profile).resolve()}:{name}"
        pending = {}
        if checkpoint:
            groups = checkpoint_files(name, files)
            pending = {
                f"{checkpoint_key}:{key}": (entries, source_signature(entries, fingerprint))
                for key, entries in groups.items()
            }
            pending = {key: item for key, item in pending.items() if saved.get(key) != item[1]}
            if not pending:
                emit({"adapter": name, "phase": "unchanged", "files": len(files)})
                continue
            selected_paths = {path for entries, _ in pending.values() for path, _ in entries}
            old_count = len(files)
            files = [entry for entry in files if entry[0] in selected_paths]
            if len(files) < old_count:
                emit({"adapter": name, "phase": "unchanged", "files": old_count - len(files)})
        counts = Counter()
        seen = {}
        emit({"adapter": name, "phase": "reading", "files": len(files)})
        spool_file = nullcontext(None) if args.inventory else tempfile.TemporaryFile()
        with spool_file as spool:
            staged = {}
            for index, (path, read) in enumerate(files):
                try:
                    for session in read():
                        if not session.turns:
                            counts["empty"] += 1
                            continue
                        previous = seen.get(session.key, 0)
                        if previous >= len(session.turns):
                            counts["duplicates"] += 1
                            continue
                        seen[session.key] = len(session.turns)
                        if spool is not None:
                            line = json.dumps(asdict(session), ensure_ascii=False, separators=(",", ":"))
                            record = line.encode("utf-8", errors="replace") + b"\n"
                            staged[session.key] = (spool.tell(), len(record))
                            spool.write(record)
                        counts["sessions" if not previous else "expanded"] += 1
                        counts["turns"] += len(session.turns) - previous
                except (OSError, ValueError, UnicodeError, ImportError, sqlite3.Error, ZstdError) as error:
                    counts["errors"] += 1
                    emit({"adapter": name, "file": str(path), "error_type": type(error).__name__})
                if index % 30 == 29:
                    emit({"adapter": name, "phase": "progress", "files_seen": index + 1, **counts})
            imported = False
            if spool is not None:
                emit({"adapter": name, "phase": "committing", "sessions": len(staged)})
                imported = commit(args, spool, staged.values())
                failures += not imported
        failures += counts["errors"]
        if checkpoint and imported and not counts["errors"]:
            identity = database_identity(database)
            if identity is not None:
                for key, (entries, signature) in pending.items():
                    if source_signature(entries, fingerprint) == signature:
                        saved[key] = signature
                checkpoint.parent.mkdir(parents=True, exist_ok=True)
                temporary = checkpoint.with_name(f"{checkpoint.name}.{os.getpid()}.tmp")
                temporary.write_text(json.dumps({"database": identity, "sources": saved}), encoding="utf-8")
                temporary.replace(checkpoint)
        emit({"adapter": name, "phase": "finished", "files": len(files), **counts})
    return 1 if failures else 0


def commit(args, spool, records_to_write):
    command = [str(args.amem)]
    if args.config:
        command += ["--config", str(args.config)]
    with subprocess.Popen([*command, "history", "import"], cwd=ROOT, stdin=subprocess.PIPE,
                          creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)) as process:
        try:
            for offset, length in sorted(records_to_write):
                spool.seek(offset)
                process.stdin.write(spool.read(length))
            process.stdin.close()
        except BrokenPipeError:
            return False
        return process.wait() == 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", default=str(Path.home()))
    parser.add_argument("--amem", type=Path, default=ROOT / "target/release" / ("amem.exe" if os.name == "nt" else "amem"))
    parser.add_argument("--config", type=Path)
    parser.add_argument("--agents", nargs="+")
    parser.add_argument("--inventory", action="store_true")
    parser.add_argument("--limit", type=int)
    parser.add_argument("--checkpoint", type=Path, help="Skip unchanged adapters after a successful complete import")
    raise SystemExit(run(parser.parse_args()))
