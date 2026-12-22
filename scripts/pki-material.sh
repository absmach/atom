#!/usr/bin/env bash
# Makes the certificates Atom's PKI starts from, for local use: a root and a
# platform intermediate in certs/, and their paths in .env. Files that exist
# are kept. `make up` runs it.
set -euo pipefail
cd "$(dirname "$0")/.."

root=certs/pki-root
inter=certs/pki-platform-intermediate
mkdir -p certs

if [[ ! -f ${root}.key || ! -f ${root}.pem ]]; then
  echo "making a root certificate in certs/"
  openssl ecparam -name prime256v1 -genkey -noout -out "${root}.key"
  openssl req -x509 -new -key "${root}.key" -days 3650 -out "${root}.pem" \
    -subj "/CN=Atom Local Root" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -addext "basicConstraints=critical,CA:TRUE,pathlen:2"
fi

if [[ ! -f ${inter}.key || ! -f ${inter}.pem ]]; then
  echo "making a platform intermediate, signed by the root"
  openssl ecparam -name prime256v1 -genkey -noout -out "${inter}.key"
  openssl req -new -key "${inter}.key" -out "${inter}.csr" -subj "/CN=Atom Platform Intermediate v1"
  printf '%s\n' "basicConstraints=critical,CA:TRUE,pathlen:1" \
    "keyUsage=critical,keyCertSign,cRLSign,digitalSignature" \
    "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid,issuer" >"${inter}.ext"
  openssl x509 -req -CA "${root}.pem" -CAkey "${root}.key" -CAcreateserial \
    -in "${inter}.csr" -out "${inter}.pem" -days 1825 -extfile "${inter}.ext"
  rm -f "${inter}.csr" "${inter}.ext" "${root}.srl"
fi

# Atom's container reads these as a user of its own.
chmod 0644 "${root}.pem" "${inter}.pem" "${inter}.key"
chmod 0600 "${root}.key"

set_env() {
  if grep -q "^$1=" .env; then
    sed -i.bak "s|^$1=.*|$1=$2|" .env && rm -f .env.bak
  else
    echo "$1=$2" >>.env
  fi
}
set_env ATOM_PKI_ROOT_CERT_PATH /certs/pki-root.pem
set_env ATOM_PKI_PLATFORM_INTERMEDIATE_CERT_PATH /certs/pki-platform-intermediate.pem
set_env ATOM_PKI_PLATFORM_INTERMEDIATE_KEY_PATH /certs/pki-platform-intermediate.key
