#!/usr/bin/env bash
# Exercise the shipped installer and archive outside the source tree.
set -euo pipefail
font_dir=$(cd "$(dirname "$0")/.." && pwd)/target/jammy
extras=()
if [[ -f $font_dir/DejaVuSans.ttf ]]; then extras=(-C "$font_dir" DejaVuSans.ttf); fi
cd "${1:?usage: tests/test-release.sh dist/vX.Y.Z}"
sha256sum -c SHA256SUMS
archive=nlsh-gui-linux-x86_64.tar.gz
runtime=${CONTAINER_ENGINE:-docker}
check_image() {
    local distro=$1 version=$2 image=$3
    echo "== $distro $version ($image) =="
    tar -cf - "$archive" SHA256SUMS install.sh "${extras[@]}" |
        "$runtime" run -i --rm "$image" bash -ec '
            source /etc/os-release
            [[ $ID == "$1" && $VERSION_ID == "$2" ]] ||
                { echo "镜像版本不匹配 $ID $VERSION_ID" >&2; exit 1; }
            mkdir /tmp/release
            tar -xf - -C /tmp/release
            if [[ -f /tmp/release/DejaVuSans.ttf && ! -d /usr/share/fonts ]]; then
                install -Dm644 /tmp/release/DejaVuSans.ttf /usr/share/fonts/DejaVuSans.ttf
            fi
            if [[ $ID == ubuntu ]] && { [[ ! -d /usr/share/fonts ]] || ! dpkg-query -W libgomp1 >/dev/null 2>&1; }; then
                apt-get update
                apt-get install -y --no-install-recommends libgomp1 fonts-dejavu-core
            elif [[ $ID == fedora && ! -d /usr/share/fonts ]]; then
                dnf -y install libgomp dejavu-sans-fonts
            fi
            cd /
            export SHELL=/bin/bash NLSH_PREFIX=/tmp/test NLSH_RELEASE_DIR=/tmp/release
            bash /tmp/release/install.sh
            /tmp/test/bin/nlsh-gui --version
            /tmp/test/bin/nlsh-gui --no-model --smoke-test
            /tmp/test/bin/nlsh-gui --remote-service list
            /tmp/test/opt/nlsh-gui/current/bin/nlsh-host --remote-service list --session main
        ' bash "$distro" "$version"
}
check_image ubuntu 22.04 "${UBUNTU22_IMAGE:-ubuntu:22.04}"
check_image ubuntu 24.04 "${UBUNTU_IMAGE:-ubuntu:24.04}"
check_image fedora 42 "${FEDORA42_IMAGE:-fedora:42}"
check_image fedora 43 "${FEDORA_IMAGE:-fedora:43}"
