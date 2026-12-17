#!/usr/bin/env bash
# Checks the migrations of both databases: the baseline each starts from is the
# one in scripts/migrations-baseline.sha384, and every migration has a name of
# its own version. sqlx refuses a database whose applied migrations changed, so
# an edited baseline can only be meant for new databases.
set -euo pipefail

readonly baseline="scripts/migrations-baseline.sha384"

if ! diff -u <(printf 'migrations/%s\n' 001_initial.sql sqlite/001_initial.sql) \
  <(awk '{print $2}' "${baseline}"); then
  echo "${baseline} must contain each database's baseline exactly once" >&2
  exit 1
fi

for directory in migrations migrations/sqlite; do
  declare -A versions=()
  while read -r migration; do
    if [[ ! "${migration}" =~ ^([0-9]{3})_[a-z0-9_]+\.sql$ ]]; then
      echo "Migration ${directory}/${migration} must use the NNN_name.sql form" >&2
      exit 1
    fi
    version=$((10#${BASH_REMATCH[1]}))
    if (( version < 1 )); then
      echo "Migration ${directory}/${migration} must follow the 001 baseline" >&2
      exit 1
    fi
    if [[ -n "${versions[${version}]+present}" ]]; then
      echo "Duplicate migration version ${version} in ${directory}" >&2
      exit 1
    fi
    versions["${version}"]=1
  done < <(find "${directory}" -maxdepth 1 -type f -name '*.sql' -printf '%f\n' | LC_ALL=C sort)
  unset versions
done
sha384sum --check "${baseline}"
