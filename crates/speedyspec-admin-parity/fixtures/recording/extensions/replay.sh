#!/bin/sh
# Replays the Extensions scenarios against an admin API worker over the recording site's database, from its seed.
#
# Usage: replay.sh <site dir, recorded with KEEP=1> [<speedyspec-php-runtime binary>]
#
# - The recording's compose project (`wp-record-extensions`) must still be up: its MySQL (127.0.0.1:8976) is the
#   worker's database, so the worker's native areas read and write the rows stock WordPress recorded against.
# - Starts a worker with `SPEEDYSPEC_APP_ROLE=admin-api` serving `fixtures/apps/admin-api-content` (the content
#   replay's stand-in app, which loads the recording site's recorder, so the replay writes the same traces). Its
#   `wp-content` is the recording site's (`PARITY_WP_CONTENT_DIR`), so the plugin routes read, activate and deactivate
#   the site's own plugins.
#   The site's origin is the admin allow list, so a scenario's `X-SS-Admin-Base` on it is accepted (Ruling R5).
# - Restores the seed (seed.sql, and the fixture files with `seed.sh <dir> files`: a recording deletes parity-doomed),
#   then replays the scenarios of scenarios/extensions that `ONLY` matches (a shell pattern, default `*`) in
#   file-name order with no reset between them, as record.sh records them: the plugin scenarios put the options they
#   depend on back first (`setup`).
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
SPEC=$(printf '{"contract":1,"app":"parity-extensions","socket":"%s","release_dir":"%s","site_dir":null,"ini":{},"bindings":[],"env":[["SPEEDYSPEC_APP_ROLE","admin-api"],["SPEEDYSPEC_ADMIN_ORIGINS","http://localhost:8975"],["PARITY_TRACE_DIR","%s"],["PARITY_WORDPRESS","%s"],["PARITY_WP_CONTENT_DIR","%s"]]}' \
	"$SOCKET" "$APP" "$TRACE" "$SITE/src" "$SITE/src/wp-content")

# The scenarios to replay, linked into a folder of their own in file-name order.
SCENARIOS=$RUN/scenarios
mkdir -p "$SCENARIOS"
for file in "$CRATE/scenarios/extensions"/*.json; do
	# shellcheck disable=SC2254 # ONLY is a pattern.
	case $(basename "$file" .json) in
	${ONLY:-*}) ln -s "$file" "$SCENARIOS/" ;;
	esac
done

(cd "$SITE" && docker compose -p wp-record-extensions exec -T mysql sh -c 'mysql -uroot -ppassword 2>/dev/null') <"$SITE/seed.sql"
"$HERE/seed.sh" "$SITE" files

PARITY_TRACE_DIR=$TRACE PARITY_WORDPRESS=$SITE/src PARITY_WP_CONTENT_DIR=$SITE/src/wp-content DB_HOST=127.0.0.1:8976 DB_NAME=wordpress_develop DB_USER=root DB_PASSWORD=password \
	DB_CHARSET=utf8mb4 "$WORKER" worker --spec "$SPEC" 2>"$RUN/worker.log" &
PID=$!
stop() {
	kill $PID 2>/dev/null || true
	wait $PID 2>/dev/null || true
	if [ -n "${WORKER_LOG:-}" ]; then
		cp "$RUN/worker.log" "$WORKER_LOG"
	fi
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
(cd "$CRATE" && export PARITY_TRACE_DIR="$TRACE" && parity replay "fastcgi:$SOCKET?script=$APP/index.php" "$SCENARIOS") ||
	status=1
stop
trap - EXIT
exit $status
