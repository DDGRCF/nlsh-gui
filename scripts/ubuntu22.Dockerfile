# Native toolchain for Linux x86_64 releases. Rust comes from the caller's sysroot.
FROM ubuntu:22.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    g++ make clang libclang-dev cmake pkg-config ca-certificates fonts-dejavu-core python3 \
    && rm -rf /var/lib/apt/lists/*
