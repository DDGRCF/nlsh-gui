#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
name=$(<"$root/config/native-models.txt")
[[ $name =~ ^[a-zA-Z0-9._-]+\.gguf$ ]] || exit 2
digest=$(<"$root/config/model.sha256")
[[ $digest =~ ^[a-f0-9]{64}$ ]] || exit 2
repo=${NLSH_HF_REPO:-}
dir=${1:-"$root/models"}
mkdir -p -- "$dir"
target=$dir/$name
echo "检查模型 $name" >&2
if [[ -f $target ]] && [[ $(sha256sum < "$target") == "$digest  -" ]]; then
    echo "模型已校验 $target"
    exit 0
fi
repo=${repo:-$(<"$root/config/model-repo.txt")}
[[ $repo =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ ]] || { echo '请指定 NLSH_HF_REPO=用户/模型仓库' >&2; exit 2; }
temp=$(mktemp "$dir/.nlsh-download.XXXXXXXX")
trap 'rm -f -- "$temp"' EXIT
echo "正在下载模型 $name" >&2
meter=(-sS)
if [[ -t 2 ]]; then meter=(--progress-bar --show-error); fi
curl "${meter[@]}" --proto '=https' --proto-redir '=https' -fL --retry 3 --retry-all-errors --retry-max-time 90 --connect-timeout 20 \
    "https://huggingface.co/$repo/resolve/main/$name" -o "$temp"
echo "正在校验模型 SHA-256" >&2
[[ $(sha256sum < "$temp") == "$digest  -" ]] || { echo '模型校验失败，原文件未改动' >&2; exit 1; }
mv -T -- "$temp" "$target"
echo "模型已安装 $target"
