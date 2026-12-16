# How much does one more lookup help?

See [answer quality and cross-session evidence](ANSWER_QUALITY.md) for paired tests of what the caller ultimately concludes.

On **384 multi-evidence questions**, one local lookup completed 40 at five results and 63 at ten. Asking twice for five distinct results completed 64. Most of the gain came from reading more. A separate 28-question pilot found more relevant records by changing the query, with **four complete cases in both matched arms**. Keep follow-ups optional.

## 中文速览

如果 Agent 查到一条「按刚才说的办」，现在可以回到原对话看前面说了什么。要是还缺另一个事实，Agent 可以带着已经看过的记忆 ID 换个角度问。库里只有开关的关闭条件，就不能顺手把维护清单的人写成负责关开关的人。

384 道需要 2 到 5 条证据的英文问题里，关闭模型后，一次查 5 条找齐 40 道，一次查 10 条找齐 63 道，分两次各查 5 条并排除已读记录找齐 64 道。另抽 28 道多证据题，两组都查 52 次。按缺口追问让命中至少一条的题从 16 道增至 20 道，找回的标注证据由 26 条增至 32 条，但找齐的都是 4 道。追问找齐了一道原来漏掉的题，也丢掉了另一道。

因此保留按需补查。这里统计原始对话轮次的覆盖，无法据此判断最终回答的正确率或中文长链推理的准确率。

## What an Agent can do

Suppose a billing team has a rollout checklist, the checklist names a rollback switch, and another note gives the threshold for disabling it. The user asks who should turn it off.

1. Use `memory_recall` with the user's wording and project scope. Read the full fact, revisions, cautions and status through `memory_evidence`.
2. For an ambiguous reference, open the original turn with `session_read`. A verified, readable source can supply `read_cursor` for the quote and `context_cursor` for the preceding user exchange. Compare `source_signature` at the cited turn again. A file can change between calls.
3. For a missing fact, ask about that switch by name, keeping the original scope. Pass the IDs already reviewed as `exclude_memory_ids`. If the only name found is the checklist maintainer, responsibility for the switch is still unknown. Report that gap.

The caller decides whether to continue within its budget. No background answer model, new tool or saved search state is required. Follow-up calls can still incur the usual model costs when enabled. A matched quote confirms its origin. The caller must check whether the statement remains applicable.

The optional list holds up to 32 IDs of at most 256 bytes each. It filters memory candidates before ranking, including in the bounded store. It cannot grant access. The MCP bridge suppresses repeated profile material, Wiki pointers and default excerpts on these calls. Explicit session excerpts remain available. An empty result describes that lookup only. The candidate pool is bounded, and two records can express the same fact. See the [MCP example](AI_INTEGRATION.md#已经查到一半接下来怎么问).

## First five results

We ran the [same turn retrieval protocol](BENCHMARKS.md#locomo-evidence-retrieval) with the [previous build](https://github.com/loyeruio/amem/tree/6ce1b26524a7524966adba3275237d3c3f840495) and [this build](https://github.com/loyeruio/amem/tree/603ea4777ff33110d059865991b9d5a9c061ea1c). Ten isolated stores received 5,882 English turns, producing 5,880 distinct memories. The 1,527 scored questions include 1,122 requiring one record, 384 requiring two to five and 21 requiring more than five. A hit requires at least one labeled record. Complete requires every labeled record. Multiple supporting turns do not establish a reasoning hop count.

| Search | Any of 1,527 | All of 1,527 | All of 384 multi | Multi gained / lost | Rerank requests | First lookup p95, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Models off | 938 → 938 | 751 → 751 | 40 → 40 | 0 / 0 | 0 | 21.4 |
| 240 vectors | 988 → 986 | 803 → 800 | 51 → 51 | 0 / 0 | 1,523 | 121.6 |
| 5,880 vectors | 1010 → 1010 | 820 → 823 | 53 → 54 | 1 / 0 | 1,524 | 216.9 |

Values with arrows compare previous and tested builds. Request counts and p95 refer to the tested build. The local CPU model conditions use deep search. Partial indexing ran one consolidation per store. Full indexing prepared every fact vector before the first query. Default searches make no extra requests for follow-up.

With all vectors available, the new run completed 49 of 226 two-record questions and 5 of 80 three-record questions. It completed none of the 78 needing four or five records. Total supporting records in the multi-evidence subset went from 341 to 340. A one-question gain in completion is small enough to treat as run variation. The multi-step controls below use models off to isolate the effect of retrieval calls.

One initial partial run logged a reranker timeout on question 78 of conv-41. We reran all ten stores with the same executable and recorded zero degraded queries. Partial indexing gained two completions and lost five overall, all in the single-evidence group. Results from a trial binary left at the previous build path are excluded from the final comparison. The runner records the executable hash in every report.

The baseline uses the [previous clean runs](CONSISTENCY_AND_RECALL.md). A concurrent baseline repeat logged two degraded queries in each model condition in one conversation. We retained those logs and repeated the entire affected conversation separately. Replacing that conversation for a sensitivity check reproduced the previous multi-evidence counts of 51 and 53. Paired comparisons use uninterrupted runs with zero reported degradation. Close rankings can vary between ingests. Jobs shared a Windows x64 host, so latency includes contention.

**An experiment we discarded.** Omitting the internal tag before reranking improved full-index completion from 820 to 831 overall. On the multi-evidence subset it dropped from 53 to 52, including two losses and one gain. Partial indexing dropped from 51 to 49. The first three conversations used in development showed 18 multi-evidence completions either way. The other seven went from 35 to 34. We retained the existing ranking input.

## Reading more with the same question

The table uses the run with the 28-question plan. The independent run with the 14-question plan had the same completion counts, with 302 first-pass supporting records instead of 303. Small differences can occur across fresh stores.

| Policy on 384 questions | Calls | Previews | Any | Complete | Supporting records of 1,024 |
| --- | ---: | ---: | ---: | ---: | ---: |
| First five | 384 | 1,841 | 215 | 40 | 303 |
| Wide | 384 | 3,514 | 239 | 63 | 374 |
| Repeat, excluding seen IDs | 768 | 3,500 | 240 | 64 | 377 |

| Required records | Questions | Complete at five | Wide | Repeat |
| ---: | ---: | ---: | ---: | ---: |
| 2 | 226 | 37 | 57 | 57 |
| 3 | 80 | 3 | 4 | 5 |
| 4 | 58 | 0 | 2 | 2 |
| 5 | 20 | 0 | 0 | 0 |

Compared with wide, repeat completed one extra question and lost none. It improved the fraction of evidence found on four questions and reduced it on one. No five-record question had full coverage. An earlier trial reached 65 completions for repeat. The final build reached 64 on both runs.

All arms start from the original question with local models disabled. Wide requests ten slots at once. Repeat requests five, then five excluding the first IDs. A second request can change the ranking. It does not promise positions six to ten. Calls below count retrievals in each policy. Actual slots count returned previews. The separate five-result latency excludes the control calls.

## Choosing when and how to ask

**The matched comparison uses the same first five, the same stop decisions and the same limit of five additional previews.** In one arm we repeated the original query. In the other we asked about the missing fact. Both arms excluded the first IDs. Preview counts may differ because a request can return fewer than five results. The counts measure retrieval calls and previews, without a token price for the caller's reasoning.

| Questions | Policy | Calls | Previews | Any | Complete | Supporting records |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 14 mixed | First five | 14 | 67 | 10 | 4 | 14/33 |
| 14 mixed | Repeat on 9 | 23 | 99 | 10 | 4 | 15/33 |
| 14 mixed | Focused on 9 | 23 | 112 | 11 | 5 | 15/33 |
| 28 multi-evidence | First five | 28 | 140 | 15 | 3 | 23/77 |
| 28 multi-evidence | Wide | 28 | 275 | 16 | 4 | 26/77 |
| 28 multi-evidence | Repeat on 24 | 52 | 258 | 16 | 4 | 26/77 |
| 28 multi-evidence | Focused on 24 | 52 | 260 | 20 | 4 | 32/77 |

In the first pilot the extra completion was a single-record question. The caller suggested a mountain range as a search hypothesis. Guessing a location is risky, even when retrieval later surfaces a labeled record. In the second pilot, reframing a charity tournament question around who received the money recovered all three records from zero (conv-47, question 23). A rewrite about a game dropped the second of two records (conv-42, question 94). Coverage improved on five questions, declined on two and stayed equal on 21. Fourteen questions needed two records, seven needed three and seven needed four.

**How we chose the questions.** We took the last seven conversations in dataset order. Within each eligible stratum per conversation we sorted by SHA-256 of UTF-8 `guided-v1/{sample_id}/{one-based question number}` or `guided-v2/{sample_id}/{one-based question number}`. The [first plan](../scripts/bench/followup_plan.json) took one single-evidence question and one requiring three to five records. The [second plan](../scripts/bench/followup_multi.json) excluded those and took two requiring two records and two requiring three to five per conversation.

The caller saw questions and first-pass previews and wrote the follow-up queries before inspecting their paired scores. A null value means stop. The first plan includes speculative search terms. The second used the question and concrete clues in the previews. These are replayed decisions by a coding assistant, with the corpus already used for development. They do not establish how often an arbitrary Agent would choose the right follow-up. The runner makes no calls to a generative model and scores only retrieved record IDs. Neither pilot scores final answers or transcript reads.

## Integration and capacity checks

A Windows x64 release build passed the following tests in disposable local stores. These checks use synthetic data.

- A real MCP bridge retrieved 12 eligible memories as five, five, two, then none. The HTTP and MCP paths rejected malformed exclusion lists. A scoped mock reranker saw neither the excluded text nor the foreign record. A separate simulated failure retained the direct result.
- A scripted Chinese exercise followed the billing checklist to the switch and then its threshold, leaving the owner unresolved. An initial miss on “松塔开关 什么时候关闭” exposed a short-question classification error. The shared query parser now recognizes interrogatives inside short Chinese clauses. Tests still require literal matches for concise identifiers.
- A temporary Codex transcript round-tripped the cited turn and earlier context. After the quoted text changed, the old citation returned `changed` and no cursors. The signature check also matters after opening a page.
- In the bounded store with 45,000 active memories, two queries each retrieved 16 distinct, in-scope fixtures in batches of five, five, five, one and zero. No match came from 12 similar fixtures in another project. First reads after writes passed 256/256, graph checks 8/8 and concurrent-batch reads 256/256. The workspace smoke test verified 22 MCP tools and recall after restart.

| Synthetic nodes | Keyword p95, ms | Context p95, ms | Handoff p95, ms | Graph preview p95, ms |
| ---: | ---: | ---: | ---: | ---: |
| 10,000 | 2.995 | 12.552 | — | 17.692 |
| 100,000 | 4.583 | 4.578 | 5.168 | 25.340 |
| 1,000,000 | 5.022 | 5.545 | 5.269 | 28.512 |
| 10,000,000 | 4.255 | 4.536 | 5.988 | 23.982 |

The handoff check runs only on paged stores. The 10,000-node store runs in memory. These two modes and the shared host make the rows unsuitable for extrapolating a scaling curve.

These capacity tests exercise bounded database and graph operations. The times exclude model calls and do not measure multi-step answer quality on large personal histories.

## Reproduce

Use the [build and data steps](BENCHMARKS.md#reproduce) and [local models](BENCHMARKS.md#optional-local-semantic-pass). Run the five-result conditions for each binary with the same runner. The follow-up fixtures require a build supporting exclusions. Append `.exe` on Windows.

```sh
python scripts/bench/check_followup.py --binary target/release/amem
python scripts/bench/check_scope.py target/release/amem
python scripts/bench/check_deep.py --binary target/release/amem
python scripts/bench/check_visibility.py --binary target/release/amem --count 256
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --output offline.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --output partial.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --index-facts --output full.json
python scripts/bench/compare_evidence.py previous-full.json full.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --local-only --followups scripts/bench/followup_plan.json --output guided.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --local-only --followups scripts/bench/followup_multi.json --output multi.json
```

Inspect `followups.multiple` for all 384 questions and `followups.pilot` for the selected questions. The runner checks bounds, membership, overlap and degradation for each control. Check `summary.degraded` for the first pass as well. The per-question `ms` field times the first lookup only.

| Build | Windows x64 executable SHA-256 |
| --- | --- |
| Previous | `5ae99c22167b3a980a9e012357a94f35948b8ec0cc822b2150249f6764b6aee8` |
| Tested | `a77acbabe5f8583ef58e04952f139ca19d3e6ca2833e230c0581af5095e54965` |
