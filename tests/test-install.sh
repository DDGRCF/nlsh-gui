#!/usr/bin/env bash
set -euo pipefail
src=$(realpath "${1:?usage: tests/test-install.sh dist/vX.Y.Z}")
tmp=$(mktemp -d /tmp/nlsh-installer.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
export NLSH_PREFIX="$tmp/with spaces" NLSH_RELEASE_DIR="$tmp/release"
unset NLSH_VERSION
cp -r "$src" "$NLSH_RELEASE_DIR"
base=$NLSH_PREFIX/opt/nlsh-gui
update=$NLSH_PREFIX/bin/nlsh-gui-update
archive=nlsh-gui-linux-x86_64.tar.gz
bash "$src/install.sh" 2>"$tmp/install.log"
grep -q '安装完成' "$tmp/install.log"
gui=$NLSH_PREFIX/bin/nlsh-gui
v=$(readlink "$base/current")
test -x "$update"
"$gui" --version
"$gui" update --help | grep -q -- --rollback
if "$gui" update --rollback --with-model >/dev/null 2>&1; then exit 1; fi

if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$NLSH_PREFIX"/share/applications/*.desktop
fi
# A no-op update does not need to download the archive or create a rollback point.
mv "$NLSH_RELEASE_DIR/$archive" "$tmp/saved"
# The CLI must resolve a custom prefix even when called via a symlink.
env -u NLSH_PREFIX HOME="$tmp/home" "$gui" update 2>"$tmp/noop.log"
grep -q '跳过程序下载' "$tmp/noop.log"
test ! -e "$tmp/home/.local"
"$update"
test ! -L "$base/previous"
# Simulate an existing installation, then reject a corrupted download.
mv "$base/$v" "$base/v0.0.0"
rm "$base/v0.0.0/.sha256"
ln -sfn v0.0.0 "$base/current"
echo broken > "$NLSH_RELEASE_DIR/$archive"
if "$gui" update >"$tmp/corrupt.log" 2>&1; then exit 1; fi
grep -q '操作失败.*校验安装包' "$tmp/corrupt.log"
[[ $(readlink "$base/current") == v0.0.0 ]]
mv "$tmp/saved" "$NLSH_RELEASE_DIR/$archive"
"$gui" update 2>"$tmp/upgrade.log"
grep -q '更新完成' "$tmp/upgrade.log"
[[ $(readlink "$base/current") == "$v" ]]
"$gui" update --rollback 2>"$tmp/rollback.log"
grep -q '已回滚' "$tmp/rollback.log"
[[ $(readlink "$base/current") == v0.0.0 ]]
echo '安装、重复更新、校验失败保护与回滚通过'
