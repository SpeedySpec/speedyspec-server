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
watches `parity_http_blocked`; no recording fired it. The seed stores fresh `update_core`, `update_plugins` and
`update_themes` site transients so that `admin_init` makes no update checks.

## Watches

- `clean_url`, `sanitize_title` and the `pre_option_*` hooks are left out of the watches although the route table
  lists some of them: stock WordPress fires them while it boots, before any route, and the recorder keeps a hook's
  first firing only, so they would be recorded at the start of every trace (the 401 answers included).
- The recorder records each hook's first firing only: firing counts (`get_default_comment_status` twice,
  `screen_options_show_screen` once, the timezone option filter, `clean_url` per news item) are not recorded.
- `manage_dashboard_columns`, `screen_settings`, `default_hidden_meta_boxes` and `hidden_meta_boxes` fire inside the
  screen adapters; `DASHBOARD_HOOKS` lists them, and the recordings show them in the reference's order.

## Masks

Only what the brief lists: the site host, nonces (`_wpnonce`) in comment action URLs and the Activity date format.
Auto-draft ids are compared for presence only (`ignore` on `postId`). No `dashOffset` mask is needed: at score 100 it
is `0`, and a float is not a string.

## Known deviations

Named here and in the scenario notes, not masked:

- On a throw inside the Activity post loop the port restores the global post; WordPress leaves it set.
- If the loop's started step fails, the PHP side resets the global post.
- When a plugin's `update_right_now_text` format skips `%2$s`, the port reads the theme name once more than WordPress
  (one extra gettext and `esc_html`, the same answer): `dashboard-right-now-filtered`.
- After the Activity loop WordPress leaves the global post on the last post shown, so a `the_title` filter that reads
  `get_the_ID()` in Recent Comments sees that post's ID (`dashboard-right-now-filtered`).

## Not recorded

- `help.versionUrl` is `null` at the pin (a 7.2 RC has no About page slug), so the `version-7-3/` slug cannot be
  confirmed here.
- On This Day had no posts in the seed: the untitled `…` title is not recorded.
- The Right Now quota (multisite only): the recording site is single-site.
- `loop_no_results`: the seed's Activity has posts.
