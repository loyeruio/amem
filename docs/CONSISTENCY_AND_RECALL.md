# First reads after writes and evidence coverage at five

[Next experiment · Following missing evidence](EVIDENCE_FOLLOWUP.md) · [按需追查](EVIDENCE_FOLLOWUP.md#中文速览)

A fresh write was visible on **768 of 768 immediate lookups** across three runs. With full local model indexing and deep search, **53 of 384** English questions requiring two to five supporting turns had all their evidence in the first five results. The previous build completed 40. Most of the gain came from questions with two supporting turns.

## 中文速览

旧版一轮连续写入 256 条，第一次查漏掉了 33 条。新版把各个写入入口的图刷新统一起来，三轮共 768 次首次查询全部命中，24 次星图检查和 768 次并发批量写入后的查询也都通过。每次读取都在同一服务里完成，没有等待、重启或补查。

同一批 384 道需要多条证据的问题，关闭模型时新旧版都找齐 40 道。启用深搜和本地模型后，每个库只整理一次能找齐 51 道，补齐全部向量后找齐 53 道。完整向量对照中新增 14 道，丢掉 1 道。四到五条证据的 78 道仍全部缺证。重排请求从 456 次增至 1,524 次，深搜保持按需开启。评测只检查英文原话的检索覆盖，无法据此判断最终回答是否正确，也没有验证中文多跳推理。

## First-read checks

The [previous build](https://github.com/loyeruio/amem/tree/a343fab99deeda2f72f09f954c5b2ec57a3e8f3d) and [tested source](https://github.com/loyeruio/amem/tree/6ce1b26524a7524966adba3275237d3c3f840495) both identify as 0.1.8 on the benchmark branch. Each run used a fresh, isolated Windows x64 release daemon with models off. A unique ticket ID had to retrieve exactly its own record. Graph checks used separate writes. Six workers wrote a batch, then queried it in parallel. No sleeps, retries or restarts occurred between writes and checks.

| Run | First recall | First graph read | After concurrent batch |
| --- | ---: | ---: | ---: |
| Previous, short run | 64/64 | 8/8 | 64/64 |
| Previous, longer run | 223/256 | 7/8 | 256/256 |
| New, each of three runs | 256/256 | 8/8 | 256/256 |

The previous failure depended on scheduling. The counts describe one reproduction and cannot establish a steady failure rate. Unit tests also held a snapshot build open during a commit and simulated a failed load followed by 12 readers.

A separate offline run grew a temporary store to each size below. At each point we repeated 40 cycles of one acknowledged ticket write, one immediate query and one repeat query. All returned the expected record. The first eligible read can pay for rebuilding the resident graph. The paged path uses bounded reads. Different storage modes and overlapping jobs make these timings unsuitable for extrapolation.

| Starting records | First read p95, ms | Repeat p95, ms |
| ---: | ---: | ---: |
| 500 | 34.5 | 25.6 |
| 3,000 | 75.1 | 27.8 |
| 6,000 | 27.6 | 27.5 |
| 12,050 | 28.5 | 27.5 |

## What changed

**A completed write has a clear visibility point.** The previous service queued separate graph builds. A search could run before a refresh, and an older build could replace a newer one. The [graph coordinator](../src/engine/graph/refresh.rs) tracks the version requested after a commit and the version already published. A reader that sees a gap waits for a single publisher. The publisher records the version before reading SQLite, builds outside the graph write lock and swaps the graph. A commit during the build remains pending. Failed builds also stay pending. Vector patches share that publication order.

This covers successful explicit writes followed by eligible reads in the same daemon. Scope, validity, filters, ranking and limits still apply. Large stores read bounded pages. Direct changes from a different process and the time it takes a collector to discover new files are outside this guarantee.

**One strong match can leave a question half answered.** [Deep recall](../src/engine/spreading.rs) now separates the number of candidates compared from the number returned. For eligible project questions requesting several results, the ranker can compare up to ten direct memory matches. When compatible stored vectors exist, [whole-memory similarity](../src/engine/semantic.rs) can suggest supporting records even after a confident first hit. Project, time and visibility checks happen before taking the nearest eight. These suggestions share eight verification slots with other unconfirmed memories. A vector-only match must pass the reranker. If verification fails, the unverified match stays out.

The extra path requires `deep_search`, a project scope and a configured reranker. Finding vector candidates also requires a configured embedding model. Local-only requests, exact keywords, technical anchors, single-result requests and existing handoff matches skip this expansion. MCP keeps deep search off by default. When enabled, a remote provider can receive more queries and candidate text, with additional cost. The service does not automatically re-embed a user's library.

The cache uses existing SQLite embeddings matching the current model and dimension. Quantized components are capped at 16 MiB per graph, excluding keys and container overhead. Old and new graphs can coexist during a swap. The paged path can only compare vectors inside its selected working set.

## LoCoMo results

We ran the [pinned English inputs and independent BM25 control](BENCHMARKS.md#inputs-and-controls) against both binaries with the same runner. Each conversation had its own temporary database. The 5,882 speaker-prefixed turns produced 5,880 distinct memories. Scoring used the first five memory results. No Wiki, raw transcript fallback, generated summaries or answer grading took part. Any counts a question with at least one labeled turn. Complete requires every labeled turn. Twenty-one questions requiring more than five turns cannot be completed at this budget.

Both builds restarted after ingestion for identical model setup and a settled snapshot. Only the first-read tests above measured immediate visibility. The two local MiniLM models used the [same pinned revisions](../scripts/bench/minilm.py). One consolidation per database indexed 240 whole memories in total. The separate full-index experiment repeated consolidation with compaction and distillation off until all 5,880 were indexed. Repeated consolidation can also update activation. Compare the two builds within each setup.

| Setup | Any / 1,527 | Complete / 1,527 | Mean recall | MRR | Multi any / 384 | Multi complete / 384 | Multi turns / 1,024 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Previous offline | 937 | 750 | 54.62% | .484 | 215 | 40 | 301 |
| New offline | 938 | 751 | 54.69% | .484 | 215 | 40 | 301 |
| Previous deep, 240 | 936 | 750 | 54.64% | .499 | 214 | 40 | 301 |
| New deep, 240 | 988 | 803 | 58.14% | .543 | 225 | 51 | 330 |
| Previous deep, 5,880 | 937 | 751 | 54.70% | .499 | 214 | 40 | 301 |
| New deep, 5,880 | 1,010 | 820 | 59.42% | .550 | 231 | 53 | 341 |

The BM25 control returned at least one labeled turn on 764 questions and all on 632. Reversing insertion order on the new offline build gave 937 any, 750 complete and 40 multi complete. A one-question difference offline is within the observed variation. None of these runs reported degraded retrieval.

### Gains and losses

| Required turns | Questions | Previous complete, full index | New complete, full index | Newly complete | Newly incomplete |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 1,122 | 711 | 767 | 68 | 12 |
| 2 | 226 | 37 | 49 | 13 | 1 |
| 3 | 80 | 3 | 4 | 1 | 0 |
| 4 | 58 | 0 | 0 | 0 | 0 |
| 5 | 20 | 0 | 0 | 0 | 0 |

With a full index, 153 of the 384 multi-evidence questions had no hit and 178 had partial evidence. The number of recovered turns rose on 44 questions and fell on 10. With 240 indexed memories, 12 questions became complete and one became incomplete. Development used conv-26, conv-30 and conv-41. With full indexing those groups went from 11 to 18 complete out of 90. The other seven groups went from 29 to 35 out of 294. This is a repeated public benchmark with previous aggregate results already known.

Three examples use one-based question numbers from the [pinned data](https://github.com/snap-research/locomo/blob/3eb6f2c585f5e1699204e3c3bdf7adc5c28cb376/data/locomo10.json). With full indexing, Maria's yoga practices (conv-41 #34) went from one of three to three of three. Jolene learning the console (conv-48 #74) went from zero of two to two of two. Calvin's creative process (conv-50 #55) fell from two of two to one.

### Cost and limits

| Setup | Embedding requests including preparation | Reranking requests | Client p95, ms |
| --- | ---: | ---: | ---: |
| Previous offline | 0 | 0 | 29.4 |
| New offline | 0 | 0 | 29.7 |
| Previous deep, 240 | 550 | 456 | 58.7 |
| New deep, 240 | 1,595 | 1,523 | 123.4 |
| Previous deep, 5,880 | 790 | 456 | 59.3 |
| New deep, 5,880 | 1,837 | 1,524 | 127.2 |

CPU model runs overlapped other jobs. Request counts show the extra work more reliably than the observed client latency. A separate loopback test gave 12 records from a different project a higher similarity than the target. None appeared in the reranker's documents. Rejecting the supporting record or returning HTTP 503 left only the direct hit. Local-only and ordinary offline queries in that fixture made zero model calls.

Release capacity checks passed at 10,000, 100,000, 1 million and 10 million synthetic nodes. At 10 million, p95 was 3.745 ms for keyword recall, 4.266 ms for context, 3.301 ms for handoff and 19.997 ms for the graph preview. These check bounded read performance. The LoCoMo groups fit in memory. English coverage on a paged corpus, Chinese recall and end-to-end reasoning remain unmeasured here.

## Reproduce

Follow the [build, dataset](BENCHMARKS.md#reproduce) and [model setup](BENCHMARKS.md#optional-local-semantic-pass) steps. Use the current runner for both builds. Replace the binary path and output prefixes for the previous build. Append `.exe` on Windows. The new deep fixture expects the new behavior. The longer first-read test can fail on the previous build.

```sh
python scripts/bench/check_visibility.py --binary target/release/amem --count 256
python scripts/bench/check_deep.py --binary target/release/amem
python scripts/bench/check_scope.py target/release/amem
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --output new-offline.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --reverse --output new-reverse.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --output new-partial.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --index-facts --output new-full.json
python scripts/bench/compare_evidence.py old-offline.json new-offline.json
python scripts/bench/compare_evidence.py old-partial.json new-partial.json
python scripts/bench/compare_evidence.py old-full.json new-full.json
```

The comparison checks question IDs, evidence counts, control scores, indexed counts and model revisions. It rejects mismatched setups, degraded runs and 32-result diagnostics.

| Windows x64 build | SHA-256 |
| --- | --- |
| Previous | `d3eae27c8bad88c3423a5ec7abd6441c09cb89b7b8bb173c4fa23fc80df48fb9` |
| Tested | `5ae99c22167b3a980a9e012357a94f35948b8ec0cc822b2150249f6764b6aee8` |
