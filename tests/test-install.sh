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
bash "$src/install.sh"
v=$(readlink "$base/current")
test -x "$update"
"$NLSH_PREFIX/bin/nlsh-gui" --version
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$NLSH_PREFIX"/share/applications/*.desktop
fi
# A no-op update does not need to download the archive or create a rollback point.
mv "$NLSH_RELEASE_DIR/$archive" "$tmp/saved"
"$update"
test ! -L "$base/previous"
# Simulate an existing installation, then reject a corrupted download.
mv "$base/$v" "$base/v0.0.0"
rm "$base/v0.0.0/.sha256"
ln -sfn v0.0.0 "$base/current"
echo broken > "$NLSH_RELEASE_DIR/$archive"
if "$update" >/dev/null 2>&1; then exit 1; fi
[[ $(readlink "$base/current") == v0.0.0 ]]
mv "$tmp/saved" "$NLSH_RELEASE_DIR/$archive"
"$update"
[[ $(readlink "$base/current") == "$v" ]]
"$update" --rollback
[[ $(readlink "$base/current") == v0.0.0 ]]
echo '安装、重复更新、校验失败保护与回滚通过'
