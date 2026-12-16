"""The planner and the decision model can use two different OpenAI-compatible
endpoints, each with its own key (Omarchy fork: two endpoint settings)."""

import asyncio
import json

import httpx

from freefall.config import Config
from freefall.decide import get_decider
from freefall.decide.base import Question
from freefall.providers import _http, get_provider
from freefall.providers.base import Message
from freefall.safety.egress import is_local


def _sse(text):
    events = [{"choices": [{"delta": {"content": text}}]}]
    body = "".join(f"data: {json.dumps(e)}\n\n" for e in events) + "data: [DONE]\n\n"
    return httpx.Response(200, content=body.encode(), headers={"content-type": "text/event-stream"})


def test_planner_and_decider_use_their_own_url_and_key(monkeypatch):
    monkeypatch.setenv("FREEFALL_OPENAI_COMPATIBLE_BASE_URL", "https://planner.example/v1")
    monkeypatch.setenv("FREEFALL_DECIDER_COMPATIBLE_BASE_URL", "https://decider.example/v1")
    monkeypatch.setenv("OPENAI_COMPATIBLE_API_KEY", "planner-key")
    monkeypatch.setenv("DECIDER_COMPATIBLE_API_KEY", "decider-key")
    seen = []

    def handler(request):
        seen.append(request)
        if request.url.host == "decider.example":
            return _sse(json.dumps({"answers": [{"name": "safe", "type": "predicate", "probability": 0.9}]}))
        return _sse("done\n")

    client = httpx.AsyncClient(transport=httpx.MockTransport(handler))
    monkeypatch.setattr(_http, "client", lambda base_url="": client)
    cfg = Config()

    planner = get_provider("openai-compatible:big-model", cfg)

    async def plan():
        return [c async for c in planner.stream([Message("user", "hi")], images=(), max_tokens=20)]

    assert "".join(asyncio.run(plan())).strip() == "done"

    decider = get_decider("structured:decider-compatible:small-model", cfg)
    question = Question(name="safe", kind="predicate", instructions="Is it safe?")
    out = asyncio.run(decider.decide([question], text="click"))
    assert out[0].name == "safe"

    by_host = {r.url.host: r for r in seen}
    assert by_host["planner.example"].headers["authorization"] == "Bearer planner-key"
    assert by_host["decider.example"].headers["authorization"] == "Bearer decider-key"
    assert json.loads(by_host["decider.example"].content)["model"] == "small-model"
    assert json.loads(by_host["planner.example"].content)["model"] == "big-model"


def test_decider_endpoint_is_local_only_on_loopback(monkeypatch):
    monkeypatch.setenv("FREEFALL_DECIDER_COMPATIBLE_BASE_URL", "http://127.0.0.1:9000/v1")
    assert is_local("decider", "structured:decider-compatible:m", Config())
    monkeypatch.setenv("FREEFALL_DECIDER_COMPATIBLE_BASE_URL", "https://ai.example/v1")
    assert not is_local("decider", "structured:decider-compatible:m", Config())
