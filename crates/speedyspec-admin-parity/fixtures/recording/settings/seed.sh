#!/bin/sh
# Seeds the Settings recording site with WP-CLI. Usage: seed.sh <site dir>
#
# The scenarios name pages by id. The checks below stop the seed if an id comes out other than the scenarios expect.
set -eu

SITE=$1

wp() {
	(cd "$SITE" && docker compose -p wp-record-settings exec -T cli wp --allow-root --path=/var/www/src --url=localhost:8996 "$@")
}

expect() {
	if [ "$2" != "$3" ]; then
		echo "seed: $1 came out as '$2', not '$3'" >&2
		exit 1
	fi
}

# Every password is `password`, a local test value.
wp core install --title="Settings Parity" --admin_user=admin --admin_password=password \
	--admin_email=admin@example.com --skip-email
# Path-info permalinks, which serve /wp-json/ through nginx with no rewrite test.
wp rewrite structure '/index.php/%year%/%monthnum%/%day%/%postname%/'
# The theme's fallback navigation (post 4), made here so the ids after it do not depend on the first visit.
expect "the fallback navigation" "$(wp eval 'echo WP_Navigation_Fallback::get_fallback()->ID;')" "4"
expect "the editor" "$(wp user create editor editor@example.com --role=editor --user_pass=password --porcelain)" "2"
# The pages Reading and Privacy choose: 5 Home and 6 News (published), 7 Policy Draft (a draft). Page 2 is the
# install's Sample Page, 3 its Privacy Policy draft.
expect "the pages" "$(
	wp post create --post_type=page --post_status=publish --post_title=Home --porcelain
	wp post create --post_type=page --post_status=publish --post_title=News --porcelain
	wp post create --post_type=page --post_status=draft --post_title='Policy Draft' --porcelain
)" "5
6
7"
