#!/bin/sh
# Replays the Content scenarios against an admin API worker over the recording site's database, from its seed.
#
# Usage: replay.sh <site dir, recorded with KEEP=1> [<speedyspec-php-runtime binary>]
#
# - The recording's compose project (`ss-p7-content`) must still be up: its MySQL (127.0.0.1:8976) is the worker's
#   database, so the worker's native areas read and write the rows stock WordPress recorded against.
# - Starts a worker with `SPEEDYSPEC_APP_ROLE=admin-api` serving `fixtures/apps/admin-api-content` (the stand-in app,
#   which loads the recording site's recorder, so the replay writes the same traces: hooks, options and rows; and the
#   site's own `WP_Post` and `WP_Post_Type` classes, which the native posts area builds its objects with). The site's
#   origin is the admin allow list, so a scenario's `X-SS-Admin-Base` on it is accepted (Ruling R5: root-relative URLs).
# - For each of scenarios/content/posts, media, terms, comments, links and dashboard (or the folders `DIRS` names),
#   restores the seed and replays the folder's scenarios; a folder `EACH` names (default
#   `terms comments links dashboard`) has the seed restored before each scenario, as record.sh records it.
# - Stops the worker. Exits non-zero when a scenario fails.
#
# The binary defaults to the workspace's target/debug/speedyspec-php-runtime. A new binary can take minutes to start
# from a slow disk the first time; the script waits for its socket. PARITY names the parity binary (default:
# `cargo run -p speedyspec-admin-parity`).
set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
	echo "usage: $0 <site dir> [<speedyspec-php-runtime binary>]" >&2
	exit 2
fi
HERE=$(cd "$(dirname "$0")" && pwd)
CRATE=$(cd "$HERE/../../.." && pwd)
SITE=$(cd "$1" && pwd)
WORKER=${2:-$CRATE/../../target/debug/speedyspec-php-runtime}
# The parity binary: $PARITY (a path, which may hold spaces), else cargo's build of it.
parity() {
	if [ -n "${PARITY:-}" ]; then
		"$PARITY" "$@"
	else
		cargo run --quiet -p speedyspec-admin-parity -- "$@"
	fi
}
APP=$CRATE/fixtures/apps/admin-api-content

RUN=$(mktemp -d)
TRACE=$RUN/trace
mkdir -p "$TRACE"
SOCKET=$RUN/worker.sock
SPEC=$(printf '{"contract":1,"app":"parity-content","socket":"%s","release_dir":"%s","site_dir":null,"ini":{},"bindings":[],"env":[["SPEEDYSPEC_APP_ROLE","admin-api"],["SPEEDYSPEC_ADMIN_ORIGINS","http://localhost:8975"],["PARITY_TRACE_DIR","%s"],["PARITY_WORDPRESS","%s"]]}' \
	"$SOCKET" "$APP" "$TRACE" "$SITE/src")

reset() {
	(cd "$SITE" && docker compose -p ss-p7-content exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null') <"$SITE/seed.sql"
}

PARITY_TRACE_DIR=$TRACE PARITY_WORDPRESS=$SITE/src DB_HOST=127.0.0.1:8976 DB_NAME=wordpress_develop DB_USER=root DB_PASSWORD=password \
	DB_CHARSET=utf8mb4 "$WORKER" worker --spec "$SPEC" 2>"$RUN/worker.log" &
PID=$!
stop() {
	kill $PID 2>/dev/null || true
	wait $PID 2>/dev/null || true
	rm -rf "$RUN"
}
trap stop EXIT
until [ -S "$SOCKET" ]; do
	if ! kill -0 $PID 2>/dev/null; then
		cat "$RUN/worker.log" >&2
		exit 1
	fi
	sleep 1
done

status=0
for dir in ${DIRS:-posts media terms comments links dashboard}; do
	case " ${EACH:-terms comments links dashboard} " in
	*" $dir "*)
		# Each scenario from the seed, as record.sh records them; the counts summed at the end.
		: >"$RUN/each.log"
		# A folder of one: the scenario, linked, so the recording is written back to its file.
		one=$(mktemp -d)
		for file in "$CRATE/scenarios/content/$dir"/*.json; do
			reset
			ln -sf "$file" "$one/scenario.json"
			(cd "$CRATE" && export PARITY_TRACE_DIR="$TRACE" && parity replay "fastcgi:$SOCKET?script=$APP/index.php" \
				"$one") >"$RUN/one.log" 2>&1 || status=1
			grep -v ' passed, .* failed, .* skipped$' "$RUN/one.log" || true
			cat "$RUN/one.log" >>"$RUN/each.log"
		done
		rm -f "$one/scenario.json"
		rmdir "$one"
		awk '/ passed, .* failed, .* skipped$/ { p += $1; f += $3; s += $5 }
			END { printf "%d passed, %d failed, %d skipped\n", p, f, s }' "$RUN/each.log"
		;;
	*)
		reset
		(cd "$CRATE" && export PARITY_TRACE_DIR="$TRACE" && parity replay "fastcgi:$SOCKET?script=$APP/index.php" \
			"$CRATE/scenarios/content/$dir") || status=1
		;;
	esac
done
stop
trap - EXIT
exit $status
