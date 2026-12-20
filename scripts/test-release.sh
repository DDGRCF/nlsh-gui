#!/usr/bin/env bash
# Test the actual archive outside the build tree, without user configuration.
set -euo pipefail
cd "${1:?usage: scripts/test-release.sh dist/vX.Y.Z}"
sha256sum -c SHA256SUMS
archive=nlsh-gui-linux-x86_64.tar.gz
runtime=${CONTAINER_ENGINE:-docker}
for image in "${UBUNTU_IMAGE:-ubuntu:24.04}" "${FEDORA_IMAGE:-fedora:43}"; do
    echo "== $image =="
    "$runtime" run -i --rm "$image" bash -ec '
        if command -v apt-get >/dev/null && { [[ ! -d /usr/share/fonts ]] || ! dpkg-query -W libgomp1 >/dev/null 2>&1; }; then
            apt-get update </dev/null
            apt-get install -y --no-install-recommends libgomp1 fonts-dejavu-core </dev/null
        elif command -v dnf >/dev/null && [[ ! -d /usr/share/fonts ]]; then
            dnf -y install libgomp dejavu-sans-fonts </dev/null
        fi
        tar -xzf - -C /tmp
        cd /
        export SHELL=/bin/bash
        /tmp/nlsh-gui/bin/nlsh-gui --version
        /tmp/nlsh-gui/bin/nlsh-gui --no-model --smoke-test
    ' < "$archive"
done
