# Dashboard scenarios

Recorded against stock WordPress at `1632e47d97` (7.2-RC1-65559-src) with the scripts in
`fixtures/recording/content` (`DIRS=dashboard`, seed restored before each scenario). The scenarios whose `origin` is
`design` are the `*-unbound` twins: the worker's answer while an area is unbound, checked against the rulings.

## Recording environment

Event dates and times (the WordPress Events views, Activity rows) depend on the recording PHP's ICU:

- PHP 8.3.36 (the `ss-p7-content` php container)
- `INTL_ICU_VERSION` 76.1
- ICU data version (`INTL_ICU_DATA_VERSION`) 76.1

## HTTP

Every scenario lists the `dashboard-http-stub` plugin, which answers `api.wordpress.org`, `wordpress.org` and
`planet.wordpress.org` from canned bodies and refuses anything else with `parity_http_blocked`. Every scenario
watches `parity_http_blocked`; no recording fired it. The seed stores `update_core`, `update_plugins` and
`update_themes` site transients checked at 2100-01-01, so that `admin_init` makes no update checks however long after
the seed a scenario runs.

## Admin base

Every GET dashboard scenario sends `X-SS-Admin-Base: http://localhost:8975/wp-admin/`, the detached admin on the
site's own origin; `replay.sh` puts that origin on the worker's allow list. Under Ruling R5 the worker makes the site's
URLs root-relative for an admin on the site's origin or with no admin base (absolute for an admin on another origin),
so this is a configuration in which it answers what the reference's `_wp_admin_root_relative()` gives (`ajaxurl`
`/wp-admin/admin-ajax.php`). Stock WordPress ignores the header.

## Watches

- `clean_url` and `sanitize_title` are left out of the watches although the route table lists them: stock WordPress
  fires them while it boots, before any route, and the recorder keeps a hook's first firing only, so they would be
  recorded at the start of every trace (the 401 answers included). The same holds for the `pre_option_*` hooks of the
  options WordPress reads while it boots; `pre_option_timezone_string` is not one of them (it first fires mid-route),
  so GET dashboard and the events scenarios watch it.
- The recorder records each hook's first firing only: firing counts (`get_default_comment_status` twice,
  `screen_options_show_screen` once, the timezone option filter, `clean_url` per news item) are not recorded.
- `manage_dashboard_columns`, `screen_settings`, `default_hidden_meta_boxes` and `hidden_meta_boxes` fire inside the
  screen adapters; `DASHBOARD_HOOKS` lists them, and the recordings show them in the reference's order.

## Masks

Only what the brief lists: the site host, nonces (`_wpnonce`) in comment action URLs and the Activity date formats
(`Today`/`Tomorrow`, `M jS` and another year's `M jS Y`, then the time). Auto-draft ids are compared for presence only
(`ignore` on `postId`). No `dashOffset` mask: masks apply to strings and `dashOffset` is a number (`0` at score 100;
a float at 95, which PHP and Rust print as the same shortest float).

## Known deviations

Named here and in the scenario notes, not masked:

- On a throw inside the Activity post loop the port restores the global post; WordPress leaves it set.
- If the loop's started step fails, the PHP side resets the global post.
- When a plugin's `update_right_now_text` format skips `%2$s`, the port reads the theme name once more than WordPress
  (one extra gettext and `esc_html`, the same answer): `dashboard-right-now-filtered`.

## Pinned reference behaviour

- After the Activity loop WordPress leaves the global post on the last post shown (`wp_reset_postdata()` has no main
  query post to restore in REST), so a `the_title` filter that reads `get_the_ID()` in Recent Comments sees that
  post's ID (`dashboard-right-now-filtered`). The port calls the same `wp_reset_postdata()` and matches.

## Not recorded

- `help.versionUrl` is `null` at the pin (a 7.2 RC has no About page slug), so the `version-7-3/` slug cannot be
  confirmed here.
- On This Day had no posts in the seed: the untitled `…` title is not recorded.
- The Right Now quota (multisite only): the recording site is single-site.

`loop_no_results` is recorded: one of the subscriber's Activity loops finds no posts (`dashboard-subscriber`). The Welcome panel with
a plugin callback (`dashboard-welcome-panel`), a Site Health score below 100 (`dashboard-site-health-95`) and a
WordPress update offer (`dashboard-core-update`, `version.update`) come from the `acme-dashboard` fixture.
