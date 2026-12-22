#!/usr/bin/env bash
# Compile native dependencies and link the final executable against Jammy's libc.
set -euo pipefail
cd "$(dirname "$0")/.."
sha=${1:-HEAD}
runtime=${CONTAINER_ENGINE:-docker}
user_args=(--user "$(id -u):$(id -g)")
if [[ ${runtime##*/} == podman ]]; then user_args+=(--userns=keep-id); fi
image=${NLSH_BUILD_IMAGE:-nlsh-build:ubuntu22}
if [[ -z ${NLSH_BUILD_IMAGE:-} ]]; then
    "$runtime" build -t "$image" - < scripts/ubuntu22.Dockerfile
fi

# Never relabel the user's Rust toolchain or mount Cargo credentials in a container.
# Only copy public registry data, and keep this cache separate from native builds.
root=$(rustc --print sysroot)
cache="$PWD/target/jammy"
triple=x86_64-unknown-linux-gnu
toolchain="rust-$(rustc -vV | sed -n 's/^commit-hash: //p')"
mkdir -p "$cache"/{"$toolchain"/bin,"$toolchain"/lib/rustlib,cargo/registry/{index,cache}}
cp -u "$root"/bin/{cargo,rustc,rustdoc} "$cache/$toolchain/bin/"
cp -u "$root"/lib/*.so* "$cache/$toolchain/lib/"
cp -Ru "$root/lib/rustlib/$triple" "$cache/$toolchain/lib/rustlib/"
for kind in index cache; do
    cp -Ru "${CARGO_HOME:-$HOME/.cargo}"/registry/"$kind"/index.crates.io-* "$cache/cargo/registry/$kind/"
done

git archive "$sha" Cargo.lock Cargo.toml .cargo/config.toml crates config integrations packaging scripts/install.sh |
    "$runtime" run --rm -i --network=none "${user_args[@]}" \
        -v "$cache:/build:Z" -e RUST_ROOT="/build/$toolchain" -e HOME=/tmp -e CARGO_HOME=/build/cargo -e CARGO_TARGET_DIR=/build/target \
        -e CARGO_BUILD_JOBS=1 -e CMAKE_BUILD_PARALLEL_LEVEL=1 -e MAKEFLAGS=-j1 \
        "$image" bash -ec '
            source /etc/os-release
            [[ $ID == ubuntu && $VERSION_ID == 22.04 ]] || { echo "构建环境需要 Ubuntu 22.04" >&2; exit 1; }
            export PATH="$RUST_ROOT/bin:$PATH"
            mkdir /tmp/source && cd /tmp/source
            tar xmf -
            cp /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf /build/DejaVuSans.ttf
            nice -n 10 cargo build --frozen --release -p nlsh-app
        '
