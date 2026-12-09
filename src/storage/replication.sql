CREATE TABLE IF NOT EXISTS sync_origins (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    machine_id TEXT NOT NULL,
    os_type TEXT NOT NULL,
    project_label TEXT,
    PRIMARY KEY(entity_type, entity_id)
);
CREATE TABLE IF NOT EXISTS sync_events (
    hub_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    machine_id TEXT NOT NULL,
    os_type TEXT NOT NULL,
    producer_seq INTEGER NOT NULL,
    payload TEXT NOT NULL,
    UNIQUE(machine_id, producer_seq)
);
CREATE TABLE IF NOT EXISTS sync_outbox (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    payload TEXT NOT NULL,
    workspace_path TEXT
);
CREATE TABLE IF NOT EXISTS sync_state (
    machine_id TEXT PRIMARY KEY,
    pushed INTEGER NOT NULL DEFAULT 0,
    pulled INTEGER NOT NULL DEFAULT 0,
    collector_enabled INTEGER NOT NULL DEFAULT 1
);
