#!/usr/bin/env bash
# Disposable two-tenant run. The fixture creates local credentials and a mail sink.
set -euo pipefail
cd "$(dirname "$0")/.."
pnpm --dir sdk/ts install --frozen-lockfile
pnpm --dir sdk/ts build
pnpm --dir agent install --frozen-lockfile
cargo build --locked --bin atom
python3 scripts/agents-e2e.py
