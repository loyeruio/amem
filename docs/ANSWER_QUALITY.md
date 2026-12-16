# Can an Agent give the right answer and show its sources?

In 28 paired Chinese tasks, asking for ten records and letting the model make one follow-up both produced **23 supported answers** after incomplete calls were replayed. They solved different cases. On 384 English questions requiring several records, spending part of the same result budget on nearby turns helped within one session and hurt across sessions.

## 中文速览

把「找到了相关的话」「答对了」「能用原话说明为什么」分开看。28 道中文合成题，首查和出处都过关的有 21 道。补测未完成的请求后，一次取十条和按需补查各通过 23 道，给齐本项目材料通过 24 道。后者有两次答对却多引了无关记录。首跑、补测、评分修正分别列在下方。

在 LoCoMo 的 384 道多证据题里，前五条没有涉及所有必要会话的有 247 道。单靠在当前会话里往前翻、往后翻，这些题仍会缺材料。同等条数下，补读相邻消息对同一会话内的题多找齐了 5 道，对跨会话题少找齐了 14 道。不能用整体平均数决定所有问题的查法。

## Where the missing evidence lives

We used the [pinned LoCoMo data and inclusion rules](BENCHMARKS.md#locomo-evidence-retrieval) with a Windows x64 [personal build](https://github.com/loyeruio/amem/tree/603ea4777ff33110d059865991b9d5a9c061ea1c). The executable reports 0.1.8, SHA-256 `a77acbabe5f8583ef58e04952f139ca19d3e6ca2833e230c0581af5095e54965`. All tests used temporary stores. Ten conversations supplied 5,882 turns. The search ran locally with models off.

A completion requires every annotated turn, grouping identical stored facts. The within/across split uses the original session IDs after retrieval. An Agent cannot see that split in advance. Multiple sources can be independent items in a list, so their count alone tells us little about reasoning depth.

| Questions | First five | Ranked ten | With neighbors, matched count | Gained / lost vs ranked ten |
| --- | ---: | ---: | ---: | ---: |
| All 1,527 | 750 | 844 | 859 | 76 / 61 |
| One source, 1,122 | 710 | 780 | 804 | 66 / 42 |
| Two to five sources, 384 | 40 | 63 | 54 | 10 / 19 |
| ↳ Within one session, 79 | 8 | 12 | 17 | 8 / 3 |
| ↳ Across sessions, 305 | 32 | 51 | 37 | 2 / 16 |

We retrieved five and ten independently. For each of the first five we took the next turn if the text ended in a question mark, otherwise the previous turn. We stayed inside the session, removed duplicates, filled available places from the ranked ten, then capped the list at the number actually returned by that question's ten-result request. Both arms used 13,948 records, including 3,514 in the multi-source subset. They have different reading and lookup costs. This is an offline comparison using dataset adjacency. It does not change how Amem returns live conversations.

In an initial run using a ten-slot cap without matching the filled count, neighbors scored 868 overall and 55 on the multi-source subset, versus 844 and 63 for wider retrieval. A second ingest yielded 867 and 55 before matching. Small changes between ingests affected three first-pass hit counts. The table uses the second run throughout.

**What if the Agent could read every session it reached?** Of 384 multi-source questions, 40 were complete at five. Another 66 could be completed by including two turns on either side of each hit. A further 31 needed more distant turns in those sessions. The remaining **247** required a source in an unreached session, including 104 where the first lookup already contained some gold evidence. Reading all reached sessions cost 35,564 records to complete 137 questions. These are coverage bounds given those starting points.

## A separate reader check

For each of the ten conversations we selected one single-source and one multi-source question with up to five sources. We excluded both prior caller plans and picked the smallest SHA-256 digest of `answer-check-v1/{sample_id}/{one-based question number}` in each stratum. The Codex assistant answered from up to five compact previews. The response file was frozen before checking labels. No LoCoMo text was sent to the configured chat gateway.

| Group | All sources visible | Answered | Exact | Mean token F1 | All cited | Exact with exact citation set |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Single, 10 | 8 | 6 | 4 | 0.5333 | 6 | 4 |
| Multiple, 10 | 2 | 6 | 2 | 0.3671 | 1 | 1 |
| Total, 20 | 10 | 12 | 6 | 0.4502 | 7 | 5 |

Exact comparison lowercases English, removes articles and tokenizes words. Abstentions score zero. One correct count used a different source from the reference. Another answer included a possessive before the expected noun and failed exact matching. Previews can truncate a source, and the input omits session dates. This one-reader diagnostic has no independent semantic adjudication. It provides no estimate of production accuracy.

Sheet SHA-256 `5e6aa9c4b43ba21361cea6f19894f6687092f1d7f1190663768737c15e5d60b9`. Replies SHA-256 `a32aae13e1567f9591a72d7f5806b4449afe8a99bed1c6d3d752d94dec91b11f`. The local files contain dataset material and remain outside Git.

## Chinese decisions and provenance

We used [14 pairs](../scripts/bench/answer_cases.py). The same question faced two independent versions of a project with 27 and 29 short records. Some expected conclusions changed, others had to remain stable. Three extra facts belonged to another project. Each version included two annotated Codex-format transcripts. The runner checks the source signature through MCP before showing the original context. Other records were seeded as facts. This tests retrieval and reading on controlled inputs. It skips extraction from messy live logs.

DeepSeek-V4.1-Flash received only synthetic material, neutral record IDs and a question. Temperature was zero. The client requested disabled thinking. The provider's actual reasoning mode was unverified. First-pass answers could also request one action. The guided arm reused that call, then either read the verified context or searched with a new phrase excluding seen IDs. Wide and full-history calls had to finish immediately. History here includes all in-project facts and both expanded exchanges. The model saw the two substantive user turns joined together in each expanded exchange.

Passing requires the correct state (answer, pending, conflict or unknown), exact value, all necessary sources and no unapproved citations. A pair passes only when both versions pass. An unavailable or malformed response fails even when the expected state is unknown.

| Policy | Primary supported / 28 | Incomplete | After replay, correct | After replay, supported | Pairs / 14 | Calls in completed path | Reported tokens in path |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First five | 21 | 3 | 21 | 21 | 10 | 28 | 18,509 |
| Ten at once | 23 | 3 | 23 | 23 | 11 | 28 | 18,094 |
| One optional action | 22 | 4 | 23 | 23 | 11 | 41 | 26,846 |
| Full project material | 21 | 7 | 26 | 24 | 12 | 28 | 45,455 |

The primary run had 94 distinct calls and 86,588 reported tokens. Fourteen calls reached the output cap or returned empty content. We kept every complete response, including errors in reasoning. We replayed only those 14 once, raising the cap from 384 to 1,536. Three newly available follow-ups brought the additional total to 17 calls and 22,062 tokens. Actual combined usage was **111 calls and 108,650 tokens**. The independent policy columns share first calls and omit superseded attempts. Avoid summing them.

The frozen scorer rejected a permitted citation after the reader opened that same record. We corrected the identity check, keeping the requirement to open the original when specified. Regrading the unchanged responses affected only the full-history subtitle case in version B. Its primary score rose from 20 to 21 and its replay score from 23 to 24. One extra pair passed in each. All other cells retained their decisions.

Of 13 optional actions, four opened an original exchange. Nine searched again and five of those returned no new record. The optional arm recovered a subtitle format unavailable from the preview. Wide retrieval found the switch in both versions, while the model's reformulation found it in only one. Neither recovered the whole three-record dependency. Full history supplied its two correct answers, but also produced two correct switch names with extra citations on separate questions.

## Following a name

**Exploratory, selected after inspecting errors.** The first retrieval often found a numeric threshold with no proof that it governed the requested rollout. We checked two synthetic versions with different switches and thresholds.

- In each version, repeating the original query with up to 5, 3 and 2 results missed the switch record. A manual follow-up using the switch name from the threshold reached the switch record. Following its checklist name reached the rollout.
- We then let [the model choose](../scripts/bench/trace_answers.py) a new verbatim clue from visible records at each step. It had no target labels. It could stop, ask twice at most, or stop on an empty result. A final request used the same answer and citation rubric. A missing answer in a control remains unknown.

| Case, two versions each | First | Wide | Optional action | Model-selected clues |
| --- | ---: | ---: | ---: | ---: |
| Find the rollback switch | 0 | 2 | 1 | 2 |
| Establish the threshold via the switch | 0 | 0 | 0 | 2 |
| Distinguish maintainer from approver | 2 | 2 | 2 | 2 |
| Missing meal allowance | 2 | 2 | 2 | 2 |

For the threshold, the model followed 松塔 → 蓝鲸 in A and 浮桥 → 蓝鲸清单 in B. It cited all three records and returned 7 and 13 minutes respectively. Both meal allowance questions received zero initial records. The role control checked a more difficult absence, with the maintainer present and approval authority unspecified in A.

The selected eight used 21 model calls and 15,847 tokens. The first five IDs matched the paired run. Additional planning, a larger generation cap and up to two lookups changed together. The probe used the same small fixtures that motivated the change. This is evidence of feasibility on two small variants. A default policy would need independent cases and a matched model budget.

## When the test question is ambiguous

In the meeting-place case the user first proposes an exit, the assistant acknowledges, then the user refers to the exit “you asked about.” Both expanded answers were unknown. The pronoun conflicts with who originally proposed the exit. We retained the frozen failure labels.

A separate eight-call diagnostic supplied speaker labels, the same answering prompt and one record. For D3 and B7, the logged wording got one expected exit and one unknown. When the assistant asked and the user confirmed, both exits were recovered. When the user referred to “the one I asked about,” both were recovered. When the assistant offered two alternatives and no clear choice was made, both answers were unknown. This cost 5,547 tokens. Retain the order and speakers when tracing a decision, and audit ambiguous test labels before assigning blame to retrieval.

Across the primary comparison, replay and two exploratory diagnostics, the provider reported **130,044 tokens in 140 calls**. No personal conversations went to the benchmark endpoint.

## Reproduce

Use Python 3.10+ from the personal repository root and the [pinned file](BENCHMARKS.md#locomo-evidence-retrieval). Place all outputs outside the checkout. The default commands do not call a chat model. The reader sheet contains excerpts of public data. Keep that sheet private and collect independent responses before opening labels.

```sh
python -B scripts/bench/test_answers.py
python -B scripts/bench/answers.py --binary "$AMEM" --output "$OUT/check.json"
python -B scripts/bench/turn_windows.py --binary "$AMEM" --dataset "$DATA" --output "$OUT/windows.json"
python -B scripts/bench/reader.py --binary "$AMEM" --dataset "$DATA" --sheet "$OUT/sheet.json"
python -B scripts/bench/reader.py --dataset "$DATA" --sheet "$OUT/sheet.json" --answers "$OUT/replies.json"
```

The replies file maps each sheet key to an object with `answer` (a string or null) and `sources` (a list of visible turn IDs, empty for abstention). Model calls require `BENCH_LLM_BASE`, `BENCH_LLM_MODEL` and `BENCH_LLM_KEY` in the environment. We used `BENCH_DISABLE_THINKING=1`. Each command below with `--use-chat` sends synthetic text to the configured endpoint and can incur costs.

```sh
python -B scripts/bench/answers.py --binary "$AMEM" --output "$OUT/primary.json" --use-chat --jobs 2
python -B scripts/bench/retry_answers.py --binary "$AMEM" --report "$OUT/primary.json" --output "$OUT/replay.json" --use-chat
python -B scripts/bench/answers.py --rescore "$OUT/primary.json"
python -B scripts/bench/trace_answers.py --binary "$AMEM" --output "$OUT/trace.json" --use-chat
```

A primary run exits nonzero on incomplete responses. Inspect the saved report first. Replay is optional and checks that the inputs match the current checkout. It only retries incomplete generations and preserves the primary file. Offline rescoring can audit a previous scoring version. The [primary runner](https://github.com/loyeruio/amem/tree/b63d55c207c86a26365827dbb294a4ec3db0bfec/scripts/bench) predates the citation fix. Raw reports, credentials and dataset text are excluded from Git. Variability in ranking and generation can affect individual cases.
