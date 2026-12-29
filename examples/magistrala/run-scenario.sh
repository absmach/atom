#!/usr/bin/env bash
# Magistrala on Atom + Proton, end to end: a fresh database, Atom on this app,
# and scenario.py over HTTP. Needs a built Atom and a Postgres you can create
# databases on.
#   PG=postgres://atom:atom@127.0.0.1:5432 BIN=target/debug/atom-server examples/magistrala/run-scenario.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
PG=${PG:-postgres://atom:atom@127.0.0.1:5432}
BIN=${BIN:-$HERE/../../target/debug/atom-server}
PORT=${PORT:-18100}
DB=${DB:-atom_magistrala_scenario}
psql -q "$PG/postgres" -c "DROP DATABASE IF EXISTS $DB WITH (FORCE)" -c "CREATE DATABASE $DB" >/dev/null
# Throwaway keys and secrets: this database is made for one run.
export ATOM_KEY_ENCRYPTION_KEY=$(openssl rand -base64 32) ATOM_KEY_ENCRYPTION_KEY_ID=scenario:v1
export ATOM_PKI_CA_KEY_ENCRYPTION_KEY=$(openssl rand -base64 32) ATOM_PKI_CA_KEY_ENCRYPTION_KEY_ID=scenario:pki:v1
export ADMIN_SECRET="Scenario-$(openssl rand -hex 8)"
export DATABASE_URL=$PG/$DB LISTEN_ADDR=127.0.0.1:$PORT GRPC_ADDR=127.0.0.1:$((PORT + 1))
export ATOM_ALLOW_UNVERIFIED_EMAIL_LOGIN=true ATOM_SELF_REGISTRATION_ENABLED=true ATOM_RATE_LIMIT_ENABLED=false RUST_LOG=warn
export ATOM_APP_DIR=$HERE ATOM_APP_WITHOUT=files
"$BIN" > "${TMPDIR:-/tmp}/atom-magistrala-scenario.log" 2>&1 &
PID=$!
for _ in $(seq 1 90); do curl -sf -o /dev/null "http://127.0.0.1:$PORT/health" && break; sleep 1; done
python3 "$HERE/scenario.py" "http://127.0.0.1:$PORT" "$PG/$DB" "$ADMIN_SECRET"
R=$?
kill $PID; wait $PID 2>/dev/null
exit $R
