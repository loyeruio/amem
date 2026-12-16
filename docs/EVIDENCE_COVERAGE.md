# How often did Amem find every supporting turn?

**Latest results** · [First reads after writes and evidence coverage](CONSISTENCY_AND_RECALL.md) · [写后即读与多条证据找齐率](CONSISTENCY_AND_RECALL.md#中文速览)

In 384 English questions that needed two to five distinct turns, **40 had all their evidence in the first five results**, up from 24. The new ranking completed 17 previously incomplete questions and lost one. For the other 344 questions, the five results still left gaps.

## 中文速览

这次用相同的前五条预算复测了 LoCoMo 的 1,527 道英文题。至少找到一条标注证据的题从 825 道增加到 938 道。需要两到五条证据的 384 道题里，找齐率从 6.25% 升到 10.42%。其中 78 道需要四到五条证据的题，两次都没有找齐。这里测的是检索覆盖率，无法据此推断回答准确率或中文多跳推理能力。

我们重启每一个临时实例后再查询，避免刚写入的记录还没有进入索引。这个步骤只用于控制评测条件。本报告所测的旧构建在写入后立即读取，仍可能暂时漏掉最新记录。后续构建的复测结果见[写后即读测试](CONSISTENCY_AND_RECALL.md#first-read-checks)。

## Results at five

The comparison uses [the preceding branch build](https://github.com/loyeruio/amem/tree/4cfdcfc570090511847210909d42b19fc57025b2) and [the new source](https://github.com/loyeruio/amem/tree/08276e8d20ed6c11f54223210bdd6e7106462ac4). Both binaries identify as 0.1.8. These changes are on the benchmark branch. The [earlier report](BENCHMARKS.md) describes the published package and the first ranking change.

| Retrieval | Any / 1,527 | All / 1,527 | Mean recall | MRR | Empty | All / 384 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Token BM25 | 764 | 632 | 45.07% | 0.3593 | 0 | 15 |
| Previous | 825 | 677 | 48.64% | 0.4097 | 30 | 24 |
| New | 938 | 751 | 54.71% | 0.4838 | 11 | 40 |
| New, reverse insertion | 938 | 751 | 54.72% | 0.4834 | 11 | 40 |
| Previous + local MiniLM | 824 | 676 | 48.57% | 0.4359 | 30 | 23 |
| New + local MiniLM | 937 | 751 | 54.70% | 0.4996 | 11 | 40 |

“Any” requires at least one labeled turn. “All” requires every distinct labeled turn. Mean recall averages the fraction found per question. MRR uses the first relevant rank and assigns zero to a miss. The last column restricts “All” to questions that needed two to five turns.

| Required turns | Questions | Any, previous → new | All, previous → new |
| --- | ---: | ---: | ---: |
| 1 | 1,122 | 653 → 711 | 653 → 711 |
| 2 | 226 | 100 → 128 | 24 → 37 |
| 3 | 80 | 30 → 43 | 0 → 3 |
| 4 | 58 | 22 → 32 | 0 → 0 |
| 5 | 20 | 9 → 12 | 0 → 0 |
| 6 or more | 21 | 11 → 12 | Impossible at five |

The 384 multi-evidence questions yielded 302 of 1,024 labeled turns, up from 213. In that group 215 questions had at least one hit, up from 161. Counting a partial match as a complete answer would conceal 175 incomplete results.

Across all questions the new build gained 147 hits and lost 34. Reversing insertion changed neither hit nor completion outcomes in this run. The first matching rank changed on five questions. Individual rankings can still vary.

## What changed for a user

The English question “What did Rin deploy?” can now retrieve one note using “deployed” and another using “deploying”. An exact search for `deploy` still needs the literal token. The [scope check](../scripts/bench/check_scope.py) stores that literal only in a second project, adds 25 unrelated statements by Rin, and repeats the test in both insertion orders.

The [lexical index](../src/engine/lexical.rs) groups English word forms using Snowball. A family contributes one query term and one document-frequency count per record. The [ranker](../src/engine/spreading.rs) favors an explicit single-name speaker label that matches a whole word in the question, and discounts lines ending in a question mark. These are soft hints. Headings can look like speaker labels, and shared stems can bring in unrelated words. Speaker identity always comes from the text.

Three examples use the original one-based question numbers in the [pinned dataset](https://github.com/snap-research/locomo/blob/3eb6f2c585f5e1699204e3c3bdf7adc5c28cb376/data/locomo10.json).

| Sample and question | Topic | Supporting turns found, previous → new |
| --- | --- | ---: |
| conv-42 #28 | Where Joanna submitted her work | 0/2 → 2/2 |
| conv-48 #25 | New yoga poses Deborah tried | 0/3 → 3/3 |
| conv-50 #33 | Dave’s trip to learn car restoration techniques | 2/2 → 1/2 |

## Where the evidence goes missing

A separate offline request asked for 32 results. The table compares its first five with its full list. It measures what the API returned, without access to hidden intermediate candidates.

| Of 384 questions | Previous | New |
| --- | ---: | ---: |
| Complete in first five | 24 | 40 |
| Last required turn at rank 6–32 | 30 | 50 |
| Partial even at 32 | 180 | 190 |
| Zero hits at 32 | 150 | 104 |

At 32 results, the new build completed 90 questions and found 477 of 1,024 labeled turns. Even a perfect reranker limited to those lists would lack evidence on 294 questions. The 32-result diagnostic is separate from every top-five score.

## Protocol and limits

- We used the [same inputs, exclusions and independent BM25 control](BENCHMARKS.md#inputs-and-controls). Each conversation has its own temporary database. We stored 5,882 speaker-prefixed turns as 5,880 distinct memories. There was no raw transcript fallback, Wiki content, LLM extraction or generated answer grading.
- We used conv-26, conv-30 and conv-41 during development. They went from 3 to 11 complete multi-evidence results out of 90. The remaining seven groups went from 21 to 29 out of 294. Aggregate results were already available for all ten groups. This public regression set cannot establish performance on a blind sample.
- The old procedure could query during a background graph update. We observed one of two fresh notes on an immediate read, and both on the next read. The new runner stops the writer, starts the reader on the same database and checks the active memory count. The paired rerun replaces the earlier single-turn baseline of 654 with 653. An initial run of the new build without a restart returned 937 hits and 750 completions. We used the same restart protocol on both sides of every comparison in the table.
- In an initial parallel run, background embedding timed out during ingestion. We excluded those model runs. In the table both MiniLM runs ingested offline, enabled models on restart, consolidated with compaction and distillation disabled, and checked that the cue queue had drained. No queries reported degraded retrieval. Against the new offline build, the model pass moved the first relevant result up on 60 questions and down on 18, with no gain in complete coverage.
- The no-model client p95 was 29.1 ms for the previous build and 29.4 ms for the new build on this Windows x64 machine. Runs overlapped. Treat timings as diagnostics only. Each group fits in the in-memory index. Large paged stores can only rank variants within the working set returned by storage. This experiment does not measure their English coverage.

## Reproduce

Build the two revisions separately using the [build and dataset instructions](BENCHMARKS.md#reproduce). Use the [new runner](../scripts/bench/locomo.py) for both binaries. Keep outputs separate. For the optional model pass install and fetch the [pinned models](../scripts/bench/minilm.py) as described in the earlier report.

```sh
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --output ranked.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --reverse --output reversed.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --probe --output probe.json
python scripts/bench/locomo.py --binary target/release/amem --dataset locomo10.json --models models --output semantic.json
python scripts/bench/check_scope.py target/release/amem
```

Append `.exe` on Windows. The extended scope check expects the new behavior and fails on the previous binary. Match score rows by sample ID and question number. The runner records the dataset blob, binary SHA-256, restart flag, per-question evidence count, hit, completion, recall, reciprocal rank, returned slots and elapsed time.
