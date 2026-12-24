"""Compare two local Linux release builds with identical model-free GUI sessions."""
import argparse
import json
from pathlib import Path
import re
import statistics
import subprocess
import time
import uuid


def measure(gui):
    session = "mem-" + uuid.uuid4().hex

    def run(*args, stdin=None):
        return subprocess.run(
            [gui, "--session", session, *args], input=stdin, text=True,
            stdout=subprocess.PIPE, check=True, timeout=30,
        ).stdout

    def request(op, **fields):
        msg = json.loads(run("--agent", "-", stdin=json.dumps(dict(op=op, **fields))))
        assert msg["ok"], msg
        return msg

    try:
        run("--no-model")
        status = run("--status")
        pid = int(re.search(r"PID\s+(\d+)", status).group(1))
        rollup = Path(f"/proc/{pid}/smaps_rollup")
        results = []
        for panels in (1, 4):
            if panels == 4:
                steps = [dict(act="UI", op="split", dir=d) for d in ("right", "down", "left")]
                assert request("preview", steps=steps)["result"]["pane_count"] == panels
                request("apply", revision=request("state")["state"]["revision"], steps=steps)
            time.sleep(5)
            state = request("state")["state"]
            assert not state["model_enabled"] and state["window"] and len(state["panes"]) == panels
            samples = []
            for _ in range(5):
                rss = re.search(r"^Rss:\s+(\d+)", rollup.read_text(), re.M)
                samples.append(int(rss.group(1)))
                time.sleep(0.5)
            results.append(statistics.median(samples))
            print(gui, panels, "面板 RSS (KiB)", samples, flush=True)
        return results
    finally:
        run("--quit")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    before, after = (measure(path.resolve()) for path in (args.before, args.after))
    for count, old, new in zip((1, 4), before, after):
        print(f"{count} 面板 RSS 中位数 {old / 1024:.1f} → {new / 1024:.1f} MiB，降低 {1-new/old:.1%}")
