#!/bin/sh
# Replays the Extensions scenarios against an admin API worker over the recording site's database, from its seed.
#
# Usage: replay.sh <site dir, recorded with KEEP=1> [<speedyspec-php-runtime binary>]
#
# - The recording's compose project (`wp-record-extensions`) must still be up: its MySQL is the worker's database, so
#   the worker's native areas read and write the rows stock WordPress recorded against. The worker's address is the one
#   the project publishes (`docker compose port mysql 3306`, 127.0.0.1:8976 unless an override moved it), so the seed
#   restore and the worker always use the same database. `DB_ADDR` may name it, and must then match.
# - The site dir must be an extensions recording site (its wp-config.php has the extensions salts, and seed.sql):
#   `seed.sh files` rewrites its plugins and themes.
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

# An extensions recording site only: seed.sh rewrites the site's parity- plugins and themes.
if [ ! -f "$SITE/seed.sql" ] || ! grep -q "parity-extensions-auth" "$SITE/wp-config.php" 2>/dev/null; then
	echo "$SITE is not an extensions recording site (record.sh makes one)" >&2
	exit 1
fi

compose() {
	(cd "$SITE" && docker compose -p wp-record-extensions "$@")
}
# The worker's database: the address the project publishes for its MySQL, the one the seed restore writes to.
PUBLISHED=$(compose port mysql 3306 | head -n 1 | sed 's/^0\.0\.0\.0:/127.0.0.1:/')
if [ -z "$PUBLISHED" ]; then
	echo "wp-record-extensions publishes no MySQL port: is the project up?" >&2
	exit 1
fi
if [ -n "${DB_ADDR:-}" ] && [ "$DB_ADDR" != "$PUBLISHED" ]; then
	echo "DB_ADDR $DB_ADDR is not the project's MySQL ($PUBLISHED)" >&2
	exit 1
fi
DB_ADDR=$PUBLISHED

RUN=$(mktemp -d)
PID=
stop() {
	if [ -n "$PID" ]; then
		kill "$PID" 2>/dev/null || true
		wait "$PID" 2>/dev/null || true
	fi
	if [ -n "${WORKER_LOG:-}" ] && [ -f "$RUN/worker.log" ]; then
		cp "$RUN/worker.log" "$WORKER_LOG"
	fi
	rm -rf "$RUN"
}
trap stop EXIT
trap 'exit 130' INT TERM
TRACE=$RUN/trace
mkdir -p "$TRACE"
SOCKET=$RUN/worker.sock
# Built with printf, not a JSON encoder: the paths may hold spaces, but not a quote, a backslash or a percent sign.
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

# The recording seed's local test credentials. mysql's own stderr goes to the worker's log (WORKER_LOG keeps it): its
# warnings and errors, never the password.
if ! compose exec -T mysql sh -c 'mysql -uroot -ppassword' <"$SITE/seed.sql" 2>"$RUN/worker.log"; then
	echo "the seed restore failed; the end of its log:" >&2
	tail -n 20 "$RUN/worker.log" >&2
	exit 1
fi
"$HERE/seed.sh" "$SITE" files

PARITY_TRACE_DIR=$TRACE PARITY_WORDPRESS=$SITE/src PARITY_WP_CONTENT_DIR=$SITE/src/wp-content DB_HOST=$DB_ADDR DB_NAME=wordpress_develop DB_USER=root DB_PASSWORD=password \
	DB_CHARSET=utf8mb4 "$WORKER" worker --spec "$SPEC" 2>>"$RUN/worker.log" &
PID=$!
until [ -S "$SOCKET" ]; do
	if ! kill -0 "$PID" 2>/dev/null; then
		echo "the worker stopped; the end of its log:" >&2
		tail -n 40 "$RUN/worker.log" >&2
		exit 1
	fi
	sleep 1
done

status=0
(cd "$CRATE" && export PARITY_TRACE_DIR="$TRACE" && parity replay "fastcgi:$SOCKET?script=$APP/index.php" "$SCENARIOS") ||
	status=1
exit $status
