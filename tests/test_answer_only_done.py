"""An answer-only task ("What app is open on the screen right now?") ends as
done after the answer. Nothing on screen shows an answer, so step_done says
"not done" (p=0.03 in the Omarchy VM), and the run wrote the same answer and
done every turn until the turn limit, then ended unverified."""

import asyncio

import pytest

from freefall.decide.fake import FakeDecider
from test_brain import make


def _run(script, task="What app is open on the screen right now?", **cfg):
    decider = FakeDecider({"risk": 0, "step_done": 0.03})
    brain, provider, backend, decider = make(script, decider=decider, **{"max_turns": 6, "dry_run": False, **cfg})
    result = asyncio.run(brain.run(task))
    return result, provider, backend, decider


@pytest.mark.parametrize("verb", ["say", "answer"])
def test_an_answer_then_done_ends_as_done(verb):
    script = [f'{verb} "Firefox is open."\ndone "Told the user Firefox is open."\n'] * 6
    result, provider, backend, decider = _run(script)
    assert result.status == "done" and result.summary == "Told the user Firefox is open."
    assert len(provider.calls) == 1 and not backend.posted
    assert not any("step_done" in c["questions"] for c in decider.calls)


def test_an_answer_in_one_turn_and_done_in_the_next_ends_as_done():
    script = ["inspect 0 0 400 300\n", 'answer "The screen shows a terminal."\ndone\n']
    result, provider, _, _ = _run(script, task="Describe the screen")
    assert result.status == "done" and len(provider.calls) == 2


def test_a_done_after_an_action_is_still_verified():
    script = ['click 10 10\nsay "Opened it."\ndone "Opened it."\n'] * 3
    result, _, _, decider = _run(script, task="Open the menu", max_turns=3)
    assert result.status != "done"
    assert any("step_done" in c["questions"] for c in decider.calls)


def test_a_done_with_no_answer_and_no_action_is_still_verified():
    result, _, _, decider = _run(['done "Firefox is open."\n'] * 3, task="Open Firefox", max_turns=3)
    assert result.status != "done"
    assert any("step_done" in c["questions"] for c in decider.calls)
