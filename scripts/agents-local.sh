#!/usr/bin/env bash
# Disposable two-tenant run. The fixture creates local credentials and a mail sink.
set -euo pipefail
cd "$(dirname "$0")/.."
pnpm --dir sdk/ts install --frozen-lockfile
pnpm --dir sdk/ts build
pnpm --dir agent install --frozen-lockfile
# Keep the disposable build small. Respect an operator's target and flags.
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
if [[ $(rustc -vV) == *"host: x86_64-unknown-linux-gnu"* &&
      -z ${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER:-} &&
      -z ${RUSTFLAGS:-} && -z ${CARGO_ENCODED_RUSTFLAGS:-} &&
      -x $(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/ld.lld ]] &&
    ! (command -v clang >/dev/null && command -v mold >/dev/null); then
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc
    export RUSTFLAGS="-C link-arg=-fuse-ld=lld"
fi
cargo build --locked --bin atom
python3 scripts/agents-e2e.py
