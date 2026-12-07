#!/bin/sh
# Seeds the Extensions recording site with WP-CLI. Usage: seed.sh <site dir> [files]
#
# With `files`, only puts the fixture files back (plugins, themes, the overwrite pair and the stored packages' zips),
# as they were before a recording deleted or replaced them; the database comes from seed.sql.
#
# The scenarios name stored packages by id: their recorded answers carry the ids the seed's order gives. Change the
# order or add a step and the package scenarios re-record. The checks below stop the seed if an id comes out other
# than the scenarios expect.
set -eu

SITE=$1
HERE=$(cd "$(dirname "$0")" && pwd)
FIXTURES=$(cd "$HERE/../../extensions" && pwd)

wp() {
	(cd "$SITE" && docker compose -p wp-record-extensions exec -T cli wp --allow-root --path=/var/www/src --url=localhost:8975 "$@")
}

expect() {
	if [ "$2" != "$3" ]; then
		echo "seed: $1 came out as '$2', not '$3'" >&2
		exit 1
	fi
}

files() {
	# The fixture plugins and themes, and version 1.0 of the overwrite pair.
	CONTENT="$SITE/src/wp-content"
	rm -rf "$CONTENT/plugins/parity-"* "$CONTENT/themes/parity-"* "$CONTENT/uploads/parity-"*
	cp -R "$FIXTURES/plugins/"* "$CONTENT/plugins/"
	cp -R "$FIXTURES/themes/"* "$CONTENT/themes/"
	mkdir -p "$CONTENT/plugins/parity-overwrite-plugin" "$CONTENT/themes/parity-overwrite-theme"
	cp "$FIXTURES/packages/parity-overwrite-plugin-1.0/"* "$CONTENT/plugins/parity-overwrite-plugin/"
	cp "$FIXTURES/packages/parity-overwrite-theme-1.0/"* "$CONTENT/themes/parity-overwrite-theme/"

	# Version 2.0 zipped into the uploads folder, as an upload stores it.
	STAGE=$(mktemp -d)
	mkdir -p "$STAGE/parity-overwrite-plugin" "$STAGE/parity-overwrite-theme" "$CONTENT/uploads"
	cp "$FIXTURES/packages/parity-overwrite-plugin-2.0/"* "$STAGE/parity-overwrite-plugin/"
	cp "$FIXTURES/packages/parity-overwrite-theme-2.0/"* "$STAGE/parity-overwrite-theme/"
	(cd "$STAGE" && zip -qrX "$CONTENT/uploads/parity-overwrite-plugin.zip" parity-overwrite-plugin \
		&& zip -qrX "$CONTENT/uploads/parity-overwrite-theme.zip" parity-overwrite-theme \
		&& zip -qrX "$CONTENT/uploads/parity-cancel-plugin.zip" parity-overwrite-plugin \
		&& zip -qrX "$CONTENT/uploads/parity-cancel-theme.zip" parity-overwrite-theme)
	rm -rf "$STAGE"
}

if [ "${2:-}" = files ]; then
	files
	exit 0
fi

# admin 1 is the administrator. The password `password` is a local test value.
wp core install --title="Extensions Parity" --admin_user=admin --admin_password=password \
	--admin_email=admin@example.com --skip-email
# Path-info permalinks, which serve /wp-json/ through nginx with no rewrite test.
wp rewrite structure '/index.php/%year%/%monthnum%/%day%/%postname%/'
# The theme's fallback navigation (post 4), made here so the ids after it do not depend on the first visit.
expect "the fallback navigation" "$(wp eval 'echo WP_Navigation_Fallback::get_fallback()->ID;')" "4"

files

# The stored packages: private `upgrader` attachments of admin 1, as File_Upload_Upgrader stores an upload.
# 5 and 6 are installed over 1.0 (the overwrite comparison); 7 and 8 are cancelled.
expect "the stored packages" "$(wp eval '
	foreach ( array( "parity-overwrite-plugin", "parity-overwrite-theme", "parity-cancel-plugin", "parity-cancel-theme" ) as $name ) {
		$file = WP_CONTENT_DIR . "/uploads/" . $name . ".zip";
		$id   = wp_insert_attachment(
			array(
				"post_title"     => $name . ".zip",
				"post_content"   => "",
				"post_mime_type" => "application/zip",
				"post_status"    => "private",
				"post_author"    => 1,
				"guid"           => content_url( "uploads/" . $name . ".zip" ),
				"context"        => "upgrader",
			),
			$file
		);
		echo $id, " ";
	}
')" "5 6 7 8 "
