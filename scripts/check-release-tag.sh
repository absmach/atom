#!/usr/bin/env bash
# Checks that a tag can be released: it is vX.Y.Z, or a pre-release such as
# vX.Y.Z-rc.1, and names the version of Atom, of its tools and of what the
# installer fetches, which `atom update` runs from the tag. What is no
# pre-release is on the main branch.
set -euo pipefail

tag="${1:-}"
fail() {
  echo "cannot release ${tag:-without a tag}: $*" >&2
  exit 1
}

[[ "${tag}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || fail "a release tag is vX.Y.Z or vX.Y.Z-rc.N"
git rev-parse --verify --quiet "refs/tags/${tag}" >/dev/null || fail "there is no such tag here"
for manifest in Cargo.toml proton/Cargo.toml; do
  crate="$(git show "${tag}:${manifest}" | sed -n 's/^version = "\(.*\)"$/\1/p' | sed -n 1p)"
  [[ "${crate}" == "${tag#v}" ]] || fail "${manifest} says ${crate}"
done
installs="$(git show "${tag}:install.sh" | sed -n 's/^version=//p')"
[[ "${installs}" == "${tag#v}" ]] || fail "install.sh installs ${installs}"

if [[ "${tag}" != *-* ]]; then
  git rev-parse --verify --quiet refs/remotes/origin/main >/dev/null || fail "fetch origin/main first"
  git merge-base --is-ancestor "${tag}" refs/remotes/origin/main || fail "it is not merged into origin/main"
fi
