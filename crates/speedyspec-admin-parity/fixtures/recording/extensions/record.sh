#!/bin/sh
# Records the Extensions scenarios against stock WordPress at the inventory's pin.
#
# Usage: record.sh <wordpress-develop checkout at the pin, built> <site dir>
#
# - A new site dir: exports the pin into it, overlays the checkout's built files (its git-ignored files under src/),
#   starts compose project `wp-record-extensions` (the site on 127.0.0.1:8975, MySQL on 127.0.0.1:8976), seeds it
#   (seed.sh) and dumps the database to <site dir>/seed.sql.
# - An existing site dir (made by this script): restores seed.sql and the fixture files (seed.sh <dir> files).
# - Then records scenarios/extensions in file-name order. Later scenarios see earlier ones' writes: the plugin and
#   theme scenarios put the options they depend on back first (`setup`, the active theme included, since
#   themes-activate-broken leaves parity-broken active), and the file writes depend on that order:
#   - file-editor-save-plugin edits parity-doomed before plugins-delete-administrator deletes it, and
#     file-editor-save-theme edits parity-broken before themes-delete-administrator deletes it;
#   - plugins-upload-package-1-compare reads package 5 before -2-update installs it (themes: package 6);
#   - the cancel scenarios delete packages 7 and 8, which nothing else uses.
# - Takes the project down with its volumes when it ends, failed or not (KEEP=1 leaves it up). The site dir stays.
#
# PARITY names the parity binary, a path that may hold spaces (default: `cargo run --quiet -p
# speedyspec-admin-parity --`).
set -eu

if [ $# -ne 2 ]; then
	echo "usage: $0 <wordpress-develop checkout at the pin, built> <site dir>" >&2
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

compose() {
	(cd "$SITE" && docker compose -p wp-record-extensions "$@")
}
# Starts the project and waits until MySQL answers.
up() {
	compose up -d wordpress-develop php mysql cli
	tries=0
	until compose exec -T mysql mysqladmin ping -uroot -ppassword --silent >/dev/null 2>&1; do
		tries=$((tries + 1))
		if [ "$tries" -ge 60 ]; then
			echo "MySQL did not start" >&2
			exit 1
		fi
		sleep 1
	done
}
# Takes the project down on any exit, a failure included, unless KEEP=1.
down() {
	if [ "${KEEP:-}" != 1 ] && [ -d "$SITE" ]; then
		compose down -v
	fi
}

if [ ! -e "$SITE" ]; then
	if [ "$(git -C "$REF" rev-parse HEAD)" != "$PIN" ]; then
		echo "$REF is not at the pin $PIN: its built files would not match" >&2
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
	trap down EXIT
	up
	"$HERE/seed.sh" "$SITE"
	compose exec -T mysql sh -c 'mysqldump -uroot -ppassword --skip-dump-date --databases wordpress_develop 2>/dev/null' \
		>"$SITE/seed.sql"
else
	SITE=$(cd "$SITE" && pwd)
	if [ ! -f "$SITE/seed.sql" ]; then
		echo "$SITE has no seed.sql: record into a new folder" >&2
		exit 1
	fi
	trap down EXIT
	up
	compose exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null' <"$SITE/seed.sql"
	"$HERE/seed.sh" "$SITE" files
fi
cp "$CRATE/fixtures/mu-plugins/parity-recorder.php" "$SITE/src/wp-content/mu-plugins/"
rm -rf "$SITE/parity-plugins/"*
cp -R "$CRATE/fixtures/plugins/"* "$SITE/parity-plugins/"

(cd "$CRATE" && export PARITY_TRACE_DIR="$SITE/parity-trace" && parity record http://localhost:8975 "$CRATE/scenarios/extensions")

