CREATE TRIGGER IF NOT EXISTS edge_memory_created AFTER INSERT ON activation_logs
WHEN NEW.target_type = 'memory' AND NEW.event_type = 'create'
BEGIN
    INSERT INTO sync_outbox(payload, workspace_path)
    SELECT json_object('kind','memory','id',m.id,'code',substr(m.compact_code,1,128),
        'line',substr(m.compact_line,1,12000),'scope',m.scope,
        'agent',substr(m.source_agent,1,200),'session',substr(m.source_session_id,1,512),
        'created_at',m.created_at,'valid_from',m.valid_from,'valid_to',m.valid_to,
        'keywords',json(COALESCE((SELECT json_group_array(term) FROM
           (SELECT substr(value,1,128) AS term FROM json_each(NEW.triggered_cues)
            WHERE type='text' AND instr(value,char(0))=0 LIMIT 100)), '[]'))),
        m.workspace_path
      FROM memories m
     WHERE m.id=NEW.target_id AND m.scope IN ('project','global','session')
       AND NOT EXISTS (SELECT 1 FROM sync_origins WHERE entity_type='memory' AND entity_id=m.id);
END;

CREATE TRIGGER IF NOT EXISTS edge_session_created AFTER INSERT ON sessions
WHEN NOT EXISTS(SELECT 1 FROM sync_origins WHERE entity_type='session' AND entity_id=NEW.session_id)
BEGIN
    INSERT INTO sync_outbox(payload,workspace_path) VALUES (json_object('kind','session',
        'id',substr(NEW.session_id,1,512),'agent',substr(NEW.agent_product,1,200),
        'mission',substr(NEW.mission,1,2000),'digest',substr(NEW.rolling_digest,1,4000),
        'status',NEW.status,'started_at',NEW.started_at,'last_active_at',NEW.last_active_at), NEW.workspace_path);
END;

CREATE TRIGGER IF NOT EXISTS edge_session_changed AFTER UPDATE ON sessions
WHEN (OLD.mission<>NEW.mission OR OLD.rolling_digest<>NEW.rolling_digest OR OLD.status<>NEW.status)
 AND NOT EXISTS(SELECT 1 FROM sync_origins WHERE entity_type='session' AND entity_id=NEW.session_id)
BEGIN
    INSERT INTO sync_outbox(payload,workspace_path) VALUES (json_object('kind','session',
        'id',substr(NEW.session_id,1,512),'agent',substr(NEW.agent_product,1,200),
        'mission',substr(NEW.mission,1,2000),'digest',substr(NEW.rolling_digest,1,4000),
        'status',NEW.status,'started_at',NEW.started_at,'last_active_at',NEW.last_active_at), NEW.workspace_path);
END;

CREATE TRIGGER IF NOT EXISTS edge_memory_updated AFTER UPDATE ON memories
WHEN (OLD.compact_line<>NEW.compact_line OR OLD.scope<>NEW.scope OR OLD.status<>NEW.status
      OR COALESCE(OLD.valid_to,-1)<>COALESCE(NEW.valid_to,-1)
      OR ABS(OLD.base_activation-NEW.base_activation)>0.001)
 AND NEW.scope IN ('project','global','session')
 AND NOT EXISTS (SELECT 1 FROM sync_origins WHERE entity_type='memory' AND entity_id=NEW.id)
BEGIN
    INSERT INTO sync_outbox(payload, workspace_path) VALUES (json_object(
        'kind','memory_patch','id',NEW.id,'line',substr(NEW.compact_line,1,12000),
        'scope',NEW.scope,'status',NEW.status,'valid_to',NEW.valid_to,
        'base_activation',NEW.base_activation,'updated_at',NEW.updated_at), NEW.workspace_path);
END;
