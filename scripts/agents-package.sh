#!/usr/bin/env bash
# Assemble the native and UI builds with a freshly bundled runner. No deploy.
set -euo pipefail
cd "$(dirname "$0")/.."
pnpm --dir sdk/ts build >&2
WRANGLER_SEND_METRICS=false pnpm --dir agent run dry-run >&2
for file in target/release/atom ui/.next/standalone/server.js agent/.wrangler/dry-run/worker.js; do
  test -s "$file" || { echo "Missing release build: $file" >&2; exit 1; }
done
test -d ui/.next/static
if find ui/.next/standalone -name '.env*' -print -quit | grep -q .; then
  echo "Refusing dashboard build containing an environment file" >&2
  exit 1
fi
out=$(mktemp -d "${TMPDIR:-/tmp}/atom-release.XXXXXXXX")
src=docker/agents
mkdir "$out/api" "$out/ui" "$out/worker"
for svc in api ui; do
  cp "$src/$svc.fly.toml" "$out/$svc/fly.toml"
  cp "$src/Dockerfile.$svc" "$out/$svc/Dockerfile"
done
cp target/release/atom "$src/startup.sh" "$out/api/"
cp -a migrations email-templates "$out/api/"
cp -a ui/.next/standalone "$out/ui/app"
cp -a ui/.next/static "$out/ui/app/.next/static"
if test -d ui/public; then cp -a ui/public "$out/ui/app/public"; fi
cp "$src"/worker/{package.json,pnpm-lock.yaml,cloudflare.config.ts,wrangler.toml} "$out/worker/"
cp agent/.wrangler/dry-run/worker.js "$out/worker/"
printf '%s\n' "$out"
