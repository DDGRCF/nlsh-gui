"""Exercise the embedded JSONC editor with real Neovim input. Requires msgpack."""
import os
from pathlib import Path
import subprocess
import tempfile
import time

import msgpack

SOURCE = (Path(__file__).resolve().parents[1] / "crates/nlsh-app/src/ui/run_editor.lua").read_text()


def check(root, filename):
    env = dict(os.environ, XDG_STATE_HOME=root, XDG_DATA_HOME=root, XDG_CACHE_HOME=root,
               XDG_CONFIG_HOME=root, ROOT_TEST=root)
    with subprocess.Popen(["nvim", "--embed", "--headless", "-u", "NONE", "-i", "NONE",
                           "-n", "-c", "lua " + SOURCE, "--", filename], cwd=root, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        unpack = msgpack.Unpacker(proc.stdout, raw=False, read_size=1)

        def rpc(method, *args):
            proc.stdin.write(msgpack.packb([0, 1, method, args]))
            proc.stdin.flush()
            for reply in unpack:
                if reply[0] == 1:
                    assert not reply[2], reply[2]
                    return reply[3]
            raise RuntimeError("Neovim closed unexpectedly")

        def keys(text):
            rpc("nvim_input", text)
            time.sleep(0.045)

        def menu():
            return rpc("nvim_eval", "map(complete_info().items,'v:val.word')")

        try:
            for base in ["${workspaceFolder}", root, "${env:ROOT_TEST}", "${cwd}", "."]:
                keys('<Esc><Esc>cc"program": "')
                for ch in base + "/":
                    keys(ch)
                assert "demo app/" in menu(), (base, menu())
                keys("<Tab><CR>")
                assert "中文目录/" in menu()
                keys("<CR>")
                assert "test.py" in menu()
                keys("<CR>")
                assert rpc("nvim_get_current_line").endswith(base + "/demo app/中文目录/test.py")
            keys('<Esc><Esc>cc"cwd": "${wor')
            assert "${workspaceFolder}" in menu()
            keys("<CR>/")
            assert "demo app/" in menu()
            keys("<CR>")
            assert menu() == ["中文目录/"], menu()
            keys('<Esc><Esc>cc"cwd": "${invalid}/')
            assert not menu()
            assert not rpc("nvim_eval", "v:errmsg")
        finally:
            proc.kill()


with tempfile.TemporaryDirectory(dir="/tmp") as folder:
    sub = Path(folder, "demo app", "中文目录")
    sub.mkdir(parents=True)
    (sub / "test.py").touch()
    (sub.parent / 'a"b').touch()
    for name in ["tasks.json", "launch.json"]:
        check(folder, name)
        print(name, "OK")
