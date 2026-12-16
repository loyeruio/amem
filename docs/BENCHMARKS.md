# Retrieval and handoff benchmarks

**Latest results** · [Answer quality, source checks and cross-session evidence](ANSWER_QUALITY.md) · [回答、出处与跨会话证据](ANSWER_QUALITY.md#中文速览)

**Follow-up retrieval** · [Following missing evidence](EVIDENCE_FOLLOWUP.md) · [按需追查与同预算对照](EVIDENCE_FOLLOWUP.md#中文速览)

**Previous results** · [First reads after writes and evidence coverage](CONSISTENCY_AND_RECALL.md) · [写后即读与多条证据找齐率](CONSISTENCY_AND_RECALL.md#中文速览)

**Follow-up** · [Multi-turn evidence coverage and paired reruns](EVIDENCE_COVERAGE.md) · [多条证据找齐率](EVIDENCE_COVERAGE.md#中文速览)

These measurements cover the English recall change on this branch. Both binaries report 0.1.8. Use the [baseline commit](https://github.com/loyeruio/amem/tree/963ce652483a95d550cdc4a037e5518c818fb96a) and the [tested source](https://github.com/loyeruio/amem/tree/f5a1a9074f13c56eaee5b1fffbdca95e13602f6f) to distinguish them.

**The first five results contained a labeled turn for 825 of 1,527 questions.** For questions requiring two to five turns, only 24 of 384 had all the evidence. An agent can still miss part of a decision even after it finds the right conversation.

## 中文速览

同一批 1,527 道英文问题，旧版前五条命中 55 题，新版命中 825 题，独立 BM25 对照命中 764 题。这里按证据所在的对话轮次计分。每个问题只要找回一条证据就算命中，不能等同于答对。需要 2 到 5 条证据的 384 题里，新版只找齐了 24 题。

另用八道合成任务测试跨会话交接。不给历史答对 2 道，直接提供完整历史答对 8 道，通过 Amem 查询答对 7 道。把首次提炼算进去，Amem 至少记录到 3,798 个聊天模型 Token，直接给历史用了 3,454 个。Amem 有一道题取回了两条记录，但评分脚本解析回答时缺少字段。这次按失败计，缺失的用量没有估填。

把输出上限提高后，用同一份应用程序再完整跑一轮，Amem 组答对 7/8。这轮的新旧版本题通过了，漏的是发布负责人，检索返回零条。两轮分别计分，见[第二轮明细](#separate-run-with-larger-output-limits)。

[复跑命令](#reproduce) · [个人版评测脚本](../scripts/bench/locomo.py) · [跨项目隔离测试](../scripts/bench/check_scope.py)

## LoCoMo evidence retrieval

This is a custom turn retrieval test on [LoCoMo](https://snap-research.github.io/locomo/). The scores measure evidence retrieval only. Official answer quality and comparisons with other products require a different evaluation.

| Method | Any evidence @5 | All evidence @5 | Mean recall @5 | MRR @5 | Empty |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.1.8 default | 55 (3.60%) | 32 (2.10%) | 2.63% | 0.0232 | 2 |
| 0.1.8 reversed | 27 (1.77%) | 21 (1.38%) | 1.50% | 0.0106 | 2 |
| Token BM25 | 764 (50.03%) | 632 (41.39%) | 45.07% | 0.3593 | 0 |
| Scoped ranking | 825 (54.03%) | 678 (44.40%) | 48.67% | 0.4095 | 30 |
| Scoped ranking reversed | 825 (54.03%) | 677 (44.34%) | 48.64% | 0.4095 | 30 |
| Scoped ranking + local models | 823 (53.90%) | 674 (44.14%) | 48.47% | 0.4361 | 30 |

Any and all count questions. Mean recall averages the fraction of evidence retrieved per question. MRR averages the reciprocal rank of the first matching turn, with zero for a miss. All methods use the same 1,527 questions. A previous run of the original default found 57 and completed 32. We retained the fresh rerun above because ties and the old unordered cutoff can change results.

**Insertion order.** The old fallback took ten full-text matches before scope checks and gave them equal seed weight. Of the returned slots, 7,591/7,621 (99.61%) came from the first 30 inserted records per group. With scoped scoring, that share fell to 465/7,063 (6.58%). Reversing insertion changed the hit or miss outcome for 58 old queries and 2 new queries. The number of questions with a change in complete coverage was 1. The first relevant rank changed on 7 new queries. This test does not establish identical top-five lists.

**Where the methods differ.** Both scoped ranking and token BM25 found evidence on 684 questions. Scoped ranking alone found it on 141 more, and BM25 alone found it on 80. These are paired outcomes on this corpus, without a claim of statistical significance across users.

**Coverage.** Of 1,122 single-evidence questions, scoped ranking found 654 compared with 617 for BM25. Of 384 questions requiring two to five distinct records, complete coverage was 2 for 0.1.8, 24 for the change and 23 with models. Another 21 questions require more than five records and cannot have complete coverage at this cutoff. Evidence count alone does not measure reasoning hops.

**Semantic pass.** The local adapter handled 3,933 embedding calls and 602 reranking calls. Amem reported degraded retrieval for 0 queries. Compared with scoped ranking alone, it gained 2 hits and lost 4. The first matching evidence moved up for 107 questions and down for 21. This includes moving into or out of the top five. Observed client p95 was 30.1 ms for scoped ranking and 75.3 ms for the semantic pass. Runs overlapped on a single machine, so timings are diagnostic only.

### By conversation

The first group was used during development. The initial baseline aggregates were already known for all ten groups. Treat this as a public regression set, with no claim of a blind holdout.

| Sample | Questions | 0.1.8 hits | BM25 hits | Scoped hits | Reverse hits | Local model hits |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| conv-26 | 149 | 6 | 69 | 76 | 77 | 77 |
| conv-30 | 81 | 11 | 42 | 44 | 44 | 44 |
| conv-41 | 152 | 4 | 81 | 89 | 89 | 89 |
| conv-42 | 197 | 5 | 99 | 106 | 105 | 104 |
| conv-43 | 177 | 8 | 96 | 108 | 108 | 106 |
| conv-44 | 123 | 4 | 55 | 58 | 58 | 59 |
| conv-47 | 149 | 2 | 65 | 80 | 80 | 80 |
| conv-48 | 191 | 7 | 106 | 107 | 107 | 107 |
| conv-49 | 153 | 7 | 80 | 83 | 83 | 83 |
| conv-50 | 155 | 1 | 71 | 74 | 74 | 74 |

### Inputs and controls

- [Pinned data](https://github.com/snap-research/locomo/blob/3eb6f2c585f5e1699204e3c3bdf7adc5c28cb376/data/locomo10.json) has 5,882 turns in ten conversations. Each record is a speaker name plus the original turn text. We omit images, dates outside the turn, summaries and answers. Explicit writes produced 5,880 distinct memories. Duplicate IDs map to the same gold record.
- Of 1,986 questions, we excluded 446 category-5 adversarial questions, four without evidence and nine with unresolvable evidence. This leaves abstention largely untested.
- The runner calls the local remember and recall APIs with project scope and a top five cutoff. It excludes session excerpts and has no Wiki pages. The default pass disables all models. Neither the query nor the stored text contains injected answer labels. The local semantic pass uses original turns without LLM extraction.
- BM25 uses lowercased ASCII alphanumeric runs, one weight per distinct query term, k1 of 1.2 and b of 0.75. The control uses the same distinct input texts. Exact-score ties follow ingestion order.
- A separate scope test puts 80 similar entries in another workspace and 22 unrelated entries beside the target. In both orders it requires the target first for a natural question and two exact keywords, zero results for a missing subject, and no foreign IDs.

## Synthetic handoff pilot

A small scripted agent completes eight exact JSON tasks using ten invented work conversations. Six tasks need facts, including one revision and one two-record task. Two require abstention, one for an undecided issue and one for a different workspace. The runner rotates execution order and scores field values without a judge model.

| Available context | Tasks passed | Recorded chat tokens for eight tasks | Median seconds per task |
| --- | ---: | ---: | ---: |
| No history | 2/8 | 1,425 | 3.29 |
| All ten transcripts | 8/8 | 3,454 | 2.91 |
| Amem lookup | 7/8 | 2,705 | 5.95 |

[The eight tasks](../scripts/bench/handoff.py) use a fixed JSON schema per task. In the Amem arm, the replacement-worker task retrieved two records but answer processing failed with a missing field (KeyError). This counts as a failed task. The runner did not capture that answer call's token total, so the reported Amem token counts are lower bounds. Two diagnostic attempts in fresh workspaces failed before task execution. One returned truncated JSON. The other supplied a length finish reason with no message content. They are excluded from the scores, token totals and timings. An earlier development build completed all eight tasks with Amem. This variation matters for a sample this small.

The configured chat model was DeepSeek-V4.1-Flash at temperature zero with a request to disable thinking. The endpoint's handling of this option was not independently verified. The Amem arm makes one additional chat request to formulate a query, calls the local recall API with deep search, then supplies up to five retrieved facts to the same answer prompt. The other arms make a single answer request. This measures a fixed workflow, including query planning. It does not test autonomous tool choice, desktop MCP discovery or coding proficiency.

The pilot uses a separate chat summarization prompt to prepare one fact per transcript before writing it into Amem. Preparation took 8.36 seconds and 1,093 chat tokens. Including that one-time cost, the lookup arm recorded at least **3,798** chat tokens for this batch. Local embedding and ranking use CPU and are excluded from chat tokens. The pilot recorded 5 rerank calls. Costs depend on the provider. This small sample cannot predict savings or accuracy in real projects.

### Separate run with larger output limits

The table above uses [the initial runner](https://github.com/loyeruio/amem/blob/f5a1a9074f13c56eaee5b1fffbdca95e13602f6f/scripts/bench/handoff.py) with 900 output tokens for preparation and 128 per task call. After observing incomplete responses, the current runner requests up to 2,048 and 512 respectively. It retains the finish reason and available usage for incomplete responses. The application binary is unchanged. The rows below come from a fresh extraction and complete rerun. API output can vary between requests, so any difference cannot be attributed solely to changing the limits.

| Available context | Tasks passed | Recorded chat tokens for eight tasks | Median seconds per task |
| --- | ---: | ---: | ---: |
| No history | 2/8 | 1,426 | 2.69 |
| All ten transcripts | 8/8 | 3,471 | 3.08 |
| Amem lookup | 7/8 | 2,947 | 6.00 |

The separate preparation used 1,424 tokens in 12.90 seconds. Including preparation, the Amem arm recorded 4,371 chat tokens. The runner recorded 0 processing errors in 24 tasks. In both runs, preparation is excluded from the per-task latency medians. The replacement-worker task passed on this run. The missed task asked who owned the release gate. The query returned zero records, and the agent could not fill the owner field.

## Reproduce

Use Python 3.12 and a Windows x64, Linux or macOS development environment for Amem. The reference runs used Windows x64. Build the UI first so the test daemon serves an embedded workspace. The default retrieval test needs only Python's standard library and the binary. It creates one empty database per conversation on a temporary loopback port, disables collection and models, and removes the temporary data after each group. Keep report paths distinct.

```sh
npm --prefix harness/pi/ui ci
npm --prefix harness/pi/ui run build
cargo build --release --locked
curl -fL https://raw.githubusercontent.com/snap-research/locomo/3eb6f2c585f5e1699204e3c3bdf7adc5c28cb376/data/locomo10.json -o locomo10.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --output ranked.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --reverse --output reversed.json
python scripts/bench/check_scope.py target/release/amem
```

Use `curl.exe` and append `.exe` to the binary path on Windows. For a smoke test add `--sample conv-26`. For a local-only diagnostic use `--local-only`. To reproduce the old default, put a binary built from [the 0.1.8 source](https://github.com/loyeruio/amem/tree/963ce652483a95d550cdc4a037e5518c818fb96a) in a separate location and use it with this branch's runner. The test checks the dataset Git blob ID and records the binary SHA-256, group, one-based question number, scores, timings and degraded flags. The dataset, model files, keys and user histories are excluded from this report.

### Optional local semantic pass

In a disposable Python environment install the dependencies, then fetch the two public quantized MiniLM models. [The adapter](../scripts/bench/minilm.py) pins both revisions and verifies the tokenizer and ONNX hashes. It runs on CPU over loopback. After the download, scoring works offline. Per query, Amem decides whether to use embeddings and reranking. It can skip the model path for confident matches. The embedding call count includes indexing.

```sh
python -m pip install -r scripts/bench/requirements.txt
python scripts/bench/minilm.py --download models
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --output semantic.json
```

### Optional handoff pilot

This separate run sends synthetic transcripts, questions and retrieved synthetic facts to an OpenAI-compatible chat API and may incur charges. Provide `BENCH_LLM_BASE` (the base before `/chat/completions`), `BENCH_LLM_MODEL` and `BENCH_LLM_KEY` through the environment. Set `BENCH_DISABLE_THINKING=1` only on providers supporting the corresponding request field. The model never receives the answer key. Service errors count as failures. The report records provider-reported total tokens for successful calls. No provider invoice or fixed price is assumed.

```sh
python scripts/bench/handoff.py --binary target/release/amem --models models --use-chat --output tasks.json
```

### Binary fingerprints for these runs

- 0.1.8 Windows x64 `49a830ca34cf12c013bbca4c6bbdb5c047a1aae57c777473a8b767952e522aa3`
- Tested Windows x64 build `f9235054febb17b597a462d886621d45181d3911a8f96429fb733436c067c51b`
