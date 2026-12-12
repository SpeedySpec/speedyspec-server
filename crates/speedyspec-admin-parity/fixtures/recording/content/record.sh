#!/bin/sh
# Records the Content scenarios (posts, media, terms, comments, links and the Dashboard) against stock WordPress at a
# pin, from scratch.
#
# Usage: record.sh <wordpress-develop checkout, built> <pin> <new site dir>
#
# - Exports the pin into the site dir and overlays the checkout's built files (its git-ignored files under src/). The
#   checkout may sit at another commit: the content controllers read no built file.
# - Starts compose project `ss-p7-content`: the site on 127.0.0.1:8975, MySQL on 127.0.0.1:8976.
# - Seeds the database (seed.sh) and dumps it to <site dir>/seed.sql.
# - For each of scenarios/content/posts, media, terms, comments, links and dashboard (or the folders `DIRS` names,
#   e.g. `DIRS=terms`), restores the seed and records the folder's scenarios, in file-name order; a folder `EACH` names
#   (default `terms comments links dashboard`) has the seed restored before each scenario.
# - Takes the project down with its volumes (KEEP=1 leaves it up). The site dir stays.
#
# PARITY names the parity binary (default: `cargo run -p speedyspec-admin-parity`).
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
# The parity binary: $PARITY (a path, which may hold spaces), else cargo's build of it.
parity() {
	if [ -n "${PARITY:-}" ]; then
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
	(cd "$SITE" && docker compose -p ss-p7-content "$@")
}
reset() {
	compose exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null' <"$SITE/seed.sql"
}

compose up -d wordpress-develop php mysql cli
"$HERE/seed.sh" "$SITE"
compose exec -T mysql sh -c 'mysqldump -uroot -ppassword --skip-dump-date --databases wordpress_develop 2>/dev/null' \
	>"$SITE/seed.sql"

# The posts and media scenarios each have posts of their own in the seed (see seed.sh) and mask the auto-increment
# ids of the rows they write, so they start from the seed once per folder, in file-name order. The terms scenarios'
# answers carry what the scenarios before them wrote (the created terms' ids, and the list answers' rows, parent
# options and counts), and the comments and links scenarios share the seed's comments and links, so each of theirs
# starts from the seed (`EACH`, default `terms comments links dashboard`): its auto-increment ids and rows are then the
# same whichever scenarios run. The Dashboard's scenarios start from the seed too: the Quick Draft auto-drafts, the
# saved Events locations and the Dashboard's caches (feeds, events, Browse Happy) are then the seed's.
for dir in ${DIRS:-posts media terms comments links dashboard}; do
	case " ${EACH:-terms comments links dashboard} " in
	*" $dir "*)
		# A folder of one: the scenario, linked, so the recording is written back to its file.
		one=$(mktemp -d)
		for file in "$CRATE/scenarios/content/$dir"/*.json; do
			reset
			ln -sf "$file" "$one/scenario.json"
			(cd "$CRATE" && export PARITY_TRACE_DIR="$SITE/parity-trace" && parity record http://localhost:8975 "$one")
		done
		rm -f "$one/scenario.json"
		rmdir "$one"
		;;
	*)
		reset
		(cd "$CRATE" && export PARITY_TRACE_DIR="$SITE/parity-trace" && parity record http://localhost:8975 "$CRATE/scenarios/content/$dir")
		;;
	esac
done

if [ "${KEEP:-}" != 1 ]; then
	compose down -v
fi
