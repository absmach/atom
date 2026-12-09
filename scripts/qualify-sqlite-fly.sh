#!/usr/bin/env bash
# Local end-to-end Fly/SQLite qualification (no live Fly.io deploy):
#   AppSpec v1 apply -> @absmach/atom-sdk -> compatible AppSpec regeneration ->
#   SIGTERM autostop (WAL checkpoint + lock cleanup) -> sqlite backup & verify ->
#   isolated restored instance verification -> primary autostart + lock contention.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export RUSTFLAGS="${RUSTFLAGS:--C linker=cc}"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER:-cc}"

WORKDIR="${ATOM_QUAL_WORKDIR:-$(mktemp -d "${TMPDIR:-/tmp}/atom-fly-qual.XXXXXX")}"
SERVER_PID=""

cleanup() {
  if [[ -n "$SERVER_PID" ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill -TERM "$SERVER_PID" 2>/dev/null || true
    wait "$SERVER_PID" 2>/dev/null || true
  fi
  if [[ -z "${ATOM_QUAL_KEEP_WORKDIR:-}" ]]; then
    rm -rf "$WORKDIR"
  fi
}
trap cleanup EXIT

free_port() {
  python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
}

wait_ready() {
  local base_url="$1"
  local pid="$2"
  for _ in $(seq 1 120); do
    if ! kill -0 "$pid" 2>/dev/null; then
      echo "Atom process $pid exited before readiness" >&2
      return 1
    fi
    if curl -fsS "${base_url}/health/ready" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.25
  done
  echo "Timed out waiting for ${base_url}/health/ready" >&2
  return 1
}

stop_server() {
  local pid="$1"
  local db_file="$2"
  kill -TERM "$pid"
  wait "$pid"
  SERVER_PID=""
  if [[ -e "${db_file}.atom-lock" ]]; then
    echo "Expected lock file ${db_file}.atom-lock to be removed on SIGTERM" >&2
    return 1
  fi
  if [[ -e "${db_file}-wal" ]]; then
    local wal_size
    wal_size="$(wc -c < "${db_file}-wal")"
    if [[ "$wal_size" -ne 0 ]]; then
      echo "Expected WAL ${db_file}-wal to be truncated to 0 bytes, got ${wal_size}" >&2
      return 1
    fi
  fi
}

mkdir -p "$WORKDIR/data" "$WORKDIR/blobs" "$WORKDIR/backups" "$WORKDIR/restored/blobs"

if [[ -z "${ATOM_BIN:-}" ]]; then
  cargo build --locked --bin atom
  TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
  ATOM_BIN="$TARGET_DIR/debug/atom"
fi

pnpm --dir sdk/ts build

DB_PATH="$WORKDIR/data/atom.db"
DB_URL="sqlite://${DB_PATH}"
KEK_B64="$(python3 - <<'PY'
import base64
print(base64.b64encode(b"\x2a" * 32).decode())
PY
)"
ADMIN_SECRET="Fly-Sqlite-Local-Qual-42!"
TENANT_ID="$(python3 - <<'PY'
import uuid
print(uuid.uuid4())
PY
)"
APP_ID="$(python3 - <<'PY'
import uuid
print(uuid.uuid4())
PY
)"
export ATOM_QUAL_TENANT_ID="$TENANT_ID"
export ATOM_QUAL_ADMIN_SECRET="$ADMIN_SECRET"

cat >"$WORKDIR/bootstrap.yaml" <<EOF
tenants:
  - id: ${TENANT_ID}
    name: fly-qual
    alias: fly-qual
EOF

cat >"$WORKDIR/spec-v1.yaml" <<EOF
schema_version: 1
app:
  id: ${APP_ID}
  key: fly-qual-app
  name: Fly Qual App
  environment: production
  tenant_id: ${TENANT_ID}
auth:
  default_member_roles: [member]
collections:
  - kind: tasks
    display_name: Tasks
    enforced: true
    schema:
      version: 1
      json_schema:
        type: object
        additionalProperties: false
        required: [title, done, estimate]
        properties:
          title: { type: string }
          done: { type: boolean }
          estimate: { type: integer }
actions:
  - name: task.complete
    applicability:
      - object_kind: resource
        object_type: resource:tasks
permission_blocks:
  - key: member-tasks-create
    scope:
      mode: object_type
      tenant_id: ${TENANT_ID}
      object_kind: resource
      object_type: resource:tasks
    actions: [create]
    effect: allow
  - key: member-tasks-owner
    scope:
      mode: owner
      tenant_id: ${TENANT_ID}
      object_kind: resource
      object_type: resource:tasks
    actions: [read, write, manage, delete, task.complete]
    effect: allow
roles:
  - key: member
    name: member
    permission_blocks: [member-tasks-create, member-tasks-owner]
EOF

cat >"$WORKDIR/spec-v2.json" <<EOF
{
  "schema_version": 1,
  "app": {
    "id": "${APP_ID}",
    "key": "fly-qual-app",
    "name": "Fly Qual App",
    "environment": "production",
    "tenant_id": "${TENANT_ID}"
  },
  "auth": {
    "default_member_roles": ["member"]
  },
  "collections": [
    {
      "kind": "tasks",
      "display_name": "Tasks",
      "enforced": true,
      "schema": {
        "version": 2,
        "json_schema": {
          "type": "object",
          "additionalProperties": false,
          "required": ["title", "done", "estimate"],
          "properties": {
            "title": { "type": "string" },
            "done": { "type": "boolean" },
            "estimate": { "type": "integer" },
            "priority": { "type": "string" }
          }
        }
      }
    }
  ],
  "actions": [
    {
      "name": "task.complete",
      "applicability": [
        { "object_kind": "resource", "object_type": "resource:tasks" }
      ]
    }
  ],
  "permission_blocks": [
    {
      "key": "member-tasks-create",
      "scope": {
        "mode": "object_type",
        "tenant_id": "${TENANT_ID}",
        "object_kind": "resource",
        "object_type": "resource:tasks"
      },
      "actions": ["create"],
      "effect": "allow"
    },
    {
      "key": "member-tasks-owner",
      "scope": {
        "mode": "owner",
        "tenant_id": "${TENANT_ID}",
        "object_kind": "resource",
        "object_type": "resource:tasks"
      },
      "actions": ["read", "write", "manage", "delete", "task.complete"],
      "effect": "allow"
    }
  ],
  "roles": [
    {
      "key": "member",
      "name": "member",
      "permission_blocks": ["member-tasks-create", "member-tasks-owner"]
    }
  ]
}
EOF

export DATABASE_URL="$DB_URL"
export ADMIN_SECRET
export ATOM_KEY_ENCRYPTION_KEY="$KEK_B64"
export ATOM_KEY_ENCRYPTION_KEY_ID="fly-qual:v1"
export ATOM_REFRESH_TOKENS_ENABLED="true"
export ATOM_STORAGE_BACKEND="local"
export ATOM_STORAGE_LOCAL_PATH="$WORKDIR/blobs"
export ATOM_SELF_REGISTRATION_ENABLED="true"
export ATOM_ALLOW_UNVERIFIED_EMAIL_LOGIN="true"
export ATOM_LOG_LEVEL="warn"
export ATOM_METRICS_ENABLED="false"
export ATOM_HTTP_SHUTDOWN_DRAIN_TIMEOUT_SECS="5"

echo "==> Running atom migrate & atom bootstrap"
"$ATOM_BIN" migrate
"$ATOM_BIN" bootstrap --file "$WORKDIR/bootstrap.yaml"

echo "==> Verifying atom api --no-grpc readiness"
HTTP_PORT="$(free_port)"
GRPC_PORT="$(free_port)"
export LISTEN_ADDR="127.0.0.1:${HTTP_PORT}"
export GRPC_ADDR="127.0.0.1:${GRPC_PORT}"
export ATOM_PUBLIC_BASE_URL="http://127.0.0.1:${HTTP_PORT}"
"$ATOM_BIN" api --no-grpc &
SERVER_PID=$!
wait_ready "$ATOM_PUBLIC_BASE_URL" "$SERVER_PID"
python3 - "$ATOM_PUBLIC_BASE_URL" <<'PY'
import json, sys, urllib.request
body = json.loads(urllib.request.urlopen(sys.argv[1] + "/health/ready").read())
assert body["status"] == "ok", body
assert body["grpc_ready"]["status"] == "disabled", body
PY
stop_server "$SERVER_PID" "$DB_PATH"

echo "==> Applying AppSpec v1"
"$ATOM_BIN" appspec plan --file "$WORKDIR/spec-v1.yaml" --json >/dev/null
"$ATOM_BIN" appspec apply --file "$WORKDIR/spec-v1.yaml" --json >/dev/null

echo "==> Starting primary atom serve"
HTTP_PORT="$(free_port)"
GRPC_PORT="$(free_port)"
export LISTEN_ADDR="127.0.0.1:${HTTP_PORT}"
export GRPC_ADDR="127.0.0.1:${GRPC_PORT}"
export ATOM_PUBLIC_BASE_URL="http://127.0.0.1:${HTTP_PORT}"
"$ATOM_BIN" serve &
SERVER_PID=$!
wait_ready "$ATOM_PUBLIC_BASE_URL" "$SERVER_PID"

echo "==> Checking SQLite single-owner contention while primary is running"
if CONTEND_OUT="$("$ATOM_BIN" migrate 2>&1)"; then
  echo "Expected atom migrate to fail under single-owner lock" >&2
  exit 1
fi
grep -q "already owns this SQLite database" <<<"$CONTEND_OUT"

echo "==> Driving @absmach/atom-sdk phase 1 (auth, single-flight refresh, CRUD, batch, files)"
STATE_JSON="$WORKDIR/sdk-state.json"
node scripts/qualify-sqlite-fly-sdk.mjs phase1 "$ATOM_PUBLIC_BASE_URL" "$STATE_JSON"

echo "==> Applying compatible regenerated AppSpec v2 via live GraphQL API"
python3 - "$ATOM_PUBLIC_BASE_URL" "$ADMIN_SECRET" "$WORKDIR/spec-v2.json" <<'PY'
import json, sys, urllib.request, uuid

base_url, secret, spec_path = sys.argv[1:4]
login_req = urllib.request.Request(
    f"{base_url}/auth/login",
    data=json.dumps({
        "identifier": "00000000-0000-0000-0000-000000000001",
        "secret": secret,
    }).encode(),
    headers={"Content-Type": "application/json"},
)
token = json.loads(urllib.request.urlopen(login_req).read())["token"]
with open(spec_path) as f:
    spec = json.load(f)

def gql(query, variables):
    req = urllib.request.Request(
        f"{base_url}/graphql",
        data=json.dumps({"query": query, "variables": variables}).encode(),
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {token}",
        },
    )
    res = json.loads(urllib.request.urlopen(req).read())
    assert "errors" not in res, res
    return res["data"]

plan = gql(
    "query Plan($input: PlanAppSpecInput!) { planAppSpec(input: $input) { compatible blocked } }",
    {"input": {"spec": spec}},
)["planAppSpec"]
assert plan["compatible"] is True and plan["blocked"] == 0, plan

gql(
    "mutation Apply($input: ApplyAppSpecInput!) { applyAppSpec(input: $input) { revision } }",
    {"input": {"requestId": str(uuid.uuid4()), "spec": spec, "expectedRevision": 1}},
)
PY
node scripts/qualify-sqlite-fly-sdk.mjs phase2 "$ATOM_PUBLIC_BASE_URL" "$STATE_JSON"

echo "==> Simulating Fly autostop (SIGTERM)"
stop_server "$SERVER_PID" "$DB_PATH"

echo "==> Running offline sqlite backup + verify-restore"
SNAP_DB="$WORKDIR/backups/snap.db"
"$ATOM_BIN" sqlite backup --out "$SNAP_DB" --blobs-dir "$WORKDIR/blobs" --json >/dev/null
VERIFY_OUT="$(env -u DATABASE_URL "$ATOM_BIN" sqlite verify-restore --file "$SNAP_DB" --json)"
python3 - "$VERIFY_OUT" <<'PY'
import json, sys
rep = json.loads(sys.argv[1])
assert rep["integrity_ok"] is True, rep
assert rep["foreign_keys_ok"] is True, rep
assert rep["failed_migrations"] == 0, rep
PY

echo "==> Verifying isolated restored instance"
cp "$SNAP_DB" "$WORKDIR/restored/atom.db"
cp -R "$WORKDIR/backups/snap.db.blobs/." "$WORKDIR/restored/blobs/"
RESTORED_PORT="$(free_port)"
RESTORED_GRPC="$(free_port)"
DATABASE_URL="sqlite://${WORKDIR}/restored/atom.db" \
LISTEN_ADDR="127.0.0.1:${RESTORED_PORT}" \
GRPC_ADDR="127.0.0.1:${RESTORED_GRPC}" \
ATOM_PUBLIC_BASE_URL="http://127.0.0.1:${RESTORED_PORT}" \
ATOM_STORAGE_LOCAL_PATH="$WORKDIR/restored/blobs" \
"$ATOM_BIN" serve &
SERVER_PID=$!
wait_ready "http://127.0.0.1:${RESTORED_PORT}" "$SERVER_PID"
node scripts/qualify-sqlite-fly-sdk.mjs verify-restored "http://127.0.0.1:${RESTORED_PORT}" "$STATE_JSON"
stop_server "$SERVER_PID" "$WORKDIR/restored/atom.db"

echo "==> Simulating Fly autostart on primary SQLite DB"
HTTP_PORT="$(free_port)"
GRPC_PORT="$(free_port)"
export LISTEN_ADDR="127.0.0.1:${HTTP_PORT}"
export GRPC_ADDR="127.0.0.1:${GRPC_PORT}"
export ATOM_PUBLIC_BASE_URL="http://127.0.0.1:${HTTP_PORT}"
"$ATOM_BIN" serve &
SERVER_PID=$!
wait_ready "$ATOM_PUBLIC_BASE_URL" "$SERVER_PID"
node scripts/qualify-sqlite-fly-sdk.mjs verify-autostart "$ATOM_PUBLIC_BASE_URL" "$STATE_JSON"
stop_server "$SERVER_PID" "$DB_PATH"

echo "Local Fly/SQLite qualification PASSED"
