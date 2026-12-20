#!/bin/sh
set -eu
binary=${1:?需要 nlsh-gui 测试程序路径}
dir=$(mktemp -d /tmp/nlsh-spawn-XXXXXX)
trap 'rm -f "$dir"/claude "$dir"/pi "$dir"/codex "$dir"/opencode "$dir"/agy "$dir"/invoked; rmdir "$dir"' EXIT
for name in claude pi codex opencode agy; do
    printf '#!/bin/sh\n[ "$1" != usage ] && [ -t 0 ] || exit 0\necho %s >> "$NLSH_SPAWN_FIXTURE/invoked"\nexec /bin/sleep 15\n' "$name" >"$dir/$name"
    chmod +x "$dir/$name"
done
PATH="$dir:$PATH" NLSH_SPAWN_FIXTURE="$dir" "$binary" --ignored spawn_from_dock --nocapture
