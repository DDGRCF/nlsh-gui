#!/usr/bin/env bash
# Portable bootstrap and updater for a user-local installation.
set -euo pipefail
stage='准备安装环境'
work=
progress() {
    stage=$1
    printf 'nlsh-gui · %s\n' "$stage" >&2
}
finish() {
    local status=$?
    if (( status != 0 )); then
        printf 'nlsh-gui · 操作失败（%s，退出码 %d）\n' "$stage" "$status" >&2
    fi
    if [[ -n $work ]]; then rm -rf -- "$work"; fi
}
trap finish EXIT
[[ $(uname -sm) == "Linux x86_64" ]] || { echo '需要 Linux x86_64' >&2; exit 1; }
mode=${1:-program}
case "$mode" in
    program|--with-model|--model-only|--rollback) ;;
    *) echo 'usage: install.sh [--with-model|--model-only|--rollback]' >&2; exit 2 ;;
esac
if [[ ${0##*/} == nlsh-gui-update && -z ${NLSH_PREFIX:-} ]]; then
    installed=$(cd "$(dirname "$0")/.." && pwd)
    if [[ $installed != "$HOME/.local" ]]; then NLSH_PREFIX=$installed; fi
fi
prefix=${NLSH_PREFIX:-"$HOME/.local"}
[[ $prefix == /* && $prefix != *$'\n'* ]] || { echo 'NLSH_PREFIX 需要绝对路径' >&2; exit 2; }
base=$prefix/opt/nlsh-gui
link=$prefix/bin/nlsh-gui
updater=$prefix/bin/nlsh-gui-update
if [[ -e $link || -L $link ]]; then
    [[ $(readlink "$link") == "$base/current/bin/nlsh-gui" ]] || { echo "已有其他程序 $link" >&2; exit 1; }
fi
if [[ -e $updater || -L $updater ]]; then
    [[ $(readlink "$updater") == "$base/update.sh" ]] || { echo "已有其他程序 $updater" >&2; exit 1; }
fi
mkdir -p "$prefix/bin" "$base/models"
exec 9>"$base/install.lock"
flock -n 9 || { echo '另一个安装任务尚未结束' >&2; exit 1; }
old=$(readlink "$base/current" || true)
download_model() {
    local script=$1/scripts/model/download.sh
    if [[ ! -x $script ]]; then script=$1/scripts/download-model.sh; fi
    [[ -x $script ]] || { echo '请先安装程序' >&2; exit 1; }
    progress "检查默认模型"
    "$script" "$base/models"
}
if [[ $mode == --model-only ]]; then
    download_model "$base/current"
    exit 0
fi
if [[ -n ${NLSH_RELEASE_DIR:-} ]]; then NLSH_RELEASE_DIR=$(realpath "$NLSH_RELEASE_DIR"); fi
work=$(mktemp -d "$base/.install.XXXXXXXX")
cd "$work"
if [[ $mode == --rollback ]]; then
    progress "检查可回滚版本"
    next=$(readlink "$base/previous" || true)
    [[ $next =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[a-f0-9]+)?$ && -x $base/$next/bin/nlsh-gui ]] ||
        { echo '没有可回滚的版本' >&2; exit 1; }
else
    tag=${NLSH_VERSION:-latest}
    url=https://github.com/DDGRCF/nlsh-gui/releases
    if [[ $tag == latest ]]; then
        url=$url/latest/download
    elif [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        url=$url/download/$tag
    else
        echo '版本格式示例 v0.1.1' >&2; exit 2
    fi
    fetch() {
        if [[ -n ${NLSH_RELEASE_DIR:-} ]]; then
            progress "读取本地文件 $1"
            cp -- "$NLSH_RELEASE_DIR/$1" .
        else
            progress "下载 $1"
            local meter=(-sS)
            if [[ -t 2 && $1 != SHA256SUMS ]]; then meter=(--progress-bar --show-error); fi
            curl --proto '=https' --proto-redir '=https' -fL "${meter[@]}" --retry 3 --retry-all-errors --retry-max-time 90 --connect-timeout 20 "$url/$1" -o "$1"
        fi
    }
    archive=nlsh-gui-linux-x86_64.tar.gz
    if [[ -n $old ]]; then
        progress "检查更新，当前版本 ${old%%-*}，目标 $tag"
    else
        progress "准备安装，目标 $tag"
    fi
    fetch SHA256SUMS
    digest=$(awk -v name="$archive" '$2==name {print $1}' SHA256SUMS)
    [[ $digest =~ ^[0-9a-f]{64}$ ]] || { echo '无效的发布校验文件' >&2; exit 1; }
    if [[ -f $base/current/.sha256 && $(<"$base/current/.sha256") == "$digest" && -x $base/current/bin/nlsh-gui ]]; then
        next=$old
        progress "已是目标版本 ${old%%-*}，跳过程序下载"
    else
        fetch "$archive"
        progress "校验安装包 SHA-256"
        printf '%s  %s\n' "$digest" "$archive" | sha256sum --check --strict -
        progress "解压并检查程序版本"
        tar --no-same-owner -xzf "$archive"
        version=$(<nlsh-gui/VERSION)
        [[ $version =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && ( $tag == latest || $tag == "$version" ) ]] || exit 1
        [[ $(nlsh-gui/bin/nlsh-gui --version) == "nlsh-gui ${version#v}" ]] || exit 1
        progress "已验证 $version"
        ln -s ../models nlsh-gui/models
        echo "$digest" > nlsh-gui/.sha256
        next=$version-${digest:0:12}
        if [[ ! -d $base/$next ]]; then mv -T nlsh-gui "$base/$next"; fi
    fi
    # Preserve the previous model choice. A fresh install is terminal-only by default.
    if [[ $mode == --with-model ]] || [[ -f $base/current/config/native-models.txt &&
        -f "$base/models/$(<"$base/current/config/native-models.txt")" ]]; then
        download_model "$base/$next"
    fi
fi
progress "检查可执行文件并注册桌面入口"
"$base/$next/bin/nlsh-gui" --version
assets=$base/$next/packaging
# A custom prefix must not register test installations in the user's desktop.
data=$prefix/share
if [[ -z ${NLSH_PREFIX:-} ]]; then data=${XDG_DATA_HOME:-"$data"}; fi
id=io.github.DDGRCF.NlshGui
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
if [[ -f $base/$next/scripts/install.sh ]]; then
    install -m755 "$base/$next/scripts/install.sh" update.sh
    mv -Tf update.sh "$base/update.sh"
    if [[ ! -L $updater ]]; then ln -s "$base/update.sh" "$updater"; fi
fi
if [[ $old != "$next" ]]; then
    if [[ -n $old ]]; then
        ln -s "$old" previous
        mv -Tf previous "$base/previous"
    fi
    ln -s "$next" current
    mv -Tf current "$base/current"
fi
if [[ ! -L $link ]]; then ln -s "$base/current/bin/nlsh-gui" "$link"; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications" || true; fi
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -qtf "$data/icons/hicolor" || true; fi
if [[ $mode == --rollback ]]; then
    progress "已回滚到 ${next%%-*}"
elif [[ -z $old ]]; then
    progress "安装完成 ${next%%-*} · $link"
elif [[ $old != "$next" ]]; then
    progress "更新完成 ${old%%-*} → ${next%%-*}"
else
    progress "检查完成，无需更新程序"
fi
if [[ -n $old && $old != "$next" ]]; then
    echo "已有会话仍使用原版本，可用 nlsh-gui --session 新名称 启动新版。"
fi
