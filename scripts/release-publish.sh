#!/usr/bin/env bash
# Publish a GitHub release of the packages in DIST, for the Release
# workflow.  Needs gh with GH_TOKEN and GH_REPO, and the history with tags
# (actions/checkout with fetch-depth: 0).
#
# Usage: scripts/release-publish.sh TAG SHA DIST
#   TAG = nightly  replaces the nightly pre-release (and its tag) with one
#                  of SHA, never marked Latest;
#   TAG = vX.Y.Z   publishes that tag as a regular release marked Latest,
#                  with the commits since the previous vX.Y.Z tag.
set -euo pipefail

tag=$1
sha=$2
dist=$3

server=${GITHUB_SERVER_URL:-https://github.com}
repo=${GH_REPO:?GH_REPO is not set}
commit_url="$server/$repo/commit/$sha"
short=$(git rev-parse --short=7 "$sha")

shopt -s nullglob
files=("$dist"/*.AppImage "$dist"/*.tar.gz "$dist"/*.zip)
if [ ${#files[@]} -ne 4 ]; then
  echo "::error::Expected 4 packages (Linux, macOS, Windows and web), found ${#files[@]}"
  ls -l "$dist" || true
  exit 1
fi
ls -l "${files[@]}"

# The commits since FROM (none: the whole history), newest first.
changelog() {
  local range=$sha limit=100 lines count
  if [ -n "$1" ]; then range="$1..$sha"; fi
  count=$(git rev-list --no-merges --count "$range")
  lines=$(git log --no-merges --format='- %s (%h)' -n "$limit" "$range")
  if [ -z "$lines" ]; then
    lines='- No commits since the previous release.'
  elif [ "$count" -gt "$limit" ]; then
    lines=$(printf '%s\n- and %d earlier commits' "$lines" "$((count - limit))")
  fi
  printf '%s\n' "$lines"
}

if [ "$tag" = nightly ]; then
  previous=$(git rev-parse --verify --quiet 'refs/tags/nightly^{commit}' || true)
  notes=$(printf 'Built from commit [%s](%s) on main.\n\n## Changes since the previous nightly\n\n%s\n' \
    "$short" "$commit_url" "$(changelog "$previous")")
  if gh release view nightly >/dev/null 2>&1; then
    gh release delete nightly --yes --cleanup-tag
  elif gh api "repos/$repo/git/ref/tags/nightly" >/dev/null 2>&1; then
    gh api -X DELETE "repos/$repo/git/refs/tags/nightly"
  fi
  gh release create nightly "${files[@]}" \
    --target "$sha" \
    --prerelease --latest=false \
    --title "nightly ($short)" \
    --notes "$notes"
else
  parent=$(git rev-parse --verify --quiet "$sha^" || true)
  previous=""
  if [ -n "$parent" ]; then
    previous=$(git describe --tags --match 'v[0-9]*' --abbrev=0 "$parent" 2>/dev/null || true)
  fi
  if [ -n "$previous" ]; then heading="Changelog since $previous"; else heading="Changelog"; fi
  notes=$(printf 'Dunnock %s, built from commit [%s](%s).\n\n## %s\n\n%s\n' \
    "${tag#v}" "$short" "$commit_url" "$heading" "$(changelog "$previous")")
  gh release create "$tag" "${files[@]}" \
    --verify-tag \
    --latest \
    --title "$tag" \
    --notes "$notes"
fi
