#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
repo=${1:?usage: scripts/model/publish.sh user/model-repo}
name=$(<config/native-models.txt)
[[ $name =~ ^[a-zA-Z0-9._-]+\.gguf$ && $repo =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ ]] || exit 2
printf '%s  %s\n' "$(<config/model.sha256)" "models/$name" | sha256sum --check --strict -
uv run --no-project --with huggingface_hub --with socksio python - "$repo" "$name" <<'PY'
import sys
from pathlib import Path
from huggingface_hub import HfApi, CommitOperationAdd
repo, name = sys.argv[1:]
api = HfApi()
api.create_repo(repo, repo_type="model", private=False, exist_ok=True)
if api.model_info(repo).private:
    raise SystemExit("目标是私有仓库，未修改其可见性或内容")
if api.file_exists(repo, name):
    raise SystemExit("目标文件已存在，请核对版本")
card = Path("docs/model-card.md").read_text() + "\nSHA-256: " + Path("config/model.sha256").read_text()
print(api.create_commit(repo_id=repo, commit_message="发布 " + name, operations=[
    CommitOperationAdd(path_in_repo=name, path_or_fileobj="models/" + name),
    CommitOperationAdd(path_in_repo="README.md", path_or_fileobj=card.encode()),
]))
PY
