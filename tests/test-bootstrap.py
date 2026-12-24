"""Exercise the exact remote shell script with an isolated HOME."""
import gzip
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
script = (root / "crates/nlsh-app/src/remote/bootstrap.sh").read_text()
binary = (root / "target/release/nlsh-host").read_bytes()

def packet(data):
    return f"{len(data)} {hashlib.sha256(binary).hexdigest()}\n".encode() + data


def run(home, data=b"", arch=os.uname().machine, bootstrap=script):
    return subprocess.run(
        ["sh", "-c", bootstrap, "nlsh", arch, "test", "list", "--session", "main"],
        env=dict(os.environ, HOME=str(home)), input=data, capture_output=True, timeout=10,
    )


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    home = Path(tmp)
    dest = home / ".local/share/nlsh-gui/remote/nlsh-host-test"
    assert run(home, arch="other").stdout == b"NLSHARCH"
    compressed = packet(gzip.compress(binary, compresslevel=4))
    for invalid in (compressed[:-1], packet(gzip.compress(binary[:-1]))):
        result = run(home, invalid)
        assert result.returncode and result.stdout == b"NLSHGZIP"
        assert not list(dest.parent.iterdir())
    result = run(home, compressed)
    assert result.returncode == 0 and result.stdout.startswith(b"NLSHGZIPNLSHOK01"), result.stderr
    assert dest.read_bytes() == binary and dest.stat().st_mode & 0o777 == 0o700
    assert run(home).stdout.startswith(b"NLSHOK01")
    dest.unlink()
    plain = run(home, packet(binary), bootstrap=script.replace("command -v gzip", "false"))
    assert plain.returncode == 0 and plain.stdout.startswith(b"NLSHGET1NLSHOK01")
    existing = home / ".local/bin/nlsh-gui"
    existing.parent.mkdir()
    dest.rename(existing)
    assert run(home).stdout.startswith(b"NLSHOK01") and not dest.exists()
print("远程首次上传、校验失败清理、架构检查与已有程序复用通过")
