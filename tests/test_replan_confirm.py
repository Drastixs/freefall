"""A confirmation is not an unexpected screen change. On Linux (Omarchy) the
client's confirm card is in the captured frames: the stale-plan watch must
not see the card as a reason to re-plan, and a line the user approved is
never dropped by a re-plan asked while the user answered."""

import asyncio

import pytest

from freefall.decide.fake import FakeDecider
from freefall.types import Frame
from test_brain import DISPLAY, make

W, H = 1280, 831
CARD = [440, 300, 400, 200]  # the confirm card: big enough to be asked about


def _card_frame(brain, seq):
    f = Frame(b"\xff\xd8card" + bytes([seq]), W, H, brain.clock.now(), display=DISPLAY, changed=True)
    f.meta.update(changed_rect=CARD, windows=1)
    brain.ring.push(f, seq=seq)
    return f


def _asked(decider):
    return [c for c in decider.calls if "needs_replan" in c["questions"]]


@pytest.mark.parametrize("app_client", [True, False])
def test_an_approved_line_runs_when_the_card_is_in_the_frame(app_client):
    """The B1 run: type, then a risky `press return`. The card shows in the
    frames while the user answers, and the decider would say re-plan."""
    decider = FakeDecider({"risk": 4, "needs_replan": 0.95, "step_done": 0.9})
    brain, _, backend, _ = make(
        'press return\ndone "sent"\n',
        decider=decider,
        dry_run=False,
        max_turns=1,
        app_client=app_client,
        verify_done=False,
        app_response_timeout_s=0.01,
    )
    asked = []

    async def confirm(cmd, verdict):
        asked.append(cmd.raw)
        for seq in range(10, 14):  # the card is drawn, and stays while the user reads it
            _card_frame(brain, seq)
            await asyncio.sleep(0.15)
        return True  # the user clicks Now

    brain.gate.live = True
    brain.gate.confirm = confirm
    result = asyncio.run(brain.run("press Enter to send it"))
    assert asked == ["press return"]
    assert [e.kind for e in backend.posted if getattr(e, "key", None) == "return"], backend.posted
    assert not any("skipped: interrupted" in c for c in brain.confirmed), brain.confirmed
    assert _asked(decider) == []  # the card frames never went to the decider
    assert result.status != "stopped"


def test_an_answer_asked_before_the_card_opened_does_not_stop_the_approved_line():
    """The decider question started on a real change, then the card opened
    and the user said yes before the slow answer came back."""
    decider = FakeDecider({"risk": 0, "needs_replan": 0.95}, delay_s=0.4)
    brain, _, _, _ = make(['done "x"\n'], decider=decider)
    brain.task = "send it"

    async def go():
        brain._last_dispatch_t = None
        watch = asyncio.create_task(brain._replan_watch(brain.clock.now()))
        await asyncio.sleep(0.05)
        _card_frame(brain, 5)  # an unexpected change: asked about
        await asyncio.sleep(0.2)  # the question is out
        with brain._confirm_open():
            await asyncio.sleep(0.3)  # the user answers; the slow answer arrives now
        await asyncio.sleep(0.4)
        watch.cancel()
        await asyncio.gather(watch, return_exceptions=True)

    asyncio.run(go())
    assert len(_asked(decider)) == 1
    assert not brain.interrupted.is_set()


def test_the_watch_starts_from_a_new_base_after_the_card_closes():
    """Frames with the card, and the frames of the second after it closes,
    are never asked about. A real change after that still is."""
    decider = FakeDecider({"risk": 0, "needs_replan": 0.95})
    brain, _, _, _ = make(['done "x"\n'], decider=decider)
    brain.task = "send it"

    async def go():
        brain._last_dispatch_t = None
        watch = asyncio.create_task(brain._replan_watch(brain.clock.now()))
        await asyncio.sleep(0.05)
        with brain._confirm_open():
            _card_frame(brain, 5)
            await asyncio.sleep(0.3)
        _card_frame(brain, 6)  # the card closes
        await asyncio.sleep(0.3)
        assert _asked(decider) == [] and not brain.interrupted.is_set()
        await asyncio.sleep(0.8)
        _card_frame(brain, 7)  # a real change, well after the card
        await asyncio.sleep(0.3)
        watch.cancel()
        await asyncio.gather(watch, return_exceptions=True)

    asyncio.run(go())
    assert len(_asked(decider)) == 1 and brain.interrupted.is_set()
