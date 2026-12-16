"""No chat key, daemon or network needed."""
import json
import unittest
from unittest.mock import Mock, patch

from answer_cases import PAIRS, Target, corpus
from answer_store import label
from reader import DATA_BLOB, grade, score_sheet
from retry_answers import recover
from turn_windows import expand, summarize
from trace_answers import trace, validate_clue
from answers import IncompleteResponse, evaluate, follow, score, summary, validate


def answer(*refs, value="7", state="answer"):
    return dict(value=value, state=state, sources=list(refs), action="done", argument=None)


class ScoreTests(unittest.TestCase):
    def test_decision_and_support_are_independent(self):
        target = Target("7", ("a", "b"))
        for visible, refs, issue in [
            (["a", "b"], ["a", "b"], "pass"),
            (["a"], ["a", "b"], "missing_evidence"),
            (["a", "b"], ["a"], "wrong_sources"),
            (["a", "b"], ["a", "b", "c"], "wrong_sources"),
            (["a", "b", "c"], ["a", "b", "c"], "wrong_sources"),
            (["a", "b"], ["a", "b", "a"], "wrong_sources"),
        ]:
            with self.subTest(visible=visible, refs=refs):
                got = score(target, visible, answer(*map(label, refs)))
                self.assertTrue(got["correct"])
                self.assertEqual(got["issue"], issue)
                self.assertEqual(got["grounded"], issue == "pass")

    def test_context_requires_opening_the_original(self):
        target = Target("7", ("a+",))
        response = answer(label("a"))
        self.assertFalse(score(target, ["a"], response)["grounded"])
        self.assertTrue(score(target, ["a+"], response)["grounded"])

    def test_not_all_non_answers_are_equal(self):
        conflict = Target(None, ("a", "b"), "conflict")
        response = answer(label("a"), label("b"), value=None, state="conflict")
        self.assertTrue(score(conflict, ["a", "b"], response)["grounded"])
        self.assertFalse(score(conflict, ["a"], response)["grounded"])
        unknown = answer(value=None, state="unknown")
        self.assertFalse(score(conflict, ["a", "b"], unknown)["correct"])
        self.assertTrue(score(Target(None, (), "unknown"), [], unknown)["grounded"])

    def test_invalid_model_responses(self):
        for bad in [None, [], {}, answer(value=7), answer(value=""), answer(state="unknown"),
                    answer(2), dict(answer(), action="read"), dict(answer(), value=None)]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                validate(bad)

    def test_target_consistency(self):
        self.assertEqual(len(PAIRS), len({p.name for p in PAIRS}))
        for after in (False, True):
            notes, prior, _ = corpus(after)
            for pair in PAIRS:
                target = pair.after if after else pair.before
                for k in target.required + target.optional:
                    self.assertIn(k.rstrip("+"), prior if k.endswith("+") else notes)
                if target.state == "answer":
                    self.assertTrue(target.required)
                    self.assertTrue(any(target.value in (prior if k.endswith("+") else notes)[k.rstrip("+")]
                                        for k in target.required))


class WorkflowTests(unittest.TestCase):
    def setUp(self):
        self.store = Mock(notes={}, preceding={}, names={})
        self.store.recall.return_value = {}
        self.store.view.return_value = []

    def test_no_model_by_default(self):
        with patch("answers.chat") as chat:
            evaluate(self.store, {}, False, PAIRS[0], False)
            chat.assert_not_called()

    def test_unseen_source_cannot_be_opened(self):
        self.store.names = {"x": "other"}
        self.store.preceding = {"other": "privileged"}
        with self.assertRaises(ValueError):
            follow(self.store, {}, dict(response=dict(action="read", argument="x")))
        self.store.context.assert_not_called()

    def test_incomplete_answer_is_never_a_correct_abstention(self):
        with patch("answers.chat", side_effect=IncompleteResponse("length", 88)):
            task = next(p for p in PAIRS if p.name == "unrelated")
            row = evaluate(self.store, {}, False, task, True)
        for mode, result in row["scores"].items():
            self.assertEqual(result["issue"], "invalid_response")
            self.assertFalse(result["grounded"])
            self.assertEqual(row["attempts"][mode][0]["tokens"], 88)

    def test_followup_cost_is_separate_and_bounded(self):
        first = dict(answer(value=None, state="unknown"), action="lookup", argument="开关")
        done = answer(value=None, state="unknown")
        with patch("answers.chat", side_effect=[(json.dumps(first), 10)] + [(json.dumps(done), 20)] * 3) as chat:
            row = evaluate(self.store, {}, False, PAIRS[0], True)
        self.assertEqual(chat.call_count, 4)
        self.assertEqual(sum(c["tokens"] for c in row["attempts"]["guided"]), 30)
        self.store.recall.assert_called_with("开关", 5, seen={})
        with self.assertRaises(ValueError):
            summary([row, row])


class CitationTests(unittest.TestCase):
    def test_opening_context_preserves_both_required_and_optional_note_identity(self):
        reply = answer(label("a"))
        self.assertTrue(score(Target("7", ("a",)), ["a+"], reply)["grounded"])
        unknown = answer(label("a"), state="unknown", value=None)
        target = Target(None, (), "unknown", ("a",))
        self.assertTrue(score(target, ["a+"], unknown)["grounded"])
        self.assertFalse(score(target, ["b+"], unknown)["grounded"])
        self.assertFalse(score(Target("7", ("a+",)), ["a"], reply)["grounded"])


class RecoveryTests(unittest.TestCase):
    def test_shared_failure_retried_once_and_scored_without_mutating_primary(self):
        store = Mock(notes={}, preceding={}, names={})
        store.recall.return_value = {}
        done = (json.dumps(answer(value=None, state="unknown")), 12)
        ask = (json.dumps(dict(answer(value=None, state="unknown"), action="lookup", argument="x")), 5)
        with patch("answers.chat", side_effect=[IncompleteResponse("length", 88), done, done, ask, done]) as chat:
            primary = evaluate(store, {}, False, PAIRS[0], True)
            saved = json.dumps(primary)
            ledger = []
            updated = recover(primary, PAIRS[0], store, {}, ledger)
        self.assertEqual(json.dumps(primary), saved)
        self.assertEqual(chat.call_count, 5)
        self.assertEqual([r["tokens"] for r in ledger], [5, 12])
        self.assertIs(updated["attempts"]["first"][0], updated["attempts"]["guided"][0])
        self.assertFalse(updated["scores"]["first"]["correct"])

    def test_replay_only_incomplete_second_call_including_context(self):
        store = Mock(notes={"meet": "yes"}, preceding={"meet": "where"}, names={"x": "meet"})
        store.recall.return_value = store.notes
        store.context.return_value = "where yes"
        history = {"meet": "where yes"}
        ask = (json.dumps(dict(answer(value=None, state="unknown"), action="read", argument="x")), 5)
        done = (json.dumps(answer(value=None, state="unknown")), 12)
        with patch("answers.chat", side_effect=[ask, IncompleteResponse("length", 88),
                                                done, ("{}", 9), done]) as chat:
            primary = evaluate(store, history, False, PAIRS[0], True)
            ledger = []
            updated = recover(primary, PAIRS[0], store, history, ledger)
        self.assertEqual(store.view.call_args.args[0], history)
        self.assertEqual([r["mode"] for r in ledger], ["guided"])
        self.assertEqual(updated["scores"]["history"]["issue"], "invalid_response")
        self.assertEqual(chat.call_count, 5)


class ReaderTests(unittest.TestCase):
    def test_exact_answer_with_extra_source_fails_strict_support(self):
        task = {"answer": "the game", "evidence": ["a"]}
        docs = {"a": "x", "b": "y"}
        result = grade(task, docs, dict(answer="Game!", sources=["b", "a"]), docs)
        self.assertTrue(result["exact"])
        self.assertFalse(result["grounded_exact"])
        for reply in [dict(answer="game", sources=["z"]), dict(answer=None, sources=["a"]),
                      dict(answer=" ", sources=[]), dict(answer="game", sources=["a", "a"])]:
            with self.subTest(reply=reply), self.assertRaises(ValueError):
                grade(task, docs, reply, docs)

    def test_sheet_scope_and_preview_checks(self):
        group = {"conversation": {"session_1": [dict(dia_id="D1:1", speaker="M", text="One.")]}}
        task = dict(question="Count?", answer="one", evidence=["D1:1"])
        records = {"D1:1": "[AB] F:M: One."}
        sheet = dict(dataset_blob=DATA_BLOB, tasks={"q": dict(question="Count?", records=records)})
        replies = {"q": dict(answer="One", sources=["D1:1"])}
        with patch("reader.sample", return_value={"q": task}):
            self.assertTrue(score_sheet([group], sheet, replies)["q"]["grounded_exact"])
            with self.assertRaises(ValueError):
                score_sheet([group], sheet, {})
            records["D1:1"] = "[AB] F:M: Two."
            with self.assertRaises(ValueError):
                score_sheet([group], sheet, replies)


class WindowTests(unittest.TestCase):
    def test_scope_uniqueness_and_slot_cap(self):
        seq = list(range(14))
        positions = {k: (1, k) for k in seq}
        hits = expand([0, 1, 5, 7, 13], seq[:10], {1: seq, 2: [14]}, positions, {k: "?" for k in seq})
        self.assertEqual(hits["forward"], [0, 1, 5, 7, 13, 2, 6, 8, 3, 4])
        self.assertNotIn(14, hits["same_session"])
        self.assertNotIn(14, hits["vicinity"])
        self.assertNotIn(14, hits["exchange"])

    def test_incomplete_chain_outside_session(self):
        row = dict(key="a", required=2, hits=dict(first=0, wide=2, vicinity=1, same_session=1),
                   slots=dict(first=1, wide=2, vicinity=2, same_session=4))
        result = summarize([row])
        self.assertEqual(result["location"]["outside_reached_sessions"], 1)
        self.assertEqual(result["arms"]["first"]["lost"], 1)


class MatchedControls(unittest.TestCase):
    def test_match_actual_count_even_if_wide_underfills(self):
        seq = ["a", "b", "c", "d"]
        positions = {k: (1, i) for i, k in enumerate(seq)}
        hits = expand(["b"], ["b", "d"], {1: seq}, positions, {"b": "reply"})
        self.assertEqual(hits["matched"], ["b", "a"])
        self.assertEqual(len(hits["wide"]), len(hits["matched"]))

    def test_reject_invented_recycled_and_query_clues(self):
        for clue in ["", "new", "rollout", "seen", ["id"]]:
            with self.subTest(clue=clue), self.assertRaises(ValueError):
                validate_clue(dict(clue=clue), {"a": "rollout switch seen"}, "rollout", ["seen"])

    def test_two_followups_keep_ten_slots_and_exclude_seen(self):
        store = Mock(notes={}, preceding={})
        store.view.return_value = []
        store.recall.side_effect = [{"a": "kit"}, {"b": "list"}, {"c": "end"}]
        with patch("trace_answers.chat", side_effect=[('{"clue":"kit"}', 2), ('{"clue":"list"}', 3)]), \
                patch("answers.chat", return_value=(json.dumps(answer()), 9)):
            row = trace(store, PAIRS[0], False)
        self.assertEqual([call.args[1] for call in store.recall.call_args_list], [5, 3, 2])
        self.assertEqual(row["attempts"]["trace"][0]["visible"], ["a", "b", "c"])
        self.assertEqual(row["first_ids"], ["a"])


if __name__ == "__main__":
    unittest.main()
