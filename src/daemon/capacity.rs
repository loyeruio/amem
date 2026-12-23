//! Run only against explicitly generated fixtures in target/unified-scale-*.
use super::{
    graph_json, handle_list_sessions, handle_peek_session, handle_recall, trim_graph_response,
    AppState, GraphQuery,
};
use crate::config::AppConfig;
use crate::daemon::telemetry::TelemetryHub;
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::embedding::reranker::RerankerClient;
use crate::engine::graph::NeuronGraph;
use crate::storage::sqlite::SqliteStore;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    routing::{get, post},
    Router,
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tower::ServiceExt;

fn state(path: &Path) -> AppState {
    let cfg = AppConfig::default();
    let store = SqliteStore::open(path).unwrap();
    let embedder = Arc::new(EmbeddingClient::new(cfg.embedding.clone()));
    let graph = NeuronGraph::from_snapshot(store.load_graph_snapshot(embedder.index()).unwrap());
    AppState {
        token: String::new(),
        graph: Arc::new(RwLock::new(graph)),
        store,
        embedder,
        llm: Arc::new(LlmClient::new(cfg.llm.clone())),
        reranker: Arc::new(RerankerClient::new(cfg.reranker.clone())),
        decision: Arc::new(crate::embedding::decision::DecisionClient::new(
            cfg.decision.clone(),
        )),
        cfg,
        telemetry: TelemetryHub::default(),
    }
}
async fn ask(app: Router, query: &str, workspace: &str, session: &str) -> Value {
    let body = json!({"query":query,"workspace_path":workspace,"session_id":session,"local_only":true,
        "source_agent":"bench","top_k":5,"include_session_excerpt":true});
    let response = app
        .oneshot(
            Request::post("/v1/recall")
                .header("Content-Type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success(), "{:?}", response.status());
    serde_json::from_slice(&to_bytes(response.into_body(), 2_097_152).await.unwrap()).unwrap()
}

#[tokio::test]
async fn scoped_peek_checks_the_session_and_attached_memories() {
    let s = state(Path::new(":memory:"));
    s.store
        .upsert_session(
            "one",
            "agent",
            Some("work/one"),
            Some("test mission"),
            Some("test digest"),
            "closed",
        )
        .unwrap();
    for (workspace, text) in [
        ("work/one", "expected evidence"),
        ("work/two", "separate evidence"),
    ] {
        s.store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "[PCDF]",
                compact_line: text,
                raw_content: text,
                scope: "project",
                workspace_path: Some(workspace),
                source_agent: "agent",
                source_session_id: Some("one"),
                ingest_mode: "explicit",
                importance: 0.5,
                keywords: &[],
            })
            .unwrap();
    }
    let app = Router::new()
        .route("/sessions", get(handle_list_sessions))
        .route("/sessions/:id", get(handle_peek_session))
        .route("/recall", post(handle_recall))
        .with_state(s);
    for (uri, status) in [
        (
            "/sessions/one?workspace_path=work/two",
            StatusCode::NOT_FOUND,
        ),
        (
            "/sessions/absent?workspace_path=work/one",
            StatusCode::NOT_FOUND,
        ),
        ("/sessions/one", StatusCode::BAD_REQUEST),
        (
            "/sessions/one?all_workspaces=true&workspace_path=work/two",
            StatusCode::BAD_REQUEST,
        ),
        ("/sessions/one?workspace_path=%20", StatusCode::BAD_REQUEST),
        ("/sessions?workspace_path=%20", StatusCode::BAD_REQUEST),
    ] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), status, "{uri}");
        let bytes = to_bytes(res.into_body(), 512).await.unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(
            !text.contains("mission") && !text.contains("digest") && !text.contains("evidence")
        );
    }
    for (uri, count) in [
        ("/sessions/one?workspace_path=work/one", 1),
        ("/sessions/one?all_workspaces=true", 2),
    ] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let v: Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 16384).await.unwrap()).unwrap();
        assert_eq!(v["session"]["rolling_digest"], "test digest");
        assert_eq!(v["recent_memories"].as_array().unwrap().len(), count);
        assert_eq!(v.to_string().contains("separate evidence"), count == 2);
    }
    let req = Request::post("/recall")
        .header("Content-Type", "application/json")
        .body(Body::from(
            r#"{"query":"test","top_k":0,"include_session_excerpt":true}"#,
        ))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(
        std::str::from_utf8(&to_bytes(res.into_body(), 128).await.unwrap())
            .unwrap()
            .contains("top_k")
    );
}

fn percentile(samples: &[u128], p: usize) -> u128 {
    samples[(samples.len() * p).div_ceil(100) - 1]
}

#[test]
fn graph_budget_keeps_complete_endpoints_when_text_is_escaped() {
    let text = "\u{0001}界".repeat(160);
    let nodes = (0..1200)
        .map(|i| json!({"id":i.to_string(),"label":text,"source_agent":text}))
        .collect::<Vec<_>>();
    let mut view = json!({"bounded":true,"nodes":nodes,"links":[{"source":"0","target":"1199"},{"source":"0","target":"1"}]});
    trim_graph_response(&mut view).unwrap();
    assert!(serde_json::to_vec(&view).unwrap().len() <= 2_097_152);
    assert!(view["nodes"].as_array().unwrap().len() < 1200);
    assert!(view["links"]
        .as_array()
        .unwrap()
        .iter()
        .all(|l| l["target"] == "1"));
    assert!(!GraphQuery {
        scope: "all".into(),
        workspace: Some(" ".into()),
        ..Default::default()
    }
    .valid());
}
fn metrics(name: &str, mut times: Vec<u128>, hits: usize) -> bool {
    times.sort_unstable();
    println!(
        "BENCH {}",
        json!({"name":name,"n":times.len(),"hits":hits,"p50_us":percentile(&times,50),
        "p95_us":percentile(&times,95),"p99_us":percentile(&times,99),"max_us":times.last()})
    );
    hits == times.len() && percentile(&times, 95) <= 250_000
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "capacity fixture required"]
async fn capacity_gate() {
    let total: usize = std::env::var("AMEM_SCALE").unwrap().parse().unwrap();
    let target = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .canonicalize()
        .unwrap();
    let dir = Path::new(&std::env::var_os("AMEM_CAPACITY_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert_eq!(dir.parent(), Some(target.as_path()));
    assert!(dir
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("unified-scale-"));
    let file = dir.join(format!("{total}.sqlite"));
    assert!(file.is_file() && file.with_extension("ready").exists());
    let t = Instant::now();
    let s = state(&file);
    let paged = s.store.paged().unwrap();
    println!(
        "BENCH {}",
        json!({"nodes":total,"startup_ms":t.elapsed().as_millis(),"paged":paged})
    );
    if total >= 100_000 {
        assert!(paged);
        assert!(s.graph.read().unwrap().mem_meta.is_empty());
    }
    let app = Router::new()
        .route("/v1/recall", axum::routing::post(handle_recall))
        .with_state(s.clone());
    let mem = total.min(10_000_000) * 45 / 100;
    let mut ok = true;
    if total >= 15_000_000 {
        // These ten-million-index lookups cannot be answered by FTS on the memory body.
        let mut times = vec![];
        let mut hits = 0;
        for i in 0..101 {
            let key = 5_000_000 - (i * 49157 % 5_000_000);
            let target = (key - 1) % mem + 1;
            let workspace = if target % 2 == 1 {
                "capacity/A"
            } else {
                "capacity/B"
            };
            let t = Instant::now();
            let v = ask(app.clone(), &format!("extra{key:08}"), workspace, "reader").await;
            let dt = t.elapsed().as_micros();
            if i != 0 {
                times.push(dt);
                hits += usize::from(v["memory_hits"][0]["memory_id"] == format!("m{target:08}"));
            }
        }
        ok &= metrics("ten_million_cues", times, hits);
    }
    if total == 20_500_000 {
        let cities = [
            "上海", "北京", "成都", "重庆", "深圳", "广州", "杭州", "南京", "武汉", "西安",
        ];
        let items = [
            "陶瓷", "玻璃", "鲜花", "家具", "水果", "手机", "茶叶", "相机", "图书", "电脑",
        ];
        let mut times = vec![];
        let mut hits = 0;
        for i in 0..100 {
            let n = (i * 73) % 100;
            let query = format!("{}的{}破损怎么赔偿？", cities[n / 10], items[n % 10]);
            let t = Instant::now();
            let v = ask(app.clone(), &query, "capacity/A", "reader").await;
            times.push(t.elapsed().as_micros());
            let rows = &v["memory_hits"];
            let pass = rows[0]["memory_id"] == format!("z{:08}", n * 2 + 1);
            if !pass && i < 5 {
                println!(
                    "MISS {query} first={} terms={:?}",
                    rows[0]["compact_line"],
                    crate::engine::lexical::lookup_terms(&query)
                );
            }
            assert!(rows
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["workspace_path"] == "capacity/A"));
            assert!(!serde_json::to_string(&s.telemetry.latest_traces()[0])
                .unwrap()
                .contains("到店核验"));
            hits += usize::from(pass);
        }
        ok &= metrics("ten_million_context", times, hits);
        let mut times = vec![];
        let mut hits = 0;
        for batch in 0..10 {
            let mut pending = vec![];
            for j in 0..10 {
                let n = ((batch * 10 + j) * 37) % 100;
                let query = format!("{}的{}破损怎么赔偿？", cities[n / 10], items[n % 10]);
                let router = app.clone();
                pending.push(tokio::spawn(async move {
                    let t = Instant::now();
                    let v = ask(router, &query, "capacity/A", "reader").await;
                    let dt = t.elapsed().as_micros();
                    assert!(!v.to_string().contains("到店核验"));
                    (
                        dt,
                        v["memory_hits"][0]["memory_id"] == format!("z{:08}", n * 2 + 1),
                    )
                }));
            }
            for p in pending {
                let (dt, pass) = p.await.unwrap();
                times.push(dt);
                hits += usize::from(pass);
            }
        }
        ok &= metrics("concurrent_zh", times, hits);
    }
    for name in ["keyword", "context", "negative", "concurrent"] {
        let mut times = vec![];
        let mut hits = 0;
        let parallel = if name == "concurrent" { 10 } else { 1 };
        for batch in 0..(100 / parallel + 1) {
            let mut pending = vec![];
            for j in 0..parallel {
                let i = (batch * parallel + j) * 7919 % (mem / 2) * 2 + 1;
                let app = app.clone();
                pending.push(tokio::spawn(async move {
                    let (query, workspace, expected) = match name {
                        "keyword" => (format!("case{i:08}"), "capacity/A", i),
                        // c1 intentionally links both projects, use a single-project cue here.
                        "negative" => (format!("case{:08}", i.max(3)), "capacity/B", 0),
                        _ => (
                            format!("batch{:08} export page filter", i.div_ceil(2)),
                            if i % 4 == 1 {
                                "capacity/A"
                            } else {
                                "capacity/B"
                            },
                            if i % 4 == 1 { i } else { i + 1 },
                        ),
                    };
                    let t = Instant::now();
                    let v = ask(app, &query, workspace, "reader").await;
                    let elapsed = t.elapsed().as_micros();
                    let rows = v["memory_hits"].as_array().unwrap();
                    assert!(
                        rows.iter().all(|r| r["workspace_path"] == workspace),
                        "scope leak"
                    );
                    if let Some(excerpts) = v["session_excerpts"].as_array() {
                        assert!(excerpts.iter().all(|r| r["workspace_path"] == workspace));
                    }
                    let pass = if expected == 0 {
                        rows.is_empty()
                    } else {
                        rows.first()
                            .is_some_and(|r| r["memory_id"] == format!("m{expected:08}"))
                    };
                    if !pass && batch <= 2 {
                        println!("MISS {query} expected={expected} rows={:?}", rows.first());
                    }
                    (elapsed, pass)
                }));
            }
            for p in pending {
                let (dt, pass) = p.await.unwrap();
                if batch > 0 {
                    times.push(dt);
                    hits += usize::from(pass);
                }
            }
        }
        ok &= metrics(name, times, hits);
    }
    for (name, query) in [
        ("preview", "{\"scope\":\"all\",\"limit\":800}"),
        (
            "machine",
            "{\"scope\":\"all\",\"limit\":800,\"machine\":\"one\"}",
        ),
        (
            "unknown_machine",
            "{\"scope\":\"all\",\"limit\":800,\"machine\":\"missing\"}",
        ),
    ] {
        let q: GraphQuery = serde_json::from_str(query).unwrap();
        let mut times = vec![];
        for i in 0..21 {
            let t = Instant::now();
            let response = graph_json(&s, &q, true, None).unwrap();
            let len = serde_json::to_vec(&response).unwrap().len();
            if i > 0 {
                times.push(t.elapsed().as_micros());
            }
            let nodes = response["nodes"].as_array().unwrap();
            let links = response["links"].as_array().unwrap();
            if i == 0 {
                println!(
                    "BENCH {}",
                    json!({"view":name,"bytes":len,"nodes":nodes.len(),"links":links.len()})
                );
            }
            assert_eq!(nodes.is_empty(), name == "unknown_machine");
            if name == "preview" {
                assert!(!links.is_empty());
            }
            assert!(nodes.len() <= 800 && len <= 2_097_152 && links.len() <= 3200);
            let ids = nodes
                .iter()
                .map(|n| n["id"].as_str().unwrap())
                .collect::<std::collections::HashSet<_>>();
            assert!(links
                .iter()
                .all(|l| ids.contains(l["source"].as_str().unwrap())
                    && ids.contains(l["target"].as_str().unwrap())));
            if name == "machine" {
                assert!(nodes.iter().any(|n| n["origin_machine_id"] == "one"));
                assert!(nodes
                    .iter()
                    .all(|n| n["node_type"] != "memory" || n["origin_machine_id"] == "one"));
            }
        }
        ok &= metrics(name, times, 20);
    }
    let mut q = GraphQuery {
        scope: "all".into(),
        limit: 0,
        ..Default::default()
    };
    let response = graph_json(&s, &q, true, None).unwrap();
    if paged {
        assert!(response["bounded"] == true && response["nodes"].as_array().unwrap().len() <= 1200);
    }
    q.q = Some(format!("case{:08}", mem - 1));
    let focus = graph_json(&s, &q, true, None).unwrap();
    assert!(focus["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == format!("memory:m{:08}", mem - 1)));
    if paged {
        let filtered = graph_json(
            &s,
            &GraphQuery {
                scope: "hippocampus".into(),
                workspace: Some("capacity/A".into()),
                focus: Some("memory:m00000002".into()),
                limit: 800,
                ..Default::default()
            },
            false,
            None,
        )
        .unwrap();
        assert!(filtered["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["id"] != "memory:m00000002" && n["id"] != "cue:c00000002"));
        let t = Instant::now();
        let dense = graph_json(
            &s,
            &GraphQuery {
                scope: "all".into(),
                limit: 32,
                focus: Some("cue:c00000001".into()),
                ..Default::default()
            },
            false,
            None,
        )
        .unwrap();
        assert_eq!(dense["nodes"][0]["id"], "cue:c00000001");
        assert!(
            dense["nodes"].as_array().unwrap().len() <= 32
                && dense["links"].as_array().unwrap().len() <= 128
        );
        println!(
            "BENCH {}",
            json!({"dense_focus_us": t.elapsed().as_micros(),"nodes":dense["nodes"].as_array().unwrap().len()})
        );
        ok &= language_gate(&s, app).await;
    }
    assert!(ok, "at least one gate failed");
}

// Add a small, fixed workload after measuring the exact-size graph. Use production writes
// so the tests cover segmentation and actual session excerpts as well as retrieval.
async fn language_gate(s: &AppState, app: Router) -> bool {
    let a = "capacity/A";
    let cases = [
        (
            "工单列表的导出要保留筛选条件，修复翻页后只导出当前页的问题。",
            "为什么工单翻页后导出还要带上筛选条件？",
        ),
        (
            "把登录验证码的有效期改成五分钟，过期后必须重新发送。",
            "登录时的验证码多久会过期？",
        ),
        (
            "退款到账后订单才可以关闭，避免重复发起退款。",
            "订单什么时候能关闭，和退款到账有关吗？",
        ),
        (
            "批量上传图片时先压缩，再生成缩略图，避免超时。",
            "批量上传为什么要先压缩图片？",
        ),
        (
            "购物车和结算页统一使用优惠券抵扣后的实付金额。",
            "购物车里的优惠券是怎么抵扣的？",
        ),
        (
            "手机端的日历按本地时区展示会议，解决跨天的日期错误。",
            "手机日历里跨天的会议要用哪个时区？",
        ),
        (
            "发票抬头变更后需要重新提交审核，不能复用上次的结果。",
            "修改发票抬头还需要重新审核吗？",
        ),
        (
            "邮件通知发送失败后延迟重试，最多重试三次。",
            "邮件通知失败会重试多少次？",
        ),
        (
            "库存预警按仓库设置阈值，各仓库独立计算剩余数量。",
            "每个仓库的库存预警阈值能单独设吗？",
        ),
        (
            "离线编辑的草稿在网络恢复时只上传一次，避免重复保存。",
            "网络恢复后怎么避免离线草稿重复上传？",
        ),
    ];
    s.store
        .upsert_session(
            "A",
            "agent",
            Some(a),
            Some("排查导出"),
            Some("已检查工单列表在翻页后的筛选与导出结果。"),
            "closed",
        )
        .unwrap();
    let put = |text: &str, scope: &str, workspace: &str, session: &str| {
        s.store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "[PCDF]",
                compact_line: text,
                raw_content: text,
                scope,
                workspace_path: Some(workspace),
                source_agent: "agent",
                source_session_id: Some(session),
                ingest_mode: "explicit",
                importance: 0.5,
                keywords: &[],
            })
            .unwrap()
            .memory_id
    };
    let ids: Vec<_> = cases
        .iter()
        .map(|(text, _)| put(text, "project", a, "A"))
        .collect();
    for i in 0..80 {
        put(
            &format!("其他工作区保密材料{i} {}", cases[0].0),
            "project",
            "capacity/B",
            "B",
        );
    }
    let private = put("海棠专属暗号只允许本会话查看。", "session", a, "A");
    let hidden = ask(app.clone(), "海棠专属暗号", a, "reader").await;
    assert!(!hidden.to_string().contains(&private));
    assert!(!serde_json::to_string(&s.telemetry.latest_traces()[0])
        .unwrap()
        .contains(&private));
    let own = ask(app.clone(), "海棠专属暗号", a, "A").await;
    assert_eq!(own["memory_hits"][0]["memory_id"], private);
    let mut hits = 0;
    let mut times = vec![];
    for i in 0..100 {
        let index = i % cases.len();
        let t = Instant::now();
        let v = ask(app.clone(), cases[index].1, a, "reader").await;
        times.push(t.elapsed().as_micros());
        let result = &v["memory_hits"][0]["memory_id"];
        if result == &ids[index] {
            hits += 1;
            // The fixture shares a single digest across unrelated queries.
            // Always verify provenance. Only actual progress may occupy a slot.
            assert_eq!(v["memory_hits"][0]["source_session_id"], "A");
            if index == 0 {
                assert_eq!(v["session_excerpts"][0]["session_id"], "A");
            }
            if let Some(excerpts) = v["session_excerpts"].as_array() {
                assert!(excerpts.iter().all(|e| e["session_id"] == "A"
                    && e["rolling_digest"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty())));
            }
        } else if i < 10 {
            println!("MISS zh={index} result={result}");
        }
        assert!(!v.to_string().contains("其他工作区保密材料"));
        assert!(!serde_json::to_string(&s.telemetry.latest_traces()[0])
            .unwrap()
            .contains("其他工作区保密材料"));
    }
    let ok = metrics("zh_context", times, hits);
    // The task name occurs only in the mission. Neither memory text nor query contains the other.
    // The same name on a different project must not win even when its session is more recent.
    let mission = "结算流程改版评审";
    let mut target = String::new();
    for (session, workspace, text) in [
        ("from-a", a, "收货凭证改为在签收后保留三个月，已完成核对。"),
        (
            "from-b",
            "capacity/B",
            "其他工作区保密材料，登记表单单独存放。",
        ),
    ] {
        s.store
            .upsert_session(
                session,
                "agent",
                Some(workspace),
                Some(mission),
                Some(text),
                "closed",
            )
            .unwrap();
        let id = put(text, "project", workspace, session);
        if workspace == a {
            target = id;
        }
    }
    let mut times = vec![];
    let mut hits = 0;
    for _ in 0..100 {
        let t = Instant::now();
        let v = ask(app.clone(), "请接手「结算流程改版评审」", a, "reader").await;
        times.push(t.elapsed().as_micros());
        let hit = &v["memory_hits"][0];
        hits += usize::from(
            hit["memory_id"] == target
                && hit["triggered_by"].to_string().contains("project_handoff")
                && v["session_excerpts"][0]["session_id"] == "from-a",
        );
        assert!(!v.to_string().contains("其他工作区保密材料"));
    }
    metrics("handoff", times, hits) && ok
}
