#!/usr/bin/env bash
# Build from a clean Git snapshot. Publishing is explicit.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/v\1/p' Cargo.toml)
[[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
mode=${1:-package}
[[ $mode == package || $mode == publish ]] || { echo 'usage: scripts/release.sh [package|publish]' >&2; exit 2; }
[[ $(uname -sm) == "Linux x86_64" ]] || { echo '需要 Linux x86_64' >&2; exit 1; }
[[ -z $(git status --porcelain) ]] || { echo '请先检查并提交改动' >&2; exit 1; }
sha=$(git rev-parse HEAD)
repo=DDGRCF/nlsh-gui
if [[ $mode == publish ]]; then
    [[ $(gh api "repos/$repo/commits/main" --jq .sha) == "$sha" ]] || { echo "远端 main 与本地不一致" >&2; exit 1; }
    [[ -z $(git ls-remote --tags origin "refs/tags/$version") ]] || { echo "版本已存在" >&2; exit 1; }
fi
export CARGO_BUILD_JOBS=1 CMAKE_BUILD_PARALLEL_LEVEL=1 MAKEFLAGS=-j1
nice -n 10 cargo test --locked --release --workspace -- --test-threads=1
nice -n 10 cargo build --locked --release -p nlsh-app
work=$(mktemp -d /tmp/nlsh-release.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
pkg=$work/nlsh-gui
mkdir -p "$pkg/bin"
git archive "$sha" LICENSE README.md AGENTS.md AGENT_API.md docs/{usage,release,release-notes,model-card}.md config packaging \
    scripts/{download-model.sh,nlsh-pi.mjs,start-inference.sh} \
    crates/nlsh-app/{assets/{agent-icons,file-icons}/LICENSE.txt,src/ui/session-read.mjs} |
    tar -x -C "$pkg"
install -m755 target/release/nlsh-gui "$pkg/bin/"
strip --strip-debug "$pkg/bin/nlsh-gui"
printf '%s\n' "$version" >"$pkg/VERSION"
archive=nlsh-gui-linux-x86_64.tar.gz
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git show -s --format=%ct "$sha")" \
    --mode='u+rwX,go+rX,go-w' -czf "$work/$archive" -C "$work" nlsh-gui
install -m755 scripts/install.sh "$work/install.sh"
(cd "$work" && sha256sum "$archive" install.sh > SHA256SUMS)
dest="dist/$version"
mkdir -p "$dest"
for file in "$archive" install.sh SHA256SUMS; do install -m644 "$work/$file" "$dest/"; done
echo "$dest/$archive"
if [[ $mode == publish ]]; then
    scripts/test-release.sh "$dest"
    [[ $(git rev-parse HEAD) == "$sha" && -z $(git status --porcelain) ]]
    gh release create "$version" --repo "$repo" --target "$sha" --title "nlsh-gui $version" \
       --notes-file docs/release-notes.md --draft "$dest/$archive" "$dest/SHA256SUMS" "$dest/install.sh"
    gh release edit "$version" --repo "$repo" --draft=false --latest
fi
