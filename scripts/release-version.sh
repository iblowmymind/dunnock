#!/usr/bin/env bash
# Name a release, for the Release workflow.  Prints sha=, tag= and
# label= lines for $GITHUB_OUTPUT.
#
# Usage: scripts/release-version.sh EVENT REF_NAME SHA
#   EVENT     push (a tag push) or workflow_run (a passing CI run on main)
#   REF_NAME  the tag, for a tag push
#   SHA       the commit to build
#
# A tag must be vX.Y.Z and match Dunnock's version in Cargo.toml.
set -euo pipefail
cd "$(dirname "$0")/.."

event=$1
ref=$2
sha=$3

version=$(cargo metadata --no-deps --format-version 1 |
  python3 -c 'import json, sys; print(json.load(sys.stdin)["packages"][0]["version"])')
if [ -z "$version" ]; then
  echo "::error file=Cargo.toml::no version in Cargo.toml"
  exit 1
fi

case "$event" in
  push)
    if ! [[ "$ref" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
      echo "::error::Tag '$ref' must be a version in vX.Y.Z form."
      exit 1
    fi
    if [ "${ref#v}" != "$version" ]; then
      echo "::error file=Cargo.toml::Cargo.toml version is $version but the tag is $ref"
      exit 1
    fi
    echo "Tag $ref matches Cargo.toml version $version." >&2
    echo "sha=$sha"
    echo "tag=$ref"
    echo "label=$version"
    ;;
  workflow_run)
    short=$(git rev-parse --short=7 "$sha")
    echo "Nightly of $short (Cargo.toml version $version)." >&2
    echo "sha=$sha"
    echo "tag=nightly"
    echo "label=nightly-$short"
    ;;
  *)
    echo "::error::No release for a $event event."
    exit 1
    ;;
esac
