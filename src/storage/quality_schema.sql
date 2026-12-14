CREATE TABLE IF NOT EXISTS memory_embeddings (
    memory_id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
    model_key TEXT NOT NULL,
    embedding BLOB NOT NULL CHECK (length(embedding) BETWEEN 4 AND 65536 AND length(embedding) % 4 = 0)
);

CREATE TABLE IF NOT EXISTS memory_replacements (
    old_memory_id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
    new_memory_id TEXT NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
    relation TEXT NOT NULL CHECK (relation IN ('update', 'conflict')),
    evidence TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    CHECK (old_memory_id != new_memory_id)
);

-- Reverse lookups must not lose an older decision as other projects grow.
CREATE INDEX IF NOT EXISTS idx_replacements_target ON memory_replacements(new_memory_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_replacements_conflict ON memory_replacements(new_memory_id) WHERE relation='conflict';

-- Local personal edits only. Nothing here feeds graph, search, MCP or replication.
CREATE TABLE IF NOT EXISTS local_wiki_edits (
    edit_id INTEGER PRIMARY KEY AUTOINCREMENT,
    wiki_id TEXT NOT NULL REFERENCES wiki_pages(id) ON DELETE CASCADE,
    workspace_hash TEXT NOT NULL,
    before_markdown TEXT NOT NULL,
    after_revision TEXT NOT NULL,
    review_hash TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_local_edits_page ON local_wiki_edits(wiki_id,workspace_hash,edit_id DESC);
