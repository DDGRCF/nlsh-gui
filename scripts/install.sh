#!/usr/bin/env bash
# User-local installation. The model is opt-in and shared between releases.
set -euo pipefail
[[ $(uname -sm) == "Linux x86_64" ]] || { echo '需要 Linux x86_64' >&2; exit 1; }
mode=${1:-program}
[[ $mode == program || $mode == --with-model || $mode == --model-only ]] ||
    { echo 'usage: install.sh [--with-model|--model-only]' >&2; exit 2; }
prefix=${NLSH_PREFIX:-"$HOME/.local"}
[[ $prefix == /* ]] || { echo 'NLSH_PREFIX 需要绝对路径' >&2; exit 2; }
base=$prefix/opt/nlsh-gui
link=$prefix/bin/nlsh-gui
if [[ $mode == --model-only ]]; then
    exec "$base/current/scripts/download-model.sh" "$base/models"
fi
if [[ -e $link || -L $link ]]; then
    [[ $(readlink "$link") == "$base/current/bin/nlsh-gui" ]] || { echo "已有其他程序 $link" >&2; exit 1; }
fi
tag=${NLSH_VERSION:-latest}
url=https://github.com/DDGRCF/nlsh-gui/releases
if [[ $tag == latest ]]; then
    url=$url/latest/download
elif [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    url=$url/download/$tag
else
    echo '版本格式示例 v0.1.0' >&2; exit 2
fi
mkdir -p "$prefix/bin" "$base/models"
work=$(mktemp -d "$base/.install.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
cd "$work"
archive=nlsh-gui-linux-x86_64.tar.gz
for file in SHA256SUMS "$archive"; do
    if [[ -n ${NLSH_RELEASE_DIR:-} ]]; then
        cp -- "$NLSH_RELEASE_DIR/$file" .
    else
        curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 20 "$url/$file" -o "$file"
    fi
done
awk -v name="$archive" '$2==name {print $1 "  " name}' SHA256SUMS | sha256sum --check --strict -
tar --no-same-owner -xzf "$archive"
version=$(<nlsh-gui/VERSION)
[[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && ( $tag == latest || $tag == "$version" ) ]] || exit 1
nlsh-gui/bin/nlsh-gui --version
ln -s ../models nlsh-gui/models
if [[ $mode == --with-model ]]; then nlsh-gui/scripts/download-model.sh "$base/models"; fi
if [[ ! -d $base/$version ]]; then mv -T nlsh-gui "$base/$version"; fi
ln -s "$version" current
mv -Tf current "$base/current"
if [[ ! -L $link ]]; then ln -s "$base/current/bin/nlsh-gui" "$link"; fi
# A custom prefix must not register test installations in the user's desktop.
data=$prefix/share
if [[ -z ${NLSH_PREFIX:-} ]]; then data=${XDG_DATA_HOME:-"$data"}; fi
id=io.github.DDGRCF.NlshGui
assets=$base/current/packaging
install -Dm644 "$assets/$id.png" "$data/icons/hicolor/512x512/apps/$id.png"
# Exec is parsed by the desktop launcher, without a shell or PATH lookup.
exe=${link//%/%%}
exe=${exe//\\/\\\\}
exe=${exe//\"/\\\"}
exe=${exe//\$/\\$}
exe=${exe//\`/\\\`}
exe=${exe//\\/\\\\}
while IFS= read -r line; do
    if [[ $line == Exec=* ]]; then printf 'Exec="%s"\n' "$exe"; else printf '%s\n' "$line"; fi
done < "$assets/$id.desktop" > "$id.desktop"
install -Dm644 "$id.desktop" "$data/applications/$id.desktop"
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications" || true; fi
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -qtf "$data/icons/hicolor" || true; fi
echo "已安装 $link。已有会话仍使用原版本，可用 --session 新名称 启动新版。"
