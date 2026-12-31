-- 1. 多 Agent 会话身份表（Session Registry）
CREATE TABLE IF NOT EXISTS sessions (
    session_id        TEXT PRIMARY KEY,
    agent_product     TEXT NOT NULL,
    workspace_hash    TEXT,
    workspace_path    TEXT,
    mission           TEXT NOT NULL DEFAULT '',
    rolling_digest    TEXT NOT NULL DEFAULT '',
    status            TEXT NOT NULL DEFAULT 'active'
                      CHECK (status IN ('active', 'idle', 'closed')),
    started_at        INTEGER NOT NULL,
    last_active_at    INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sessions_status_active
    ON sessions(status, last_active_at DESC);

-- Compact search index for session names and project paths.
CREATE VIRTUAL TABLE IF NOT EXISTS session_names_fts USING fts5(
    entry, tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS session_names_insert AFTER INSERT ON sessions BEGIN
    INSERT INTO session_names_fts(rowid, entry) VALUES (
        new.rowid, new.session_id || ' ' || new.agent_product || ' ' ||
        replace(coalesce(new.workspace_path, ''), char(92), '/') || ' ' || new.mission
    );
END;

CREATE TRIGGER IF NOT EXISTS session_names_update
AFTER UPDATE OF agent_product, workspace_path, mission ON sessions
WHEN old.agent_product IS NOT new.agent_product OR old.workspace_path IS NOT new.workspace_path OR old.mission IS NOT new.mission BEGIN
    DELETE FROM session_names_fts WHERE rowid=old.rowid;
    INSERT INTO session_names_fts(rowid, entry) VALUES (
        new.rowid, new.session_id || ' ' || new.agent_product || ' ' ||
        replace(coalesce(new.workspace_path, ''), char(92), '/') || ' ' || new.mission
    );
END;

CREATE TRIGGER IF NOT EXISTS session_names_delete AFTER DELETE ON sessions BEGIN
    DELETE FROM session_names_fts WHERE rowid=old.rowid;
END;

INSERT INTO session_names_fts(rowid, entry)
SELECT s.rowid, s.session_id || ' ' || s.agent_product || ' ' ||
    replace(coalesce(s.workspace_path, ''), char(92), '/') || ' ' || s.mission
FROM sessions s WHERE NOT EXISTS (SELECT 1 FROM session_names_fts f WHERE f.rowid=s.rowid);

-- 2. 被动采集断点游标表（Ingest Cursors）
CREATE TABLE IF NOT EXISTS ingest_cursors (
    source_path       TEXT PRIMARY KEY,
    adapter_name      TEXT NOT NULL,
    session_id        TEXT REFERENCES sessions(session_id) ON DELETE SET NULL,
    byte_offset       INTEGER NOT NULL DEFAULT 0,
    file_sha256       TEXT,
    updated_at        INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS transcript_search_state (
    session_id  TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
    source_path TEXT NOT NULL,
    revision    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS transcript_search_rows (
    rowid INTEGER PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(session_id),
    turn_index INTEGER NOT NULL,
    role TEXT,
    UNIQUE(session_id, turn_index)
);

CREATE VIRTUAL TABLE IF NOT EXISTS session_turns_fts USING fts5(
    session_id UNINDEXED, turn_index UNINDEXED, body, tokenize='trigram'
);

CREATE TABLE IF NOT EXISTS claude_history_sources (
    session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
    source_path TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS opencode_sources (
    session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
    source_path TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS external_session_sources (
    session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
    adapter TEXT NOT NULL,
    source_path TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_external_session_sources_path ON external_session_sources(source_path);

CREATE INDEX IF NOT EXISTS idx_ingest_cursors_session ON ingest_cursors(session_id);

CREATE TABLE IF NOT EXISTS llm_response_cache (
    cache_key TEXT PRIMARY KEY,
    response_text TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_llm_response_cache_age ON llm_response_cache(created_at);

-- 3. 新皮层 Wiki 页面索引节点（Wiki Node）
CREATE TABLE IF NOT EXISTS wiki_pages (
    id                TEXT PRIMARY KEY,
    slug              TEXT NOT NULL UNIQUE,
    rel_path          TEXT NOT NULL UNIQUE,
    title             TEXT NOT NULL,
    compact_summary   TEXT NOT NULL,
    scope             TEXT NOT NULL CHECK (scope IN ('global', 'project', 'concept')),
    workspace_hash    TEXT,
    headings_json     TEXT NOT NULL DEFAULT '[]',
    content_sha256    TEXT NOT NULL,
    base_activation   REAL NOT NULL DEFAULT 0.4,
    updated_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_wiki_scope_ws ON wiki_pages(scope, workspace_hash);

-- 4. 海马体记忆节点（Memory Node）
CREATE TABLE IF NOT EXISTS memories (
    id                    TEXT PRIMARY KEY,
    compact_code          TEXT NOT NULL,
    compact_line          TEXT NOT NULL,
    raw_content           TEXT,
    content_sha256        TEXT NOT NULL,
    scope                 TEXT NOT NULL CHECK (scope IN ('global', 'project', 'session', 'ephemeral')),
    workspace_hash        TEXT,
    workspace_path        TEXT,
    source_agent          TEXT NOT NULL,
    source_session_id     TEXT REFERENCES sessions(session_id) ON DELETE SET NULL,
    ingest_mode           TEXT NOT NULL DEFAULT 'passive'
                          CHECK (ingest_mode IN ('passive', 'explicit')),
    importance            REAL NOT NULL DEFAULT 0.5,
    base_activation       REAL NOT NULL DEFAULT 0.0,
    access_count          INTEGER NOT NULL DEFAULT 1,
    last_accessed_at      INTEGER NOT NULL,
    created_at            INTEGER NOT NULL,
    updated_at            INTEGER NOT NULL,
    status                TEXT NOT NULL DEFAULT 'active'
                          CHECK (status IN ('active', 'compacted', 'consolidated', 'archived')),
    parent_memory_id      TEXT REFERENCES memories(id) ON DELETE SET NULL,
    consolidated_wiki_id  TEXT REFERENCES wiki_pages(id) ON DELETE SET NULL,
    valid_from            INTEGER,
    valid_to              INTEGER
);

CREATE INDEX IF NOT EXISTS idx_memories_validity
    ON memories(valid_from, valid_to);

CREATE UNIQUE INDEX IF NOT EXISTS idx_memories_dedup
    ON memories(content_sha256, scope, COALESCE(workspace_hash, ''));
CREATE INDEX IF NOT EXISTS idx_memories_status_scope_ws
    ON memories(status, scope, workspace_hash);
CREATE INDEX IF NOT EXISTS idx_memories_session
    ON memories(source_session_id, created_at DESC);

-- 5. 概念/关键词神经元节点（Cue Node）
CREATE TABLE IF NOT EXISTS cues (
    id                TEXT PRIMARY KEY,
    term              TEXT NOT NULL,
    norm_term         TEXT NOT NULL UNIQUE,
    kind              TEXT NOT NULL DEFAULT 'keyword'
                      CHECK (kind IN ('keyword', 'entity', 'tag')),
    embedding         BLOB,
    embedding_dim     INTEGER,
    embedding_model   TEXT,
    degree            INTEGER NOT NULL DEFAULT 0,
    embed_status      TEXT NOT NULL DEFAULT 'pending'
                      CHECK (embed_status IN ('pending', 'ready', 'failed')),
    created_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_cues_embed_status ON cues(embed_status);

-- 6. 突触连接边（Synapse Edge）
CREATE TABLE IF NOT EXISTS synapses (
    src_type          TEXT NOT NULL CHECK (src_type IN ('cue', 'memory', 'wiki')),
    src_id            TEXT NOT NULL,
    dst_type          TEXT NOT NULL CHECK (dst_type IN ('cue', 'memory', 'wiki')),
    dst_id            TEXT NOT NULL,
    edge_type         TEXT NOT NULL CHECK (edge_type IN (
                          'contains',
                          'synonym',
                          'co_occur',
                          'temporal',
                          'compacted_to',
                          'distilled_to',
                          'wikilink'
                      )),
    weight            REAL NOT NULL DEFAULT 0.5,
    co_activation_cnt INTEGER NOT NULL DEFAULT 1,
    updated_at        INTEGER NOT NULL,
    PRIMARY KEY (src_type, src_id, dst_type, dst_id, edge_type)
);

CREATE INDEX IF NOT EXISTS idx_synapses_src ON synapses(src_type, src_id);
CREATE INDEX IF NOT EXISTS idx_synapses_dst ON synapses(dst_type, dst_id);
CREATE INDEX IF NOT EXISTS idx_synapses_weight ON synapses(weight);

-- 7. 激活与强化日志（ACT-R 幂律时间衰减）
CREATE TABLE IF NOT EXISTS activation_logs (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    target_type       TEXT NOT NULL CHECK (target_type IN ('memory', 'wiki')),
    target_id         TEXT NOT NULL,
    source_agent      TEXT NOT NULL,
    source_session_id TEXT,
    event_type        TEXT NOT NULL CHECK (event_type IN ('create', 'recall', 'reinforce', 'penalize')),
    delta_weight      REAL NOT NULL DEFAULT 0.0,
    triggered_cues    TEXT,
    created_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_act_logs_target_time
    ON activation_logs(target_type, target_id, created_at DESC);

-- 8. FTS5 倒排索引（离线降级与关键词快速召回）
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    target_type UNINDEXED,
    target_id UNINDEXED,
    compact_text,
    tokenize = 'unicode61'
);
