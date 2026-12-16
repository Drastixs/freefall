"""A planner reply cut at the token limit (finish_reason "length"). A long
`say` answer that stops inside its quote is closed and shown; any other cut
line is lost, and a second cut reply in a row stops the run, so the same
cut never repeats until the turn limit."""

import asyncio

import pytest

from freefall.commands import Command, LineParser, Rejected
from freefall.config import Config
from freefall.decide.fake import FakeDecider
from freefall.providers import anthropic, gemini, openai_compatible
from freefall.providers.base import Message
from freefall.providers.fake import FakeProvider
from test_brain import make


def _cut(text):
    p = LineParser(width=1280, height=831)
    p.feed(text)
    return p.flush_cut()


def test_a_cut_say_is_closed_and_kept():
    out, closed = _cut('say "The top bar shows the workspaces, the clock and')
    assert closed and len(out) == 1 and isinstance(out[0], Command)
    assert out[0].verb == "say" and out[0].args["text"] == "The top bar shows the workspaces, the clock and…"


def test_a_cut_escape_is_dropped():
    out, closed = _cut('say "a path C:\\')
    assert closed and out[0].args["text"] == "a path C:…"


def test_a_cut_type_is_never_typed():
    out, closed = _cut('type "rm -rf /tmp/some')
    assert not closed and isinstance(out[0], Rejected) and out[0].reason == "unterminated quoted string"


def test_a_line_that_is_not_cut_in_a_quote_is_as_before():
    out, closed = _cut("click 10 10")
    assert not closed and out[0].verb == "click"


def test_the_index_counts_the_closed_line_once():
    p = LineParser(width=1280, height=831)
    p.feed("click 10 10\n")
    p.feed('say "long')
    out, closed = p.flush_cut()
    assert closed and out[0].index == 1 and p.count == 2


class CutProvider(FakeProvider):
    """Every reply stops at the token limit."""

    async def stream(self, *args, **kwargs):
        async for chunk in super().stream(*args, **kwargs):
            yield chunk
        self.timing.truncated = True


def _cut_brain(script, **cfg):
    brain, _, backend, decider = make(script, decider=FakeDecider({"risk": 0, "step_done": 0.9}), **cfg)
    provider = CutProvider(script=script, chunk=5)
    brain.provider = provider
    return brain, provider, backend


def test_a_long_answer_is_shown_once_not_retried():
    brain, provider, _ = _cut_brain(['say "The top bar shows the workspaces 1 to 5, the clock, the'], max_turns=10)
    result = asyncio.run(brain.run("Describe what is on the screen."))
    assert len(provider.calls) == 1
    assert result.status == "asked" and result.summary.endswith("the…")
    assert brain.said == [result.summary]


def test_a_cut_action_stops_after_the_second_cut_reply():
    script = ['type "hello there my fri', 'type "hello there my fri', 'type "hello there my fri']
    brain, provider, backend = _cut_brain(script, max_turns=10)
    result = asyncio.run(brain.run("type a long text"))
    assert len(provider.calls) == 2
    assert result.status == "error" and "output limit" in result.error
    assert "output limit" in provider.calls[1]["messages"][1].content  # told once to write less
    assert not backend.posted


def test_a_reply_that_is_not_cut_resets_the_count():
    script = ['type "hello there my fri', "click 10 10\n", 'type "hello there my fri', 'done "ok"\n']

    class SomeCut(FakeProvider):
        async def stream(self, *args, **kwargs):
            n = len(self.calls)
            async for chunk in super().stream(*args, **kwargs):
                yield chunk
            self.timing.truncated = n in (0, 2)

    brain, _, _, _ = make(script, max_turns=10)
    brain.provider = provider = SomeCut(script=script, chunk=5)
    result = asyncio.run(brain.run("t"))
    assert len(provider.calls) == 4 and result.status == "done"


def test_the_planner_limit_fits_a_long_answer():
    assert Config().max_tokens >= 1500


async def _drain(gen):
    return [c async for c in gen]


def test_openai_compatible_reads_finish_reason_length(monkeypatch):
    async def sse(url, **kwargs):
        yield {"choices": [{"delta": {"content": 'say "long'}}]}
        yield {"choices": [{"delta": {}, "finish_reason": "length"}]}

    monkeypatch.setattr(openai_compatible, "sse_json", sse)
    p = openai_compatible.OpenAICompatibleProvider("m", None, "http://127.0.0.1:1/v1")
    assert asyncio.run(_drain(p.stream([Message("user", "x")]))) == ['say "long']
    assert p.timing.truncated


def test_openai_compatible_stop_is_not_cut(monkeypatch):
    async def sse(url, **kwargs):
        yield {"choices": [{"delta": {"content": "done\n"}, "finish_reason": "stop"}]}

    monkeypatch.setattr(openai_compatible, "sse_json", sse)
    p = openai_compatible.OpenAICompatibleProvider("m", None, "http://127.0.0.1:1/v1")
    asyncio.run(_drain(p.stream([Message("user", "x")])))
    assert not p.timing.truncated


def test_anthropic_reads_stop_reason_max_tokens(monkeypatch):
    async def sse(url, **kwargs):
        yield {"type": "content_block_delta", "delta": {"type": "text_delta", "text": 'say "long'}}
        yield {"type": "message_delta", "delta": {"stop_reason": "max_tokens"}, "usage": {"output_tokens": 9}}
        yield {"type": "message_stop"}

    monkeypatch.setattr(anthropic, "sse_json", sse)
    p = anthropic.AnthropicProvider("m", "k", "http://127.0.0.1:1")
    asyncio.run(_drain(p.stream([Message("user", "x")])))
    assert p.timing.truncated


@pytest.mark.parametrize("reason,cut", [("MAX_TOKENS", True), ("STOP", False)])
def test_gemini_reads_finish_reason(monkeypatch, reason, cut):
    async def sse(url, **kwargs):
        yield {"candidates": [{"content": {"parts": [{"text": 'say "long'}]}, "finishReason": reason}]}

    monkeypatch.setattr(gemini, "sse_json", sse)
    p = gemini.GeminiProvider("m", "k", "http://127.0.0.1:1")
    asyncio.run(_drain(p.stream([Message("user", "x")])))
    assert p.timing.truncated is cut
