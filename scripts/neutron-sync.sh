#!/usr/bin/env bash
#
# Keep crates/neutron-core a faithful copy of Neutron's neutron-core.
#
#   scripts/neutron-sync.sh sync   copy Neutron's committed HEAD into Atom
#   scripts/neutron-sync.sh check  fail if the copy differs from the commit in REF
#
# NEUTRON names the Neutron checkout (default ../neutron). Only committed files
# are copied, so an uncommitted change in Neutron never reaches Atom unnoticed.
#
# The copy is Neutron's src/, tests/ and prelude/, plus the example projects
# its tests read, as fixtures/. Two things differ from Neutron, both mechanical
# and repeated by `check`: test paths to ../../examples point at fixtures/, and
# the code is formatted with rustfmt, as Atom's CI requires. Cargo.toml is
# Atom's own; this script fails when Neutron's dependencies change, so the
# manifest is updated by hand. See crates/neutron-core/VENDOR.md.

set -euo pipefail

readonly MODE="${1:-}"
readonly NEUTRON="${NEUTRON:-../neutron}"
readonly DEST="crates/neutron-core"
readonly REF_FILE="${DEST}/REF"
readonly PARTS=(src tests prelude fixtures)

if [[ "${MODE}" != sync && "${MODE}" != check ]]; then
  echo "usage: $0 sync|check   (NEUTRON=${NEUTRON})" >&2
  exit 2
fi
if [[ ! -f "${DEST}/Cargo.toml" ]]; then
  echo "error: ${DEST}/Cargo.toml not found; run from Atom's repository root" >&2
  exit 2
fi
if ! git -C "${NEUTRON}" rev-parse --git-dir >/dev/null 2>&1; then
  echo "error: no Neutron checkout at ${NEUTRON}; set NEUTRON=/path/to/neutron" >&2
  exit 2
fi

if [[ "${MODE}" == sync ]]; then
  rev="$(git -C "${NEUTRON}" rev-parse HEAD)"
  if [[ -n "$(git -C "${NEUTRON}" status --porcelain -- crates/neutron-core examples)" ]]; then
    echo "warning: ${NEUTRON} has uncommitted changes in neutron-core or examples;" >&2
    echo "         copying the committed ${rev:0:12}, not the working tree" >&2
  fi
else
  rev="$(tr -d '[:space:]' <"${REF_FILE}")"
fi
if [[ ! "${rev}" =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ ]]; then
  echo "error: '${rev}' is not a full commit id" >&2
  exit 2
fi

work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT

# Neutron as of ${rev}, transformed the way Atom keeps it.
git -C "${NEUTRON}" archive "${rev}" crates/neutron-core examples | tar -x -C "${work}"
out="${work}/out"
mkdir -p "${out}"
for part in src tests prelude; do
  cp -R "${work}/crates/neutron-core/${part}" "${out}/${part}"
done
cp -R "${work}/examples" "${out}/fixtures"
grep -rl '"../../examples' "${out}/src" "${out}/tests" | while read -r f; do
  sed -i.bak 's#"\.\./\.\./examples#"fixtures#g' "${f}" && rm -f "${f}.bak"
done
rustfmt --edition 2021 "${out}/src/lib.rs" "${out}"/tests/*.rs

# Neutron's dependencies must be the ones Atom's manifest declares.
deps() { sed -n '/^\[dependencies\]/,/^\[/p' "$1" | grep -oE '^[a-z0-9_-]+' | sort; }
if ! diff <(deps "${work}/crates/neutron-core/Cargo.toml") <(deps "${DEST}/Cargo.toml") >/dev/null; then
  echo "error: neutron-core's dependencies changed in ${rev:0:12}:" >&2
  diff <(deps "${work}/crates/neutron-core/Cargo.toml") <(deps "${DEST}/Cargo.toml") >&2 || true
  echo "       (< Neutron, > Atom) — update ${DEST}/Cargo.toml to match, then sync again" >&2
  exit 1
fi

if [[ "${MODE}" == sync ]]; then
  for part in "${PARTS[@]}"; do
    rm -rf "${DEST:?}/${part}"
    cp -R "${out}/${part}" "${DEST}/${part}"
  done
  echo "${rev}" >"${REF_FILE}"
  echo "synced ${DEST} from ${NEUTRON} at ${rev:0:12}"
  exit 0
fi

drift=0
for part in "${PARTS[@]}"; do
  diff -ru "${out}/${part}" "${DEST}/${part}" || drift=1
done
if [[ "${drift}" -eq 0 ]]; then
  echo "${DEST} matches Neutron at ${rev:0:12}"
  head="$(git -C "${NEUTRON}" rev-parse HEAD)"
  [[ "${head}" == "${rev}" ]] || echo "note: Neutron's HEAD is ${head:0:12}; 'make neutron-sync' to take it"
  exit 0
fi
cat >&2 <<EOF

error: ${DEST} differs from Neutron at ${rev:0:12}

The diff above reads: Neutron (-) versus Atom's copy (+). Make the change in
Neutron, commit it there, then run 'make neutron-sync'.
EOF
exit 1
