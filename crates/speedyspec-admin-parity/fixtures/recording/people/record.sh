#!/bin/sh
# Records the People scenarios against stock WordPress at the inventory's pin, from scratch.
#
# Usage: record.sh <wordpress-develop checkout at the pin, built> <new site dir>
#
# - Exports the pin into the site dir and overlays the checkout's built files (its git-ignored files under src/).
# - Starts compose project `wp-record-people`: the single site on 127.0.0.1:8990, the network on 127.0.0.1:8992,
#   MySQL on 127.0.0.1:8991 (the loopback only).
# - Seeds both databases (seed.sh) and dumps them to <site dir>/seed.sql.
# - Restores the seed, records scenarios/people; restores it again, records scenarios/people/network.
# - Takes the project down with its volumes (KEEP=1 leaves it up). The site dir stays.
#
# PARITY names the parity binary, a path that may hold spaces (default: `cargo run --quiet -p
# speedyspec-admin-parity --`).
set -eu

if [ $# -ne 2 ]; then
	echo "usage: $0 <wordpress-develop checkout at the pin, built> <new site dir>" >&2
	exit 2
fi
HERE=$(cd "$(dirname "$0")" && pwd)
CRATE=$(cd "$HERE/../../.." && pwd)
REF=$(cd "$1" && pwd)
SITE=$2
PARITY=${PARITY:-}

# parity runs the parity binary, quoted so a path with spaces stays one word.
parity() {
	if [ -n "$PARITY" ]; then
		"$PARITY" "$@"
	else
		cargo run --quiet -p speedyspec-admin-parity -- "$@"
	fi
}

PIN=$(sed -n 's/^ *"reference_commit": "\([0-9a-f]*\)".*/\1/p' "$CRATE/inventory.json")
if [ "$(git -C "$REF" rev-parse HEAD)" != "$PIN" ]; then
	echo "$REF is not at the pin $PIN: its built files would not match" >&2
	exit 1
fi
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

cp "$HERE/wp-config.php" "$HERE/docker-compose.override.yml" "$HERE/parity-mysql-init.sql" "$SITE/"
cp "$HERE/local.env" "$SITE/.env"
mkdir -p "$SITE/parity-trace" "$SITE/parity-plugins" "$SITE/src/wp-content/mu-plugins"
chmod 777 "$SITE/parity-trace"
cp "$CRATE/fixtures/mu-plugins/parity-recorder.php" "$SITE/src/wp-content/mu-plugins/"
cp -R "$CRATE/fixtures/plugins/"* "$SITE/parity-plugins/"

compose() {
	(cd "$SITE" && docker compose -p wp-record-people "$@")
}
reset() {
	compose exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null' <"$SITE/seed.sql"
}
record() {
	(cd "$CRATE" && export PARITY_TRACE_DIR="$SITE/parity-trace" && parity record "$1" "$CRATE/$2")
}

compose up -d wordpress-develop php mysql cli
"$HERE/seed.sh" "$SITE"
compose exec -T mysql sh -c \
	'mysqldump -uroot -ppassword --skip-dump-date --databases wordpress_develop wordpress_multisite 2>/dev/null' \
	>"$SITE/seed.sql"

# Each run starts from the seed and records its scenarios in file-name order; later scenarios see earlier ones'
# writes (the crate README lists which depend on that).
reset
record http://localhost:8990 scenarios/people
reset
record http://localhost:8992 scenarios/people/network

if [ "${KEEP:-}" != 1 ]; then
	compose down -v
fi
