#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
name=$(<"$root/config/native-models.txt")
[[ $name =~ ^[a-zA-Z0-9._-]+\.gguf$ ]] || exit 2
digest=$(<"$root/config/model.sha256")
[[ $digest =~ ^[a-f0-9]{64}$ ]] || exit 2
repo=${NLSH_HF_REPO:-}
dir=${1:-"$root/models"}
mkdir -p -- "$dir"
target=$dir/$name
if [[ -f $target ]] && [[ $(sha256sum < "$target") == "$digest  -" ]]; then
    echo "模型已校验 $target"
    exit 0
fi
if [[ -z $repo && -s $root/config/model-repo.txt ]]; then
    repo=$(<"$root/config/model-repo.txt")
fi
if [[ -z $repo ]]; then
    # Early releases can discover the published repository without an application update.
    repo=$(curl --proto '=https' --proto-redir '=https' -fsSL --max-time 20 \
        https://raw.githubusercontent.com/DDGRCF/nlsh-gui/main/config/model-repo.txt 2>/dev/null || true)
fi
[[ $repo =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ ]] || { echo '请指定 NLSH_HF_REPO=用户/模型仓库' >&2; exit 2; }
temp=$(mktemp "$dir/.nlsh-download.XXXXXXXX")
trap 'rm -f -- "$temp"' EXIT
curl --proto '=https' --proto-redir '=https' -fL --retry 3 --connect-timeout 20 \
    "https://huggingface.co/$repo/resolve/main/$name" -o "$temp"
[[ $(sha256sum < "$temp") == "$digest  -" ]] || { echo '模型校验失败，原文件未改动' >&2; exit 1; }
mv -T -- "$temp" "$target"
echo "模型已安装 $target"
