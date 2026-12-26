# Invoked via sh -c. $1 is the client architecture, $2 the package version.
set -eu
arch=$1
version=$2
shift 2
dir="$HOME/.local/share/nlsh-gui/remote"
host="$dir/nlsh-host-$version"
usable() {
    [ -x "$1" ] && [ "$("$1" --remote-service protocol --session main </dev/null 2>/dev/null)" = NLSH0002 ]
}
if usable "$host"; then
    :
elif usable "$HOME/.local/bin/nlsh-gui"; then
    host="$HOME/.local/bin/nlsh-gui"
else
    if [ "$(uname -sm)" != "Linux $arch" ]; then
        printf NLSHARCH
        exit 1
    fi
    umask 077
    mkdir -p "$dir"
    tmp=$(mktemp "$dir/.upload.XXXXXXXX")
    trap 'rm -f -- "$tmp"' EXIT
    if command -v gzip >/dev/null 2>&1; then
        printf NLSHGZIP
        read -r size digest
        head -c "$size" | gzip -dc > "$tmp"
    else
        printf NLSHGET1
        read -r size digest
        head -c "$size" > "$tmp"
    fi
    actual=$(sha256sum < "$tmp")
    [ "${actual%% *}" = "$digest" ] || exit 1
    chmod 700 "$tmp"
    if ! usable "$tmp"; then
        printf NLSHDEPS
        exit 1
    fi
    mv -fT "$tmp" "$host"
    trap - EXIT
fi
printf NLSHOK01
exec "$host" --remote-service "$@"
