#!/bin/sh
# Seeds the People recording site's two databases with WP-CLI. Usage: seed.sh <site dir>
#
# The scenarios name users and requests by id, and their recorded rows carry the ids the seed's order gives (user
# ids, usermeta ids, request post ids). Change the order or add a step and every write scenario re-records. The
# checks below stop the seed if an id comes out other than the scenarios expect.
set -eu

SITE=$1

wp() {
	(cd "$SITE" && docker compose -p wp-record-people exec -T cli wp --allow-root --path=/var/www/src "$@")
}

expect() {
	if [ "$2" != "$3" ]; then
		echo "seed: $1 came out as '$2', not '$3'" >&2
		exit 1
	fi
}

# The single site, localhost:8990 (database wordpress_develop). Every password is `password`, a local test value.
ONE=--url=localhost:8990
wp $ONE core install --title="People Parity" --admin_user=admin --admin_password=password \
	--admin_email=admin@example.com --skip-email
# Path-info permalinks, which serve /wp-json/ through nginx with no rewrite test. The install sets permalinks itself
# only if its loopback request reaches the site in time, so they are set here instead.
wp $ONE rewrite structure '/index.php/%year%/%monthnum%/%day%/%postname%/'
# The theme's fallback navigation (post 4, "Main"), which WordPress otherwise creates on the first request that asks
# for it; made here so the requests after it get the same ids however the site is first visited.
expect "the fallback navigation" "$(wp $ONE eval 'echo WP_Navigation_Fallback::get_fallback()->ID;')" "4"
wp $ONE user create editor editor@example.com --role=editor --user_pass=password --porcelain
for login in subscriber promotee doomed resettee profiled keeper; do
	wp $ONE user create "$login" "$login@example.com" --role=subscriber --user_pass=password --porcelain
done
expect "the single site's users" "$(wp $ONE user list --orderby=ID --field=user_login | tr '\n' ' ')" \
	"admin editor subscriber promotee doomed resettee profiled keeper "
# The privacy requests the privacy scenarios act on: 5 and 8 export, 6 and 7 erase.
expect "the privacy requests" "$(wp $ONE eval '
	echo wp_create_user_request( "subscriber@example.com", "export_personal_data" ), " ";
	echo wp_create_user_request( "editor@example.com", "remove_personal_data" ), " ";
	echo wp_create_user_request( "keeper@example.com", "remove_personal_data" ), " ";
	echo wp_create_user_request( "keeper@example.com", "export_personal_data" );
')" "5 6 7 8"

# The network, localhost:8992 (database wordpress_multisite): wp-config.php turns MULTISITE on once
# /var/www/multisite-installed exists. admin 1 is the super admin; siteadmin 4 administers site 1 only; outsider 5
# and stranger 6 belong to the second site alone.
NET=--url=localhost:8992
wp $NET core multisite-install --base=/ --title="People Network" --admin_user=admin --admin_password=password \
	--admin_email=admin@example.com --skip-email --skip-config
touch "$SITE/multisite-installed"
# The main site's permalinks carry /blog/, as a subdirectory network's do; the second site copies them without it.
wp $NET rewrite structure '/blog/%year%/%monthnum%/%day%/%postname%/'
wp $NET user create editor editor@example.com --role=editor --user_pass=password --porcelain
wp $NET user create subscriber subscriber@example.com --role=subscriber --user_pass=password --porcelain
wp $NET site create --slug=second --title="Second Site" --email=admin@example.com --porcelain
wp $NET user create siteadmin siteadmin@example.com --role=administrator --user_pass=password --porcelain
for login in outsider stranger; do
	wp --url=localhost:8992/second/ user create "$login" "$login@example.com" --role=subscriber \
		--user_pass=password --porcelain
done
expect "the network's users" "$(wp $NET user list --network --orderby=ID --field=user_login | tr '\n' ' ')" \
	"admin editor subscriber siteadmin outsider stranger "
expect "the second site's permalinks" "$(wp --url=localhost:8992/second/ option get permalink_structure)" \
	"/%year%/%monthnum%/%day%/%postname%/"
expect "the second site" "$(wp $NET site list --field=url | tr '\n' ' ')" \
	"http://localhost:8992/ http://localhost:8992/second/ "
