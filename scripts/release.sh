#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-package}
[[ $mode == package || $mode == publish ]] || { echo 'usage: scripts/release.sh [package|publish]' >&2; exit 2; }
[[ $(uname -sm) == "Linux x86_64" ]] || { echo '需要 Linux x86_64' >&2; exit 1; }
[[ -z $(git status --porcelain) ]] || { echo '请先检查并提交改动' >&2; exit 1; }
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/v\1/p' Cargo.toml)
[[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
repo=DDGRCF/nlsh-gui
sha=$(git rev-parse HEAD)
if [[ $mode == publish ]]; then
    [[ $(git branch --show-current) == main && $(gh repo view --json nameWithOwner --jq .nameWithOwner) == "$repo" ]] ||
        { echo '请在官方仓库的 main 分支发布' >&2; exit 1; }
    git fetch origin main --tags
    git merge-base --is-ancestor origin/main HEAD || { echo '请先同步远端 main' >&2; exit 1; }
    if git rev-parse --verify -q "refs/tags/$version^{commit}" >/dev/null; then
        released=$(git rev-parse "refs/tags/$version^{commit}")
        [[ $released != "$sha" ]] || { echo "$version 已发布，无新提交"; exit 0; }
        git merge-base --is-ancestor "$released" HEAD || { echo '版本标签与当前分支不一致' >&2; exit 1; }
        next="${version%.*}.$((10#${version##*.} + 1))"
        if git show-ref --verify --quiet "refs/tags/$next"; then echo "$next 已存在" >&2; exit 1; fi
        sed -i "/^\[workspace.package\]/,/^\[/s/^version = .*/version = \"${next#v}\"/" Cargo.toml
        sed -i "/^name = \"nlsh-/ {n;s/^version = .*/version = \"${next#v}\"/;}" Cargo.lock
        git commit -m "发布 $next" -- Cargo.toml Cargo.lock
        version=$next
        sha=$(git rev-parse HEAD)
    fi
fi

make --no-print-directory check
scripts/build-linux.sh "$sha"
binary=target/jammy/target/release/nlsh-gui
highest=$(LC_ALL=C readelf --version-info "$binary" "${binary%/*}/nlsh-host" | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sort -Vu | tail -n1)
echo "发行包 glibc 要求 $highest"
[[ -n $highest && $(printf '%s\n' "$highest" GLIBC_2.35 | sort -V | tail -n1) == GLIBC_2.35 ]] ||
    { echo '发行包需要兼容 Ubuntu 22.04 的 glibc 2.35' >&2; exit 1; }
NLSH_TEST_BIN="$binary" python3 -B tests/test-headless.py
NLSH_TEST_BIN="${binary%/*}/nlsh-host" python3 -B tests/test-headless.py
[[ $("$binary" --version) == "nlsh-gui ${version#v}" ]]
work=$(mktemp -d /tmp/nlsh-release.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
pkg=$work/nlsh-gui
mkdir -p "$pkg/bin"
git archive "$sha" LICENSE README.md AGENTS.md docs config packaging integrations \
    scripts/model/{download,serve}.sh scripts/install.sh \
    crates/nlsh-app/assets/{agent-icons,file-icons}/LICENSE.txt | tar -x -C "$pkg"
install -m755 "$binary" "${binary%/*}/nlsh-host" "$pkg/bin/"
strip --strip-debug "$pkg/bin/nlsh-gui" "$pkg/bin/nlsh-host"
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
    tests/test-install.sh "$dest"
    tests/test-release.sh "$dest"
    [[ $(git rev-parse HEAD) == "$sha" && -z $(git status --porcelain) ]]
    git push origin HEAD:main
    [[ $(gh api "repos/$repo/commits/main" --jq .sha) == "$sha" ]]
    gh release create "$version" --repo "$repo" --target "$sha" --title "nlsh-gui $version" \
       --notes-file docs/release-notes.md --draft "$dest/$archive" "$dest/SHA256SUMS" "$dest/install.sh"
    gh release edit "$version" --repo "$repo" --draft=false --latest
fi
