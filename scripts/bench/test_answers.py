"""No chat key, daemon or network needed."""
import json
import unittest
from unittest.mock import Mock, patch

from answer_cases import PAIRS, Target, corpus
from answer_store import label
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


if __name__ == "__main__":
    unittest.main()
