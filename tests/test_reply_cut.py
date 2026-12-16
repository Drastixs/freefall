"""A planner reply cut at the token limit (finish_reason "length"). A long
`say` answer that stops inside its quote is closed and shown; any other cut
line is rejected, also one that still parses (`click 120 4` for
`click 120 450`), and a second cut reply in a row stops the run, so the same
cut never repeats until the turn limit."""

import asyncio

import pytest

from freefall.commands import CUT_REASON, Command, LineParser, Rejected
from freefall.config import Config
from freefall.decide.fake import FakeDecider
from freefall.providers import anthropic, gemini, openai_compatible, openai_responses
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
    assert not closed and isinstance(out[0], Rejected) and out[0].reason == CUT_REASON


@pytest.mark.parametrize(
    "line",
    [
        "click 120 4",  # meant click 120 450
        "press cmd",  # meant press cmd+s
        "key cmd+shift",
        "type hello wor",  # no quotes: it parses, half the text
        'type "hello wor',  # an open quote
        "click 10 10",
    ],
)
def test_a_cut_line_that_acts_never_runs(line):
    out, closed = _cut(line)
    assert not closed and len(out) == 1
    assert isinstance(out[0], Rejected) and out[0].reason == CUT_REASON and out[0].raw == line


def test_a_cut_say_without_an_open_quote_is_kept_as_it_came():
    out, closed = _cut('say "The clock shows 10:42."')
    assert closed and out[0].verb == "say" and out[0].args["text"] == "The clock shows 10:42."


def test_a_reply_cut_after_a_whole_line_loses_nothing():
    p = LineParser(width=1280, height=831)
    out = p.feed("click 10 10\n")
    assert out[0].verb == "click"
    assert p.flush_cut() == ([], False) and p.count == 1


def test_the_index_counts_a_rejected_cut_line_once():
    p = LineParser(width=1280, height=831)
    p.feed("click 10 10\n")
    p.feed("click 120 4")
    out, closed = p.flush_cut()
    assert not closed and out[0].index == 1 and p.count == 2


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


def test_a_cut_click_that_parses_is_not_clicked():
    brain, provider, backend = _cut_brain(["click 120 4", 'done "ok"\n'], max_turns=10, dry_run=False)
    result = asyncio.run(brain.run("click the button"))
    assert not backend.posted
    assert "did not run" in provider.calls[1]["messages"][1].content
    assert len(provider.calls) == 2 and result.status != "error"


def test_a_reply_cut_right_after_a_whole_line_counts_no_cut_turn():
    """The limit stopped the reply at a line end: nothing was lost, so two
    such replies do not stop the run, and the model is not told."""
    script = ["press tab\n", "click 10 10\n", 'done "ok"\n']
    brain, provider, backend = _cut_brain(script, max_turns=10, dry_run=False, early_done_threshold=None)
    result = asyncio.run(brain.run("move on twice"))
    assert len(provider.calls) == 3 and result.status == "done"
    assert brain._cut_turns == 0
    assert not any("output limit" in m.content for c in provider.calls for m in c["messages"])


class CappedProvider(FakeProvider):
    """Sends no finish reason, but reports its output tokens and its cap."""

    def __init__(self, *args, out_tokens, cap, **kwargs):
        super().__init__(*args, **kwargs)
        self.out_tokens, self.cap = out_tokens, cap

    async def stream(self, *args, **kwargs):
        async for chunk in super().stream(*args, **kwargs):
            yield chunk
        self.timing.output_tokens, self.timing.max_tokens = self.out_tokens, self.cap


@pytest.mark.parametrize("out_tokens,cap,cut", [(1500, 1500, True), (1499, 1500, False), (5000, None, False)])
def test_output_tokens_at_the_cap_mean_a_cut_reply(out_tokens, cap, cut):
    script = ["click 120 4", 'done "ok"\n']
    brain, _, backend, _ = make(script, max_turns=10, dry_run=False)
    brain.provider = CappedProvider(script=script, chunk=5, out_tokens=out_tokens, cap=cap)
    asyncio.run(brain.run("click the button"))
    assert bool(backend.posted) is not cut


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


def _responses_stream(monkeypatch, events):
    """The OpenAI Responses provider over a fake HTTP stream of `events`."""
    import json

    import httpx

    body = "".join(f"data: {json.dumps(e)}\n\n" for e in events).encode()

    def handler(request):
        return httpx.Response(200, content=body, headers={"content-type": "text/event-stream"})

    real = httpx.AsyncClient
    monkeypatch.setattr(httpx, "AsyncClient", lambda **kw: real(transport=httpx.MockTransport(handler), **kw))
    p = openai_responses.OpenAIResponses("m", api_key="k", base_url="http://127.0.0.1:1/v1")
    return p, asyncio.run(_drain(p.stream([Message("user", "x")], max_tokens=1500)))


def test_openai_responses_cut_by_the_output_limit_is_not_an_error(monkeypatch):
    p, out = _responses_stream(
        monkeypatch,
        [
            {"type": "response.output_text.delta", "delta": 'say "long'},
            {
                "type": "response.incomplete",
                "response": {
                    "incomplete_details": {"reason": "max_output_tokens"},
                    "usage": {"input_tokens": 10, "output_tokens": 1500},
                },
            },
        ],
    )
    assert out == ['say "long'] and p.timing.truncated and p.timing.output_tokens == 1500
    assert p.timing.max_tokens == 1500


def test_openai_responses_other_incomplete_is_still_an_error(monkeypatch):
    from freefall.providers.base import ProviderError

    with pytest.raises(ProviderError, match="response.incomplete"):
        _responses_stream(
            monkeypatch,
            [{"type": "response.incomplete", "response": {"incomplete_details": {"reason": "content_filter"}}}],
        )


def test_providers_that_send_a_cap_report_it(monkeypatch):
    async def sse(url, **kwargs):
        yield {"choices": [{"delta": {"content": "done\n"}, "finish_reason": "stop"}]}

    monkeypatch.setattr(openai_compatible, "sse_json", sse)
    p = openai_compatible.OpenAICompatibleProvider("m", None, "http://127.0.0.1:1/v1")
    asyncio.run(_drain(p.stream([Message("user", "x")], max_tokens=700)))
    assert p.timing.max_tokens == 700
