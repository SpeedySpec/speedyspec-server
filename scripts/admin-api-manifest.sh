#!/usr/bin/env bash
# Renders the admin API app's release manifest (release/admin-api/speedyspec-release.json) for a runtime version.
#
#   scripts/admin-api-manifest.sh <version> <out>
#
# Replaces @VERSION@, the template's only placeholder (the release's version, and the runtime it pins), and writes
# <out>. <version> must be semver (MAJOR.MINOR.PATCH, with an optional pre-release; no build metadata, which a
# runtime pin cannot name); anything else is refused and nothing is written. The release workflow attaches the result
# to every runtime release as admin-api-speedyspec-release.json.
set -euo pipefail

if [ "$#" -ne 2 ]; then
    echo "usage: scripts/admin-api-manifest.sh <version> <out>" >&2
    exit 2
fi
version="$1"
out="$2"
number='(0|[1-9][0-9]*)'
identifier='(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)'
if ! [[ "$version" =~ ^$number\.$number\.$number(-$identifier(\.$identifier)*)?$ ]]; then
    echo "admin-api-manifest.sh: $version is not a semver version" >&2
    exit 1
fi
template="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/release/admin-api/speedyspec-release.json"
if [ ! -f "$template" ]; then
    echo "admin-api-manifest.sh: $template is missing" >&2
    exit 1
fi
trap 'rm -f "$out.tmp"' EXIT
# The version holds only digits, letters, '.' and '-': nothing sed reads specially.
sed "s/@VERSION@/$version/g" "$template" >"$out.tmp"
mv "$out.tmp" "$out"
