#!/bin/sh
# 在测试用 Wayland 会话中运行。参数为 cargo test --no-run 输出的测试二进制路径。
set -eu
binary=${1:?请传入 nlsh-gui 测试二进制路径}
dir=$(mktemp -d /tmp/nlsh-handoff-XXXXXX)
file="$dir/.claude/projects/test/source-42.jsonl"
mkdir -p "$(dirname "$file")"
printf '%s\n' '{"type":"user","message":{"role":"user","content":"private-marker"}}' > "$file"
trap 'rm -f "$file" "$dir/claude" "$dir/codex" "$dir/received" "$dir/injected" "$dir/agents.json" "$dir/nova-cli" "$dir/test42.jsonl" "$dir/atlas-cli" "$dir/atlas-result"; rmdir "$dir/.claude/projects/test" "$dir/.claude/projects" "$dir/.claude" "$dir"' EXIT
export NLSH_AGENTS_FILE="$dir/agents.json"
printf '[{"id":"nova","program":"nova-cli","aliases":["星云"],"session_dir":"%s","session_flag":"--session"},{"id":"atlas","program":"atlas-cli","prompt_flag":"--prompt"}]' "$dir" > "$NLSH_AGENTS_FILE"
echo '{"role":"user","text":"generic marker"}' > "$dir/test42.jsonl"
ln -s /bin/sleep "$dir/nova-cli"
ln -s /bin/sleep "$dir/claude"
cat > "$dir/codex" <<'EOF'
#!/bin/sh
printf '%s' "$1" > received
EOF
cat > "$dir/atlas-cli" <<'EOF'
#!/bin/sh
test "$1" = "--prompt" && printf '%s' "$2" > atlas-result
EOF
chmod +x "$dir/codex" "$dir/atlas-cli"
NLSH_HANDOFF_FIXTURE="$dir" PATH="$dir:$PATH" "$binary" --ignored handoff_between_live_panes --nocapture
