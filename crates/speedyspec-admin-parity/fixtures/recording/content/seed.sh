#!/bin/sh
# Seeds the Content recording site with WP-CLI. Usage: seed.sh <site dir>
#
# The scenarios name users, posts and attachments by id, and each writing scenario has posts of its own, so no
# scenario's answer depends on what the ones before it wrote (a disabled scenario writes on the recording side only).
# The checks below stop the seed if an id comes out other than the scenarios expect. Every post has a fixed date, so
# Find Posts answers the same on any day.
set -eu

SITE=$1

wp() {
	(cd "$SITE" && docker compose -p ss-p7-content exec -T cli wp --allow-root --path=/var/www/src --url=localhost:8975 "$@")
}

expect() {
	if [ "$2" != "$3" ]; then
		echo "seed: $1 came out as '$2', not '$3'" >&2
		exit 1
	fi
}

# The next post's id, created with `wp post create` and the arguments given, dated November 2026: each `expect`
# group below runs in its own subshell, so the day counts from 1 again in each (still the same dates every run).
DAY=0
post() {
	DAY=$((DAY + 1))
	wp post create --porcelain --post_date="2026-11-$(printf %02d "$DAY") 10:00:00" "$@"
}

# Every password is `password`, a local test value.
wp core install --title="Content Parity" --admin_user=admin --admin_password=password \
	--admin_email=admin@example.com --skip-email
# Path-info permalinks, which serve /wp-json/ through nginx with no rewrite test.
wp rewrite structure '/index.php/%year%/%monthnum%/%day%/%postname%/'
# The theme's fallback navigation (post 4), made here so the ids after it do not depend on the first visit.
expect "the fallback navigation" "$(wp eval 'echo WP_Navigation_Fallback::get_fallback()->ID;')" "4"
# The install's own posts (1 Hello world!, 2 Sample Page, 3 Privacy Policy) and the navigation on a fixed date, in SQL
# (an update would add revisions, and move the ids after them).
wp eval 'global $wpdb; $wpdb->query( "UPDATE $wpdb->posts SET post_date = '"'"'2026-10-01 10:00:00'"'"', post_date_gmt = '"'"'2026-10-01 10:00:00'"'"' WHERE ID <= 4" );'

expect "the users" "$(
	wp user create editor editor@example.com --role=editor --user_pass=password --display_name=Editor --porcelain
	wp user create subscriber subscriber@example.com --role=subscriber --user_pass=password --porcelain
	wp user create author author@example.com --role=author --user_pass=password --display_name=Author --porcelain
)" "2
3
4"

# Posts 5-23, as the posts scenarios use them (by the administrator, published, unless named).
expect "the posts" "$(
	post --post_title='Bulk Trash A' --post_status=publish
	post --post_title='Bulk Trash B' --post_status=publish
	post --post_title='Author Own A' --post_status=publish --post_author=4
	post --post_title='Author Own B' --post_status=publish --post_author=4
	post --post_title='Not The Author'"'"'s' --post_status=publish
	post --post_title='Bulk Untrash' --post_status=publish
	post --post_title='Bulk Untrash Undo' --post_status=publish
	post --post_title='Bulk Delete' --post_status=publish
	post --post_type=page --post_title='Empty Trash A' --post_status=publish
	post --post_type=page --post_title='Empty Trash B' --post_status=publish
	post --post_title='Bulk Edit' --post_status=publish
	post --post_title='Row Trash' --post_status=publish
	post --post_title='Row Untrash' --post_status=publish
	post --post_title='Row Delete' --post_status=publish
	post --post_title='Row Referer' --post_status=publish
	post --post_title='Quick Edit' --post_status=publish
	post --post_title='Quick Edit Acme' --post_status=publish
	post --post_title='Quick Edit Locked' --post_status=publish
	post --post_title='Locked' --post_status=publish
)" "5
6
7
8
9
10
11
12
13
14
15
16
17
18
19
20
21
22
23"
# Find Posts' rows: one of each status it labels, all matching the search `Findable`.
expect "the findable posts" "$(
	post --post_title='Findable Published' --post_status=publish
	post --post_title='Findable Draft' --post_status=draft
	post --post_title='Findable Pending' --post_status=pending
	post --post_title='Findable Private' --post_status=private
	post --post_type=page --post_title='Findable Page' --post_status=publish
	post --post_title='Findable Scheduled' --post_status=future --post_date='2030-01-01 10:00:00'
)" "24
25
26
27
28
29"
# Attachments 30-36, as the media scenarios use them: no file, an image's type, unattached unless named.
expect "the attachments" "$(
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Trash'
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Delete'
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Trashed'
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Bulk Attach'
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Attach'
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Detach' --post_parent=1
	post --post_type=attachment --post_status=inherit --post_mime_type=image/png --post_title='Media Forbidden'
)" "30
31
32
33
34
35
36"

# In the Trash, as the Trash does it (each keeps its status before in `_wp_trash_meta_status`): the posts the restore
# and delete scenarios take, the pages Empty Trash takes, and one attachment.
wp eval 'foreach ( array( 10, 11, 12, 13, 14, 17, 19, 32 ) as $id ) { wp_trash_post( $id ); }'
expect "the trash" "$(wp eval 'global $wpdb; echo implode( ",", $wpdb->get_col( "SELECT ID FROM $wpdb->posts WHERE post_status = '"'"'trash'"'"' ORDER BY ID" ) );')" \
	"10,11,12,13,14,17,19,32"
