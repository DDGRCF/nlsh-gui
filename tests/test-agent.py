"""Run against an isolated release session on a graphical desktop."""

import json
import subprocess
import uuid
from pathlib import Path

gui = Path(__file__).resolve().parents[1] / "target/release/nlsh-gui"
cmd = [gui, "--session", "test-" + uuid.uuid4().hex]


def run(*args):
    subprocess.run([*cmd, *args], check=True, timeout=20)


def call(op, failure=None, **args):
    proc = subprocess.run(
        [*cmd, "--agent", "-"],
        check=False,
        input=json.dumps(dict(op=op, **args)),
        capture_output=True,
        text=True,
        timeout=15,
    )
    msg = json.loads(proc.stdout)
    assert msg["ok"] == (failure is None) and msg.get("code") == failure, msg
    assert proc.returncode == int(bool(failure))
    return msg


def state():
    return call("state")["state"]


def write(op, failure=None, **args):
    return call(op, failure, revision=state()["revision"], **args)["state"]


try:
    run("--no-model")
    initial = state()
    ensure_pi = {"act": "ENSURE", "agent": "pi"}
    resolved = call("preview", steps=[ensure_pi])["result"]["steps"]
    assert resolved == [
        {"act": "SPAWN", "agent": "pi", "layout": "split", "dir": "right"}
    ]
    call("preview", "rejected", steps=[ensure_pi, ensure_pi])
    call(
        "preview",
        "rejected",
        steps=[{"act": "SELECT", "state": "confirm", "op": "zoom"}],
    )
    assert len(state()["panes"]) == 1
    assert call("capabilities")["result"]["version"] == 1
    assert "handoff" in call("capabilities")["result"]["write_requires_revision"]
    write("handoff", "rejected", pane="cur", agent="pi", note="普通终端")
    write("handoff", "rejected", pane="p999", agent="codex", note="无目标")
    call("handoff", "stale", revision="expired", pane="cur", agent="pi", note="")
    assert not state()["view"]["handoff"]
    call("state", "invalid_request", unknown=True)
    split = {"act": "UI", "op": "split", "dir": "right"}
    steps = [split, {"act": "UI", "op": "zoom"}]
    check = call("preview", steps=steps)
    assert check["result"]["pane_count"] == 2 and len(state()["panes"]) == 1
    for invalid in [
        {"act": "EXEC", "cmd": "pwd"},
        {"act": "UI", "op": "close"},
        {"act": "SPAWN", "agent": "pi", "layout": "current"},
    ]:
        assert len(write("apply", "rejected", steps=[split, invalid])["panes"]) == 1
    result = write("apply", steps=steps)
    assert len(result["panes"]) == 2 and result["focused"] == result["zoomed"]
    call("apply", "stale", revision=initial["revision"], steps=steps)
    old = result["focused"]
    assert any(
        p["manual_title"] for p in write("rename", pane=old, title="检查")["panes"]
    )
    assert write("create", project="隔离")["project"] == "隔离"
    write("rename", "rejected", pane=old, title="跨工程")
    assert write("switch", project=initial["project"])["focused"] == old
    floating = {"act": "UI", "op": "float", "pane": old, "region": "bottom_right"}
    call("preview", steps=[floating])
    assert not any(p["floating"] for p in state()["panes"])
    overlay = write("apply", steps=[floating])
    assert overlay["zoomed"] is None and overlay["focused"] == old
    pane = next(p for p in overlay["panes"] if p["id"] == old)
    x, y, width, height = pane["rect"]
    assert pane["floating"] and abs(x + width - 1) < 1e-5 and abs(y + height - 1) < 1e-5
    tiled = write("apply", steps=[{"act": "UI", "op": "tile", "pane": old}])
    assert not any(p["floating"] for p in tiled["panes"])
    assert len(write("fork", pane=old)["panes"]) == 3
    moved = write("move", project="隔离", panes=[old])
    assert old not in {p["id"] for p in moved["panes"]}
    assert write("save", project="验收")["project"] == "验收"
    run("--detach")
    assert not state()["window"]
    print("agent session passed")
finally:
    run("--quit")
