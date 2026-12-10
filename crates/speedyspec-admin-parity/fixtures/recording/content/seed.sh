#!/bin/sh
# Seeds the Content recording site with WP-CLI. Usage: seed.sh <site dir>
#
# The scenarios name users, posts, attachments and terms by id, and each writing scenario has rows of its own, so no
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

# Terms 2-20, as the terms scenarios use them (the install's own is 1, Uncategorized, the default category). A
# fresh install's term ids and term_taxonomy ids are the same. Each writing scenario has a term of its own.
expect "the categories" "$(
	wp term create category 'Inline Quick' --porcelain
	wp term create category 'Inline Taken' --slug=inline-taken --porcelain
	wp term create category 'Inline Dup' --porcelain
	wp term create category 'Inline Backslash' --porcelain
	wp term create category 'Update Save' --porcelain
	wp term create category 'Update Dup' --porcelain
	wp term create category 'Update Referer' --porcelain
	wp term create category 'Update Location' --porcelain
	wp term create category 'Delete List' --porcelain
	wp term create category 'Delete Screen' --porcelain
	wp term create category 'Bulk Delete A' --porcelain
	wp term create category 'Bulk Delete B' --porcelain
	wp term create category 'Bulk Paged' --porcelain
	wp term create category 'Duplicate Name' --porcelain
)" "2
3
4
5
6
7
8
9
10
11
12
13
14
15"
expect "the tags" "$(
	wp term create post_tag 'Seashell' --porcelain
	wp term create post_tag 'Seaweed' --porcelain
	wp term create post_tag 'Mountain' --porcelain
)" "16
17
18"
# The fixture plugin's taxonomies, registered here as its `init` callback does.
expect "the plugin's terms" "$(
	wp eval 'require PARITY_PLUGIN_DIR . "/acme-terms/acme-terms.php"; acme_terms_register();
		echo wp_insert_term( "Genre Parent", "acme_genre" )["term_id"], "\n";
		echo wp_insert_term( "Hidden Sea", "acme_hidden" )["term_id"], "\n";'
)" "19
20"
# Term 5's description holds a backslash, stored as it is (wp_insert_term() would unslash it).
wp eval 'global $wpdb; $wpdb->update( $wpdb->term_taxonomy, array( "description" => "a" . chr( 92 ) . "b" ), array( "term_id" => 5 ) ); clean_term_cache( 5, "category" );'
expect "the backslash description" "$(wp term get category 5 --field=description)" 'a\b'
expect "the term_taxonomy ids" \
	"$(wp eval 'global $wpdb; echo implode( ",", $wpdb->get_col( "SELECT term_taxonomy_id FROM $wpdb->term_taxonomy WHERE term_taxonomy_id <> term_id OR term_taxonomy_id > 20" ) );')" ""
# Post 44 (after the revisions 37-43 that trashing made) is in Bulk Delete A alone, and the term has a meta of its
# own: deleting the term moves the post to Uncategorized and deletes the meta. The terms scenarios watch the post's
# relationships (`object_id = 44`) beside those of the seed's terms (2-20).
expect "the term holder" "$(post --post_title='Term Holder' --post_status=publish --post_category=12)" "44"
wp term meta add 12 acme_note kept

# The comments and links scenarios' rows (record.sh and replay.sh restore the seed before each of their scenarios, so
# they share them). Posts 45-47 hold the comments: 45 published, 46 in the Trash (its comments with it), 47 a draft.
expect "the comment posts" "$(
	post --post_title='Comment Post' --post_status=publish
	post --post_title='Comment Trashed Post' --post_status=publish
	post --post_title='Comment Draft Post' --post_status=draft
)" "45
46
47"
# User 5 may moderate comments and nothing more: a subscriber with `moderate_comments`.
expect "the moderator" "$(wp user create moderator moderator@example.com --role=subscriber --user_pass=password --display_name=Moderator --porcelain)" "5"
wp user add-cap 5 moderate_comments
# Comments 2-8, by a visitor on post 45 unless named, each on a fixed date: 2 approved, 3 pending, 4 spam and 5 in the
# Trash (both as the Spam and Trash links do it, keeping the status before in `_wp_trash_meta_status`), 6 on post 46
# (trashed with it), 7 on the draft 47, and 8 the administrator's reply to 2 (a reply with its text is a duplicate).
comment() {
	wp comment create --porcelain --comment_author=Visitor --comment_author_email=visitor@example.com \
		--comment_author_IP=127.0.0.1 "$@"
}
expect "the comments" "$(
	comment --comment_post_ID=45 --comment_date='2026-11-20 10:00:00' --comment_approved=1 --comment_content='Approved comment.'
	comment --comment_post_ID=45 --comment_date='2026-11-20 10:01:00' --comment_approved=0 --comment_content='Pending comment.'
	comment --comment_post_ID=45 --comment_date='2026-11-20 10:02:00' --comment_approved=1 --comment_content='Spam comment.'
	comment --comment_post_ID=45 --comment_date='2026-11-20 10:03:00' --comment_approved=1 --comment_content='Trashed comment.'
	comment --comment_post_ID=46 --comment_date='2026-11-20 10:04:00' --comment_approved=1 --comment_content='Comment on a trashed post.'
	comment --comment_post_ID=47 --comment_date='2026-11-20 10:05:00' --comment_approved=1 --comment_content='Comment on a draft.'
	wp comment create --porcelain --comment_post_ID=45 --comment_parent=2 --user_id=1 --comment_author=admin \
		--comment_author_email=admin@example.com --comment_author_IP=127.0.0.1 --comment_date='2026-11-20 10:06:00' \
		--comment_approved=1 --comment_content='Duplicate reply.'
)" "2
3
4
5
6
7
8"
# The install's own comment (1, on post 1) on a fixed date too, in SQL.
wp eval 'global $wpdb; $wpdb->query( "UPDATE $wpdb->comments SET comment_date = '"'"'2026-10-01 10:00:00'"'"', comment_date_gmt = '"'"'2026-10-01 10:00:00'"'"' WHERE comment_ID = 1" ); clean_comment_cache( 1 );'
wp eval 'wp_spam_comment( 4 ); wp_trash_comment( 5 ); wp_trash_post( 46 );'
expect "the comment statuses" \
	"$(wp eval 'global $wpdb; echo implode( ",", $wpdb->get_col( "SELECT comment_approved FROM $wpdb->comments ORDER BY comment_ID" ) );')" \
	"1,1,0,spam,trash,post-trashed,1,1"
# Links 1-4, without categories (the default link category, 2, is not a link category, so none is set): 1 saved, 2
# deleted, 3 and 4 deleted in bulk. The Link Manager stays off; each links scenario turns it on (or off) in `setup`.
expect "the links" "$(
	wp eval 'require_once ABSPATH . "wp-admin/includes/bookmark.php";
		foreach ( array( "Save Link", "Delete Link", "Bulk Link A", "Bulk Link B" ) as $name ) {
			echo wp_insert_link( array( "link_name" => $name, "link_url" => "https://example.com/" . sanitize_title( $name ) ) ), "\n";
		}'
)" "1
2
3
4"

# The dashboard scenarios' rows (record.sh and replay.sh restore the seed before each of them). User 6 has no role, so
# it may not open the Dashboard. Post 49 (after the revision 48 that trashing post 46 made) is the administrator's
# Quick Draft auto-draft, kept in their `dashboard_quick_press_last_post_id` as the Dashboard keeps it; post 50 is the
# editor's, which the administrator may not save.
expect "the user with no role" "$(wp user create norole norole@example.com --role=subscriber --user_pass=password --display_name='No Role' --porcelain)" "6"
wp user remove-role 6 subscriber
expect "the no-role user's roles" "$(wp eval 'echo implode( ",", get_userdata( 6 )->roles );')" ""
expect "the Quick Draft auto-drafts" "$(
	wp eval 'require_once ABSPATH . WPINC . "/admin/post.php";
		foreach ( array( 1, 2 ) as $user_id ) {
			wp_set_current_user( $user_id );
			$post = get_default_post_to_edit( "post", true );
			update_user_option( $user_id, "dashboard_quick_press_last_post_id", (int) $post->ID );
			echo $post->ID, "\n";
		}'
)" "49
50"
# The auto-drafts on a fixed date, in SQL (no revision, no hook).
wp eval 'global $wpdb; $wpdb->query( "UPDATE $wpdb->posts SET post_date = '"'"'2026-11-25 10:00:00'"'"', post_date_gmt = '"'"'2026-11-25 10:00:00'"'"', post_modified = '"'"'2026-11-25 10:00:00'"'"', post_modified_gmt = '"'"'2026-11-25 10:00:00'"'"' WHERE ID IN ( 49, 50 )" ); clean_post_cache( 49 ); clean_post_cache( 50 );'
# The editor's saved WordPress Events location, as the Events API located it by the scenarios' address
# (`X-Forwarded-For: 203.0.113.9`, anonymized): the cached-events scenario reads it.
wp user meta update 2 community-events-location '{"ip":"203.0.113.0"}' --format=json
expect "the editor's events location" "$(wp eval 'echo wp_json_encode( get_user_meta( 2, "community-events-location", true ) );')" '{"ip":"203.0.113.0"}'
# Core, plugin and theme updates checked, with none found: the Dashboard's `admin_init` would otherwise check them on
# api.wordpress.org, which the `dashboard-http-stub` fixture refuses (`parity_http_blocked`). The checks are dated
# 2100-01-01 (4102444800), so `_maybe_update_*()`'s twelve-hour window (`time() - last_checked`) never runs out and a
# replay from the same seed.sql makes no update check, however much later.
wp eval '
	$core                  = new stdClass();
	$core->updates         = array();
	$core->version_checked = wp_get_wp_version();
	$core->translations    = array();
	$core->last_checked    = 4102444800;
	set_site_transient( "update_core", $core );
	foreach ( array( "update_plugins", "update_themes" ) as $transient ) {
		$current               = new stdClass();
		$current->last_checked = 4102444800;
		$current->checked      = array();
		$current->response     = array();
		$current->no_update    = array();
		$current->translations = array();
		set_site_transient( $transient, $current );
	}'
