#!/bin/sh
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
server=${LLAMA_SERVER:-llama-server}
if [ -z "${LLAMA_SERVER:-}" ] && [ -x "$root/target/llama-cuda/llama-server" ]; then
    server="$root/target/llama-cuda/llama-server"
    export LD_LIBRARY_PATH="$root/target/llama-cuda${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
if ! command -v "$server" >/dev/null; then
    echo "请安装 CUDA 版 llama-server，或设置 LLAMA_SERVER 指向可执行文件" >&2
    exit 1
fi
model=${1:-}
if [ -z "$model" ]; then
    while IFS= read -r name; do
        if [ -f "$root/models/$name" ]; then
            model="$root/models/$name"
            break
        fi
    done < "$root/config/native-models.txt"
    if [ -z "$model" ]; then
        echo "未找到原生模型，请指定 GGUF 文件路径" >&2
        exit 1
    fi
fi
exec "$server" --host 127.0.0.1 --port "${NLSH_GUI_INFERENCE_PORT:-1238}" \
    --alias default -m "$model" \
    -ngl 99 -c 4096 -np 1 --reasoning-budget 0 --no-webui
