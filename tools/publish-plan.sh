#!/usr/bin/env bash
# Lists the crates of this workspace whose version is not on crates.io yet, as "-p name" pairs
# in the output "crates". So a release that stopped halfway can be started again.
# With PUBLISH=true it first refuses anything that is not ready for a release.
set -euo pipefail
cd "$(dirname "$0")/.."

metadata=$(cargo metadata --no-deps --format-version 1 --locked)
version=$(jq -r '[.packages[].version] | unique | if length == 1 then .[0] else error("versions differ") end' <<<"$metadata")

if [ "${PUBLISH:-false}" = true ]; then
  if [ "${GITHUB_REF:-}" != "refs/tags/v$version" ]; then
    echo "Start this workflow on the tag v$version, not on ${GITHUB_REF:-no ref}." >&2
    exit 1
  fi
  if grep -nEi 'not published|no published packages' README.md CHANGELOG.md LLMS.txt; then
    echo "The lines above still say that nothing is published. They would be part of the release." >&2
    exit 1
  fi
fi

missing=()
# "publish" is null for a crate that can be published, and [] for "publish = false".
for name in $(jq -r '.packages[] | select(.publish == null) | .name' <<<"$metadata"); do
  # An address of the index: ap/pd/appdimens-upscaler
  file=$(mktemp)
  status=$(curl -sS --retry 3 -o "$file" -w '%{http_code}' "https://index.crates.io/${name:0:2}/${name:2:2}/$name")
  case $status in
    200) if jq -e --arg v "$version" 'select(.vers == $v)' "$file" >/dev/null; then
           echo "$name $version is already on crates.io"
           continue
         fi ;;
    404) echo "$name is new on crates.io" ;;
    *) echo "crates.io answered $status for $name" >&2; exit 1 ;;
  esac
  missing+=(-p "$name")
done
echo "To publish: ${missing[*]:-nothing}"
echo "crates=${missing[*]:-}" >>"${GITHUB_OUTPUT:-/dev/null}"
