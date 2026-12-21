#!/usr/bin/env bash
set -euo pipefail

tag=edge
asset=ra2-rs-linux-x86_64.gz
commit=${GITHUB_SHA:?}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

gzip -9 --no-name --stdout dist/ra2-rs-linux-x86_64 > "$stage/$asset"
(cd "$stage" && sha256sum "$asset" > "$asset.sha256")
notes="Linux x86-64 build of main at $commit. docs/LEGION_GO.md explains how a handheld installs it."

if gh release view "$tag" > /dev/null 2>&1; then
  gh api --method PATCH "repos/$GH_REPO/git/refs/tags/$tag" -f sha="$commit" -F force=true > /dev/null
  gh release edit "$tag" --notes "$notes"
else
  gh release create "$tag" --prerelease --target "$commit" --title "Edge (main)" --notes "$notes"
fi
gh release upload "$tag" "$stage/$asset" --clobber
gh release upload "$tag" "$stage/$asset.sha256" --clobber
