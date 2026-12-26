"""Exercise two independent SSH projects and their real PTYs over stdio."""
import json
import os
from pathlib import Path
import select
import struct
import subprocess
import tempfile
import time
import uuid

HOST = Path(__file__).resolve().parents[1] / "target/release/nlsh-host"


class Project:
    def __init__(self, work):
        self.work = work
        self.name = "test-" + uuid.uuid4().hex
        self.instance = None
        self.proc = None

    def start(self, mode):
        return subprocess.Popen(
            [HOST, "--remote-service", mode, "--session", self.name],
            env=dict(os.environ, HOME=str(self.work), SHELL="/bin/bash", HISTFILE="/dev/null"),
            cwd=self.work, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
        )

    def read(self, n):
        data = bytearray()
        while len(data) < n:
            assert select.select([self.proc.stdout], [], [], 8)[0], "等待远程响应超时"
            chunk = self.proc.stdout.read(n - len(data))
            assert chunk, "远端提前退出"
            data.extend(chunk)
        return bytes(data)

    def attach(self, target=1):
        self.proc = self.start("resume" if self.instance else "workspace")
        magic, instance = struct.unpack(">8s16s", self.read(24))
        assert magic == b"NLSH0002" and self.instance in (None, instance)
        self.instance = instance
        return self.until("S", target)

    def send(self, op, pane, data=b""):
        self.proc.stdin.write(struct.pack(">IcI", 5 + len(data), op.encode(), pane) + data)

    def until(self, op, pane, contains=b""):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            n, tag, target = struct.unpack(">IcI", self.read(9))
            assert 5 <= n <= 8 * 1024 * 1024 + 5
            data = self.read(n - 5)
            if tag == op.encode() and pane == target and contains in data:
                return data
        raise AssertionError((op, pane, contains))

    def query(self, pane, path="", git=False):
        q = dict(path=path, git=git, serial=42)
        self.send("D", pane, json.dumps(q).encode())
        result = json.loads(self.until("D", pane))
        assert result["query"] == q
        return result

    def detach(self):
        self.proc.stdin.close()
        assert self.proc.wait(timeout=5) == 0
        self.proc.stdout.close()
        self.proc = None

    def close(self):
        if self.proc:
            self.detach()
        if self.instance:
            assert self.start("quit").communicate(timeout=6)[0] == b""


def check(work):
    subprocess.run(["git", "init", "-q", work], check=True)
    (work / "src").mkdir()
    (work / "src" / "demo.txt").touch()
    (work / "link").symlink_to("/tmp")
    a, b = Project(work), Project(work)
    try:
        a.attach()
        b.attach()
        assert a.instance != b.instance
        assert ["src", True] in a.query(1)["rows"]
        assert ["demo.txt", False] in a.query(1, "src")["rows"]
        assert a.query(1, "..")["error"] and a.query(1, "link")["error"]
        assert any("src" in row for row, _ in a.query(1, git=True)["rows"])
        a.send("R", 1, struct.pack(">HH", 102, 35))
        a.send("I", 1, b"cd src && echo $((273*857))\r")
        a.until("B", 1, str(273 * 857).encode())
        a.send("N", 1)
        assert len(json.loads(a.until("M", 2))) == 2
        assert a.until("S", 2)[:4] == struct.pack(">HH", 102, 35)
        assert a.query(2)["root"].endswith("/src")
        a.send("I", 1, b"touch BAD\r")
        a.send("I", 2, b"echo $((781*89))\r")
        a.until("B", 2, str(781 * 89).encode())
        a.send("P", 2)
        a.send("I", 2, b"touch BAD\r")
        b.send("I", 1, b"echo $((823*119))\r")
        b.until("B", 1, str(823 * 119).encode())
        a.send("U", 2)
        assert str(781 * 89).encode() in a.until("S", 2)
        a.detach()
        assert str(781 * 89).encode() in a.attach(2)
        a.send("F", 1)
        assert str(273 * 857).encode() in a.until("S", 1)
        a.send("X", 1)
        a.until("S", 2)
        assert not (work / "src" / "BAD").exists()
        if os.getenv("NLSH_TEST_PI"):
            a.send("I", 2, b"pi --offline --no-session -ne -ns\r")
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                meta = json.loads(a.until("M", 2))[0]
                if meta["agent"] == "pi" and meta["state"] == "空闲":
                    break
            else:
                raise AssertionError("Pi 未返回原生状态")
            a.send("I", 2, b"\x04")
            a.until("M", 2, b"shell")
    finally:
        a.close()
        b.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="nlsh-workspace-", dir="/tmp") as folder:
        check(Path(folder))
    print("多远程工程、面板隔离与恢复、目录及 Git 验证通过")
