use crate::config::{sha256_hex, workspace_hash};
use crate::engine::lexical::technical_anchors;
use crate::protocol::types::{GraphLink, GraphNode, GraphSnapshotResponse, SessionSummary};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn from_sessions(sessions: &[SessionSummary], limit: usize) -> GraphSnapshotResponse {
    let mut nodes = BTreeMap::new();
    let mut links = Vec::new();
    let mut topics = BTreeMap::<String, Vec<String>>::new();
    for session in sessions {
        let title = session.mission.trim();
        if title.is_empty() || crate::quality::is_noise(title) {
            continue;
        }
        if nodes.len() + 3 > limit {
            break;
        }
        let session_id = format!("local:session:{}", session.session_id);
        nodes.insert(
            session_id.clone(),
            node(&session_id, title, "local_session", Some(session)),
        );
        let harness_id = format!("local:harness:{}", session.agent_product);
        nodes
            .entry(harness_id.clone())
            .or_insert_with(|| node(&harness_id, &session.agent_product, "local_harness", None));
        link(&mut links, &harness_id, &session_id);
        if let (Some(path), Some(hash)) = (
            session.workspace_path.as_deref(),
            workspace_hash(session.workspace_path.as_deref()),
        ) {
            let project_id = format!("local:project:{hash}");
            let label = path
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty())
                .unwrap_or(path);
            nodes
                .entry(project_id.clone())
                .or_insert_with(|| node(&project_id, label, "local_project", None));
            link(&mut links, &project_id, &session_id);
        }
        let terms: BTreeSet<_> = technical_anchors(title)
            .into_iter()
            .filter(|term| term.len() > 3)
            .take(4)
            .collect();
        for term in terms {
            topics.entry(term).or_default().push(session_id.clone());
        }
    }
    let mut topics: Vec<_> = topics
        .into_iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .collect();
    topics.sort_by(|(a, left), (b, right)| right.len().cmp(&left.len()).then_with(|| a.cmp(b)));
    for (term, sessions) in topics.into_iter().take(12) {
        if nodes.len() >= limit {
            break;
        }
        let id = format!("local:topic:{}", sha256_hex(&term));
        nodes.insert(id.clone(), node(&id, &term, "local_topic", None));
        for session_id in sessions.into_iter().take(12) {
            link(&mut links, &id, &session_id);
        }
    }
    for link in &links {
        if let Some(node) = nodes.get_mut(&link.source) {
            node.degree += 1;
        }
        if let Some(node) = nodes.get_mut(&link.target) {
            node.degree += 1;
        }
    }
    GraphSnapshotResponse {
        nodes: nodes.into_values().collect(),
        links,
    }
}

fn node(id: &str, label: &str, scope: &str, session: Option<&SessionSummary>) -> GraphNode {
    GraphNode {
        id: id.into(),
        node_type: "cue".into(),
        label: crate::quality::redact(label).chars().take(90).collect(),
        layer: "hippocampus".into(),
        scope: Some(scope.into()),
        status: None,
        base_activation: if session.is_some() { 0.27 } else { 0.52 },
        degree: 0,
        browse_keyword: None,
        user_mentions: None,
        source_agent: session.map(|s| s.agent_product.clone()),
        source_session_id: session.map(|s| s.session_id.clone()),
        slug: None,
        valid_from: session.map(|s| s.last_active_at),
        valid_to: None,
    }
}

fn link(links: &mut Vec<GraphLink>, source: &str, target: &str) {
    links.push(GraphLink {
        source: source.into(),
        target: target.into(),
        edge_type: "contains".into(),
        weight: 0.40,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_points_preserve_provenance_and_project_boundaries() {
        let session = |id: &str, path: &str| SessionSummary {
            session_id: id.into(),
            agent_product: "qoder".into(),
            workspace_path: Some(path.into()),
            mission: "Review cache_config before deploying".into(),
            rolling_digest: String::new(),
            status: "idle".into(),
            last_active_at: 100,
        };
        let snapshot = from_sessions(
            &[
                session("q1", "D:/One/Engine"),
                session("q2", "D:/Two/Engine"),
            ],
            12,
        );
        assert_eq!(
            snapshot
                .nodes
                .iter()
                .filter(|node| node.scope.as_deref() == Some("local_project"))
                .count(),
            2
        );
        assert!(snapshot
            .nodes
            .iter()
            .any(|node| node.source_session_id.as_deref() == Some("q2")));
        assert!(snapshot
            .links
            .iter()
            .all(|link| [link.source.as_str(), link.target.as_str()]
                .iter()
                .all(|id| snapshot.nodes.iter().any(|node| node.id == *id))));
    }
}
