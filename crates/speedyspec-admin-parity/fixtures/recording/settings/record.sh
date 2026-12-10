#!/bin/sh
# Records the Settings scenarios against stock WordPress at a pin, from scratch.
#
# Usage: record.sh <wordpress-develop checkout, built> <pin> <new site dir>
#
# - Exports the pin into the site dir and overlays the checkout's built files (its git-ignored files under src/). The
#   checkout may sit at another commit: the settings controllers read no built file but the script and style lists.
# - Starts compose project `wp-record-settings`: the site on 127.0.0.1:8996, MySQL on 127.0.0.1:8997.
# - Seeds the database (seed.sh) and dumps it to <site dir>/seed.sql.
# - Restores the seed and records scenarios/settings, in file-name order.
# - Takes the project down with its volumes (KEEP=1 leaves it up). The site dir stays.
#
# PARITY names the parity binary, a path that may hold spaces (default: `cargo run --quiet -p
# speedyspec-admin-parity --`).
set -eu

if [ $# -ne 3 ]; then
	echo "usage: $0 <wordpress-develop checkout, built> <pin> <new site dir>" >&2
	exit 2
fi
HERE=$(cd "$(dirname "$0")" && pwd)
CRATE=$(cd "$HERE/../../.." && pwd)
REF=$(cd "$1" && pwd)
PIN=$2
SITE=$3
PARITY=${PARITY:-}

# parity runs the parity binary, quoted so a path with spaces stays one word.
parity() {
	if [ -n "$PARITY" ]; then
		"$PARITY" "$@"
	else
		cargo run --quiet -p speedyspec-admin-parity -- "$@"
	fi
}

if [ -e "$SITE" ]; then
	echo "$SITE exists: record from scratch into a new folder" >&2
	exit 1
fi

mkdir -p "$SITE"
SITE=$(cd "$SITE" && pwd)
git -C "$REF" archive "$PIN" | tar -x -C "$SITE"
# The build output (built scripts and styles, wp-includes/assets), without the checkout's own content and config.
GIT_OPTIONAL_LOCKS=0 git -C "$REF" status --ignored --porcelain=v1 -- src | sed -n 's/^!! //p' |
	grep -vE 'wp-content/(uploads|mu-plugins|plugins|upgrade|cache|languages|fonts|object-cache|debug)|wp-config' \
		>"$SITE/parity-build-files.txt"
rsync -a --ignore-existing --files-from="$SITE/parity-build-files.txt" -r "$REF/" "$SITE/"

cp "$HERE/wp-config.php" "$HERE/docker-compose.override.yml" "$SITE/"
cp "$HERE/local.env" "$SITE/.env"
mkdir -p "$SITE/parity-trace" "$SITE/parity-plugins" "$SITE/src/wp-content/mu-plugins"
chmod 777 "$SITE/parity-trace"
cp "$CRATE/fixtures/mu-plugins/parity-recorder.php" "$SITE/src/wp-content/mu-plugins/"
cp -R "$CRATE/fixtures/plugins/"* "$SITE/parity-plugins/"

compose() {
	(cd "$SITE" && docker compose -p wp-record-settings "$@")
}
reset() {
	compose exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null' <"$SITE/seed.sql"
}

compose up -d wordpress-develop php mysql cli
"$HERE/seed.sh" "$SITE"
compose exec -T mysql sh -c 'mysqldump -uroot -ppassword --skip-dump-date --databases wordpress_develop 2>/dev/null' \
	>"$SITE/seed.sql"

# Every signed-in scenario of a screen sets all of that screen's options to the seed's values first (`setup`), then
# its own, so its answer does not depend on the scenarios before it. Two exceptions, both met by file-name order:
# `all-*` read the whole options table, and record first, from the seed; the privacy page creation adds a page, and
# records last of the privacy scenarios (no screen after it lists draft pages).
reset
(cd "$CRATE" && export PARITY_TRACE_DIR="$SITE/parity-trace" && parity record http://localhost:8996 "$CRATE/scenarios/settings")

if [ "${KEEP:-}" != 1 ]; then
	compose down -v
fi
