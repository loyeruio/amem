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
