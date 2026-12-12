#!/usr/bin/env bash
# Checks the sample fronts (nginx.conf, apache-httpd.conf) in Docker, each in front of a stub FastCGI upstream
# (php-fpm with a one-line index.php that says it was reached, and what X-SS-Admin-Base it got).
#
#   examples/admin-api/check-fronts.sh [nginx] [httpd]      # both when none is named
#
# Expected: /ss-admin-api/v1/gate/changes and /ss-admin-api/v1/migrate, each also with a trailing slash, a query or an
# encoded letter, answer 404 without reaching the stub (for GET and POST); the
# gate's site and session, /wp-json/ss-admin-api/v1/router, /healthz, /readyz and /versionz reach it, with their raw
# REQUEST_URI and X-SS-Admin-Base passed through.
#
# Images (override to use local ones): NGINX_IMAGE (nginx:1.27), HTTPD_IMAGE (httpd:2.4), STUB_IMAGE
# (php:8.3-fpm-alpine, any php-fpm image listening on 9000). Every container and the network are removed on exit.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
nginx_image="${NGINX_IMAGE:-nginx:1.27}"
httpd_image="${HTTPD_IMAGE:-httpd:2.4}"
stub_image="${STUB_IMAGE:-php:8.3-fpm-alpine}"
fronts=("$@")
[ "${#fronts[@]}" -gt 0 ] || fronts=(nginx httpd)

run="ss-fronts-$$"
work="$(mktemp -d "${TMPDIR:-/tmp}/ss-fronts.XXXXXX")"
cleanup() {
    docker rm -f "$run-stub" "$run-nginx" "$run-httpd" >/dev/null 2>&1 || true
    docker network rm "$run" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

# The release directory both the front and the stub see at /srv/admin-api.
mkdir -p "$work/app"
cat >"$work/app/index.php" <<'PHP'
<?php
header( 'X-Reached: stub' );
// "-" when the front sent no X-SS-Admin-Base (an empty one would be a front inventing it).
echo 'reached ' . $_SERVER['REQUEST_URI'] . ' base=' . ( array_key_exists( 'HTTP_X_SS_ADMIN_BASE', $_SERVER ) ? $_SERVER['HTTP_X_SS_ADMIN_BASE'] : '-' );
PHP
chmod -R a+rX "$work"

docker network create "$run" >/dev/null
docker run -d --name "$run-stub" --network "$run" --network-alias stub \
    -v "$work/app:/srv/admin-api:ro" "$stub_image" php-fpm >/dev/null
# Bounded wait for php-fpm to accept connections.
for _ in $(seq 1 120); do
    docker logs "$run-stub" 2>&1 | grep -q 'ready to handle connections' && break
    sleep 0.5
done
docker logs "$run-stub" 2>&1 | grep -q 'ready to handle connections' || {
    echo "check-fronts.sh: the stub upstream did not start" >&2
    docker logs "$run-stub" >&2
    exit 1
}

# Each front's config with the worker's socket pointed at the stub.
sed 's#unix:/run/speedyspec/admin-api.sock#stub:9000#' "$here/nginx.conf" >"$work/nginx.conf"
sed 's#unix:/run/speedyspec/admin-api.sock|fcgi://localhost#fcgi://stub:9000#' "$here/apache-httpd.conf" >"$work/admin-api.conf"

start() { # front
    case "$1" in
        nginx)
            docker run -d --name "$run-nginx" --network "$run" -p 127.0.0.1::80 \
                -v "$work/app:/srv/admin-api:ro" -v "$work/nginx.conf:/etc/nginx/conf.d/default.conf:ro" \
                "$nginx_image" >/dev/null
            ;;
        httpd)
            # The image's own httpd.conf, with the three modules loaded and the sample included.
            docker run --rm "$httpd_image" cat /usr/local/apache2/conf/httpd.conf >"$work/httpd.conf"
            sed -i.orig -E 's@^#(LoadModule (rewrite|proxy|proxy_fcgi)_module )@\1@' "$work/httpd.conf"
            echo 'Include conf/extra/admin-api.conf' >>"$work/httpd.conf"
            docker run -d --name "$run-httpd" --network "$run" -p 127.0.0.1::80 \
                -v "$work/app:/srv/admin-api:ro" -v "$work/httpd.conf:/usr/local/apache2/conf/httpd.conf:ro" \
                -v "$work/admin-api.conf:/usr/local/apache2/conf/extra/admin-api.conf:ro" \
                "$httpd_image" >/dev/null
            ;;
        *)
            echo "check-fronts.sh: no front named $1 (nginx, httpd)" >&2
            exit 2
            ;;
    esac
}

failures=0
check() { # front port path expect(blocked|reached|bare) [method]
    local front="$1" port="$2" path="$3" expect="$4" method="${5:-GET}" status body base=(-H 'X-SS-Admin-Base: https://admin.example.com/app/')
    [ "$expect" = bare ] && base=()
    body="$(curl -sS --max-time 10 -X "$method" ${base[@]+"${base[@]}"} -o - -w '\n%{http_code}' "http://127.0.0.1:$port$path")"
    status="${body##*$'\n'}"
    body="${body%$'\n'*}"
    case "$expect" in
        blocked)
            if [ "$status" = 404 ] && [[ "$body" != *reached* ]]; then
                echo "ok   $front $method $path: 404 before FastCGI"
            else
                echo "FAIL $front $method $path: $status $body (expected 404 without reaching the stub)"
                failures=$((failures + 1))
            fi
            ;;
        reached)
            if [ "$status" = 200 ] && [ "$body" = "reached $path base=https://admin.example.com/app/" ]; then
                echo "ok   $front $path: reached the stub"
            else
                echo "FAIL $front $path: $status $body (expected the stub, REQUEST_URI and X-SS-Admin-Base as sent)"
                failures=$((failures + 1))
            fi
            ;;
        bare)
            if [ "$status" = 200 ] && [ "$body" = "reached $path base=-" ]; then
                echo "ok   $front $path: no X-SS-Admin-Base sent, none passed on"
            else
                echo "FAIL $front $path: $status $body (expected no HTTP_X_SS_ADMIN_BASE at all)"
                failures=$((failures + 1))
            fi
            ;;
    esac
}

for front in "${fronts[@]}"; do
    start "$front"
    port="$(docker port "$run-$front" 80/tcp | head -n 1 | sed 's/.*://')"
    # Bounded wait for the front to listen.
    for _ in $(seq 1 50); do
        curl -s -o /dev/null --max-time 2 "http://127.0.0.1:$port/" && break
        sleep 0.2
    done
    for path in /ss-admin-api/v1/gate/changes /ss-admin-api/v1/gate/changes/ '/ss-admin-api/v1/gate/changes?since=3' \
        /ss-admin-api/v1/gate/%63hanges /ss-admin-api/v1/migrate /ss-admin-api/v1/migrate/ \
        '/ss-admin-api/v1/migrate?x=1' /ss-admin-api/v1/%6Digrate; do
        check "$front" "$port" "$path" blocked
        check "$front" "$port" "$path" blocked POST
    done
    for path in /ss-admin-api/v1/gate/site /ss-admin-api/v1/gate/session '/ss-admin-api/v1/gate/site?x=1' \
        /wp-json/ss-admin-api/v1/router /healthz /readyz /versionz; do
        check "$front" "$port" "$path" reached
    done
    check "$front" "$port" /ss-admin-api/v1/gate/site bare
done

if [ "$failures" -gt 0 ]; then
    echo "$failures check(s) failed" >&2
    exit 1
fi
echo "all fronts block gate/changes and migrate and pass the rest"
