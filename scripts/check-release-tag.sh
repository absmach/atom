#!/usr/bin/env bash
# Checks that a tag can be released: it is vX.Y.Z (Atom) or proton-vX.Y.Z,
# maybe with a pre-release (Proton), and names the version in its own
# Cargo.toml. Atom's are on the main branch.
set -euo pipefail

tag="${1:-}"
fail() {
  echo "cannot release ${tag:-without a tag}: $*" >&2
  exit 1
}

if [[ "${tag}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  manifest=Cargo.toml version="${tag#v}"
elif [[ "${tag}" =~ ^proton-v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]]; then
  manifest=proton/Cargo.toml version="${tag#proton-v}"
else
  fail "a release tag is vX.Y.Z or proton-vX.Y.Z"
fi

git rev-parse --verify --quiet "refs/tags/${tag}" >/dev/null || fail "there is no such tag here"
crate="$(git show "${tag}:${manifest}" | sed -n 's/^version = "\(.*\)"$/\1/p' | sed -n 1p)"
[[ "${crate}" == "${version}" ]] || fail "${manifest} says ${crate}"

if [[ "${tag}" == v* ]]; then
  git rev-parse --verify --quiet refs/remotes/origin/main >/dev/null || fail "fetch origin/main first"
  git merge-base --is-ancestor "${tag}" refs/remotes/origin/main || fail "it is not merged into origin/main"
fi
