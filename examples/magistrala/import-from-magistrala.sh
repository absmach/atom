#!/usr/bin/env bash
# Run import-from-magistrala.sql on a Magistrala stack's Atom database, with
# the service databases' settings from Magistrala's docker/.env.
#   examples/magistrala/import-from-magistrala.sh ~/go/src/github.com/absmach/magistrala
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
MG=${1:?usage: $0 <magistrala checkout>}
env_of() { grep -E "^$1=" "$MG/docker/.env" | tail -1 | cut -d= -f2-; }
conn() { echo "host=$(env_of MG_$1_DB_HOST) port=$(env_of MG_$1_DB_PORT) dbname=$(env_of MG_$1_DB_NAME) user=$(env_of MG_$1_DB_USER) password=$(env_of MG_$1_DB_PASS)"; }
docker exec -i "${ATOM_DB_CONTAINER:-magistrala-atom-db}" sh -c 'psql -q -U "$POSTGRES_USER" -d "$POSTGRES_DB" -v re="$1" -v alarms="$2" -v ui="$3" -f -' \
  sh "$(conn RE)" "$(conn ALARMS)" "$(conn UI_BACKEND)" < "$HERE/import-from-magistrala.sql"
