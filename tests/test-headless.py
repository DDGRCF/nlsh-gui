"""Test the SSH endpoint on stdio without a display, network or user session."""
import os
from pathlib import Path
import select
import struct
import subprocess
import tempfile
import time
import uuid


DEFAULT_BIN = Path(__file__).resolve().parents[1] / "target/release/nlsh-gui"
BIN = Path(os.environ.get("NLSH_TEST_BIN", DEFAULT_BIN)).resolve()


def read_exact(pipe, length):
    buf = bytearray()
    while len(buf) < length:
        assert select.select([pipe], [], [], 4)[0], "等待远端数据超时"
        part = pipe.read(length - len(buf))
        assert part, "快照不完整"
        buf.extend(part)
    return bytes(buf)


def check(work):
    name = "test-" + uuid.uuid4().hex
    env = dict(os.environ, HOME=str(work), SHELL="/bin/sh")
    for key in ["WAYLAND_DISPLAY", "DISPLAY", "ENV", "BASH_ENV"]:
        env.pop(key, None)

    def start(mode):
        return subprocess.Popen(
            [BIN, "--remote-service", mode, "--session", name],
            cwd=work, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0
        )

    def attach(mode):
        proc = start(mode)
        header = read_exact(proc.stdout, 32)
        magic, instance, cols, rows, size = struct.unpack(">8s16sHHI", header)
        assert magic == b"NLSH0001" and 0 < size <= 8 * 1024 * 1024
        return proc, instance, (cols, rows), read_exact(proc.stdout, size)

    def detach(proc):
        proc.stdin.close()
        assert proc.wait(timeout=4) == 0
        proc.stdout.close()

    try:
        proc, identity, _, _ = attach("open")
        assert name.encode() in start("list").communicate(timeout=4)[0].splitlines()
        proc.stdin.write(struct.pack(">IHH", 0, 105, 32))
        line = b"echo $((1234*5678)); echo $$ > pid\r"
        proc.stdin.write(struct.pack(">I", len(line)) + line)
        for _ in range(100):
            if (work / "pid").exists() and (work / "pid").stat().st_size:
                break
            time.sleep(0.02)
        pid = int((work / "pid").read_text())
        detach(proc)
        second, current, size, screen = attach("attach")
        assert current == identity and size == (105, 32)
        assert str(1234 * 5678).encode() in screen
        os.kill(pid, 0)
        detach(second)
    finally:
        start("quit").communicate(timeout=4)
    assert name.encode() not in start("list").communicate(timeout=4)[0].splitlines()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="nlsh-session-", dir="/tmp") as folder:
        check(Path(folder))
    print("无图形会话、尺寸同步与断开接回通过")
