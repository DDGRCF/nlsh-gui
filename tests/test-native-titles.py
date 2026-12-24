"""Exercise native titles through a real PTY, with an idle inference endpoint."""
import json
from pathlib import Path
import select
import socket
import subprocess
import tempfile
import time
import uuid

gui = Path(__file__).resolve().parents[1] / "target/release/nlsh-gui"
session = "title-" + uuid.uuid4().hex


def run(*args, data=None):
    return subprocess.run(
        [gui, "--session", session, *args], input=data, capture_output=True,
        check=True, text=True, timeout=15,
    ).stdout


def request(op, **params):
    reply = json.loads(run("--agent", "-", data=json.dumps(dict(op=op, **params))))
    assert reply["ok"], reply
    return reply["state"]


def rename(title):
    state = request("state")
    return request("rename", pane=state["focused"], title=title, revision=state["revision"])


with tempfile.TemporaryDirectory(dir="/tmp") as tmp, socket.socket() as probe:
    probe.bind(("127.0.0.1", 0))
    probe.listen()
    work = Path(tmp)
    shell = work / "test-shell"
    shell.write_text(r"""#!/bin/sh
for n in 1 2; do
    printf '\033]133;C\007output %s\r\n\033]133;D;0\007' "$n"
done
printf '\033]0;原始标题\007'
while [ ! -f next ]; do sleep 0.1; done
printf '\033]2;更新标题\033\\'
touch sent
exec sleep 60
""")
    shell.chmod(0o700)
    config = work / "config.toml"
    config.write_text(f'shell = "{shell}"\n')
    try:
        run("--config", config, "--cwd", work, "--inference-port", str(probe.getsockname()[1]))
        time.sleep(5)
        state = request("state")
        assert state["model_enabled"] and state["panes"][0]["title"] == "原始标题", state
        assert not select.select([probe], [], [], 0)[0], "空闲面板触发了标题推理"
        rename("手动标题")
        (work / "next").touch()
        for _ in range(50):
            if (work / "sent").exists():
                break
            time.sleep(0.1)
        assert (work / "sent").exists()
        time.sleep(0.4)
        assert request("state")["panes"][0]["title"] == "手动标题"
        assert rename("")["panes"][0]["title"] == "更新标题"
        assert not select.select([probe], [], [], 3)[0], "清空标题触发了推理"
    finally:
        run("--quit")
print("终端原生标题、手动覆盖、清空恢复和零摘要请求通过")
