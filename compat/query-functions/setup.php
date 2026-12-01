<?php

declare(strict_types=1);

/**
 * Sets up the query-functions scenarios the same way on both sides: the query-loop area's setup
 *  (compat/query-loop/setup.php, itself over compat/query-run/setup.php), plus the random-content suite's fixtures and
 *  the report each `query.php` or `post.php` function call makes.
 *
 *  The seed is the query-loop area's plus, for randomContentRedirect.php's tests (their fixtures by fixed ID):
 *  - users 6 `random-editor` (editor, nicename `random-editor`) and 7 `random-admin` (administrator);
 *  - categories 11 `arts`, 12 `sport` and 13 `empty`; tag 14 `impressionism` (`Impressionism`);
 *  - posts 100 `cassatt` (`Cassatt`, 1844-05-22 00:00:00, by user 7, in `arts`, tagged `impressionism`) and 101
 *    `baseball` (`Baseball`, 2005-10-27 04:01:00, by user 6, in `sport`).
 *  A scenario adds what else its test creates through compat_change() (the query-loop area's), with explicit IDs
 *  from 110.
 *
 *  Each compat_fn() step calls one function (or `go_to`, a whole request through stock `WP`, or `do_action`) and
 *  reports: the answer (or what it threw); `$wp_query` and `$wp_the_query` (which query each is, its state as a diff
 *  from a fresh query, compat_run_state(), and whether the two are the same object; `$wp_query` is `=previous` when it
 *  is what the scenario's previous compat_fn() step reported); the globals; the hooks the
 *  step's `record` names; the statements and `num_queries`; the `random-content` cache (`max_post_id`, the main
 *  query's pool and its lock, at the keys RC2 computes) and the `post-queries` entries of every old-slug and old-date
 *  statement the scenario ran, each with its salt symbolically; the redirect (`wp_redirect`'s location and status,
 *  which a `wp_redirect` filter throwing {@link Compat_Redirect} captures, as the suites do, so `exit` is never
 *  reached); the headers `header()` was given during the step (`headers_list()`, after `header_remove()` at the
 *  step's start; the port answers them through its `Responses` port) and the status; and the notices.
 */

require_once __DIR__ . '/../query-loop/setup.php';

/**
 * The randomContentRedirect.php fixtures the docblock lists.
 */
function compat_fn_seed(): void
{
    global $wpdb;
    $wpdb->suppress_errors(true);
    foreach ([6 => ['random-editor', 'editor'], 7 => ['random-admin', 'administrator']] as $id => [$login, $role])
    {
        $wpdb->insert('wp_users', [
            'ID' => $id, 'user_login' => $login, 'user_pass' => '', 'user_nicename' => $login,
            'user_email' => "$login@example.org", 'user_registered' => compat_run_date(0),
            'display_name' => ucfirst($login),
        ]);
        $wpdb->insert('wp_usermeta', [
            'user_id' => $id, 'meta_key' => 'wp_capabilities', 'meta_value' => serialize([$role => true]),
        ]);
    }
    foreach ([
        11 => ['Arts', 'arts', 'category', 1],
        12 => ['Sport', 'sport', 'category', 1],
        13 => ['Empty', 'empty', 'category', 0],
        14 => ['Impressionism', 'impressionism', 'post_tag', 1],
    ] as $id => [$name, $slug, $taxonomy, $count])
    {
        $wpdb->insert('wp_terms', ['term_id' => $id, 'name' => $name, 'slug' => $slug]);
        $wpdb->insert('wp_term_taxonomy', [
            'term_taxonomy_id' => $id, 'term_id' => $id, 'taxonomy' => $taxonomy, 'description' => '',
            'parent' => 0, 'count' => $count,
        ]);
    }
    foreach ([
        100 => ['cassatt', 'Cassatt', '1844-05-22 00:00:00', 7, [11, 14]],
        101 => ['baseball', 'Baseball', '2005-10-27 04:01:00', 6, [12]],
    ] as $id => [$name, $title, $date, $author, $terms])
    {
        $wpdb->insert('wp_posts', compat_base_post_row($id, 'post', 'publish', $author, [
            'post_name' => $name, 'post_title' => $title, 'post_date' => $date, 'post_date_gmt' => $date,
            'post_modified' => $date, 'post_modified_gmt' => $date,
        ]));
        foreach ($terms as $term)
        {
            $wpdb->insert('wp_term_relationships', ['object_id' => $id, 'term_taxonomy_id' => $term]);
        }
    }
    $wpdb->suppress_errors(false);
    compat_run_analyze(['wp_users', 'wp_usermeta', 'wp_terms', 'wp_term_taxonomy', 'wp_posts', 'wp_term_relationships']);
    wp_cache_flush();
}

compat_fn_seed();

/**
 * The `random-content` group as the step leaves it: `max_post_id`, and for the main query (a random-content request's)
 *  the pool and its lock at the key RC2 computes from the query's request and sample (`pool:<md5>`, the md5 reported
 *  as RC2's input, the request without the sample clause), each `{value}` or `false`; a pool's `expires` is reported
 *  relative to the frozen clock.
 *
 * @return array<string, mixed>
 */
function compat_fn_random_cache(): array
{
    global $wpdb;
    $out = ['max_post_id' => compat_plain(wp_cache_get('max_post_id', 'random-content'))];
    $main = $GLOBALS['wp_the_query'] ?? null;
    if ($main instanceof WP_Query && is_string($main->request) && is_array($main->get('random_sample_ids'))
        && [] !== $main->get('random_sample_ids'))
    {
        $request = $wpdb->remove_placeholder_escape($main->request);
        $clause = "{$wpdb->posts}.ID IN (" . implode(',', array_map('intval', $main->get('random_sample_ids'))) . ')';
        if (1 === substr_count($request, $clause))
        {
            $key = 'pool:' . md5(str_replace($clause, '', $request));
            $pool = wp_cache_get($key, 'random-content');
            if (is_array($pool) && isset($pool['expires']) && is_int($pool['expires']))
            {
                $pool['expires'] = 'clock+' . ($pool['expires'] - time());
            }
            $out['pool'] = compat_base_plain($pool);
            $out['lock'] = compat_plain(wp_cache_get($key . ':lock', 'random-content'));
        }
    }
    return $out;
}

/**
 * The `post-queries` entries of the old-slug and old-date statements the scenario ran (keyed `<kind>:<md5>` as RC2
 *  keys them, the md5 over the statement as run): `{data, salt}` with the salt symbolically (compat_run_salt()), or
 *  `false`.
 *
 * @return array<string, mixed>
 */
function compat_fn_post_queries(): array
{
    $out = [];
    foreach ($GLOBALS['compat_fn_old_sql'] ?? [] as $key)
    {
        $entry = wp_cache_get($key, 'post-queries');
        $out[$key] = is_array($entry)
            ? ['data' => compat_plain($entry['data'] ?? null), 'salt' => compat_run_salt($entry['salt'] ?? null, [['posts']])]
            : compat_plain($entry);
    }
    return $out;
}

/**
 * On `query` (with the statement log): keeps the cache key of each old-slug or old-date statement
 *  (`find_post_by_old_slug:<md5>`, `find_post_by_old_date:<md5>`) for compat_fn_post_queries().
 */
function compat_fn_old_sql($sql)
{
    if (is_string($sql) && str_starts_with($sql, 'SELECT post_id FROM '))
    {
        $kind = str_contains($sql, "meta_key = '_wp_old_date'") ? 'find_post_by_old_date' : 'find_post_by_old_slug';
        $key = $kind . ':' . md5($sql);
        if (!in_array($key, $GLOBALS['compat_fn_old_sql'] ?? [], true))
        {
            $GLOBALS['compat_fn_old_sql'][] = $key;
        }
    }
    return $sql;
}

/**
 * What a query global holds: `"{unset}"`, or which query it is (compat_base_which()) with its state
 *  (compat_run_state(), its integer lists compacted, and a `leading` key list of more than 120 bytes as
 *  `md5:<digest>:<count>`) and cursor.
 *
 * @return mixed
 */
function compat_fn_query_global(string $name)
{
    if (!array_key_exists($name, $GLOBALS))
    {
        return '{unset}';
    }
    $value = $GLOBALS[$name];
    if (!$value instanceof WP_Query)
    {
        return ['value' => compat_base_plain($value)];
    }
    $state = compat_fn_compact(compat_run_state($value));
    $leading = $state['query_vars']['leading'] ?? null;
    if (is_string($leading) && strlen($leading) > 120)
    {
        // A request's vars lead with WP's whole list of query vars: their order, as a digest and a count.
        $state['query_vars']['leading'] = 'md5:' . md5($leading) . ':' . (substr_count($leading, ',') + 1);
    }
    return [
        'which' => compat_base_which($value),
        'state' => $state,
        'cursor' => compat_base_cursor($value),
    ];
}

/**
 * On `pre_update_option_rewrite_rules`: records that the rules are written (a flush), as their count and the md5 of
 *  their serialization, old and new; answers the new value unchanged.
 */
function compat_fn_rules_flush($value, $old_value = null)
{
    $digest = static fn ($rules) => is_array($rules) ? count($rules) . ':' . md5(serialize($rules)) : compat_plain($rules);
    $GLOBALS['compat_hooks'][] = ['hook' => 'pre_update_option_rewrite_rules', 'new' => $digest($value), 'old' => $digest($old_value)];
    return $value;
}

/**
 * Plain data with every list of more than three integers written `"int:<id>,.."` (compat_run_id_list()'s form):
 *  the random sample's fifty IDs would otherwise take a line each.
 *
 * @return mixed
 */
function compat_fn_compact($value)
{
    if (!is_array($value))
    {
        return $value;
    }
    if (count($value) > 3 && array_is_list($value) && [] === array_filter($value, static fn ($v) => !is_int($v)))
    {
        return 'int:' . implode(',', $value);
    }
    $out = [];
    foreach ($value as $key => $item)
    {
        $out[$key] = compat_fn_compact($item);
    }
    return $out;
}

/**
 * Calls one function and reports it (the docblock's fields).
 *
 *  `$name` is the function, `go_to` (a request: compat_base_go_to() with `$args[0]` the URL and `$args[1]` its
 *  options, firing `template_redirect`), or `do_action`. `$args` are its arguments (scenario markers become values
 *  when the call runs, after the step's set-up). `$opts`:
 *  - `wp_query`: `unset` (unset `$wp_query`), `unset_both` (and `$wp_the_query`), `subclass` (both become a
 *    {@link Compat_Loop_Override} with `override`'s overrides), `fresh` (both a new `WP_Query`), or kept;
 *  - `query`: the query `$wp_query` runs before the call; `request`: a request (compat_base_go_to(), without
 *    `template_redirect`) before the call, `request_opts` its options;
 *  - `options`, `user`, `filters`: as compat_query_run() reads them; `admin`: `is_admin()` true;
 *  - `method`: `REQUEST_METHOD` for the call (null unsets it);
 *  - `redirect`: `prevent` (the `wp_redirect` filter answers false rather than throwing) or `none` (no filter);
 *  - `record`: the hooks recorded;
 *  - `max_id`: `max_post_id` cached in `random-content` before the call (null deletes it);
 *  - `seed`: the random sequence's seed (20261201 by default).
 *
 * @return array<string, mixed>
 */
function compat_fn($name, $args = array(), $opts = array()): array
{
    global $wpdb;
    $opts = compat_value($opts);
    compat_rand_reset((int) ($opts['seed'] ?? 20261201));
    compat_run_options(compat_base_value($opts['options'] ?? []));
    if (array_key_exists('user', $opts))
    {
        wp_set_current_user((int) $opts['user']);
    }
    if (!empty($opts['admin']))
    {
        $GLOBALS['current_screen'] = new Compat_Screen(true);
    }
    else
    {
        unset($GLOBALS['current_screen']);
    }
    $filters = compat_base_value($opts['filters'] ?? []);
    compat_run_add_filters($filters);
    $setup = [];
    if (isset($opts['request']))
    {
        $setup['request'] = compat_attempt(static fn () => compat_base_go_to(
            compat_base_value($opts['request']),
            ['template_redirect' => false] + ($opts['request_opts'] ?? [])
        ));
    }
    switch ($opts['wp_query'] ?? 'keep')
    {
        case 'unset':
            unset($GLOBALS['wp_query']);
            break;
        case 'unset_both':
            unset($GLOBALS['wp_query'], $GLOBALS['wp_the_query']);
            break;
        case 'subclass':
            $q = new Compat_Loop_Override();
            $q->compat_overrides = $opts['override'] ?? [];
            $GLOBALS['wp_the_query'] = $q;
            $GLOBALS['wp_query'] = $q;
            break;
        case 'fresh':
            $GLOBALS['wp_the_query'] = new WP_Query();
            $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
            break;
    }
    if (isset($opts['query']) && ($GLOBALS['wp_query'] ?? null) instanceof WP_Query)
    {
        $setup['query'] = compat_attempt(static fn () => compat_run_posts($GLOBALS['wp_query']->query(compat_base_value($opts['query']))));
    }
    SpeedySpecCompat::$vars['q'] = $GLOBALS['wp_query'] ?? null;
    if (array_key_exists('max_id', $opts))
    {
        if (null === $opts['max_id'])
        {
            wp_cache_delete('max_post_id', 'random-content');
        }
        else
        {
            wp_cache_set('max_post_id', $opts['max_id'], 'random-content', 600);
        }
    }
    $method_set = array_key_exists('method', $opts);
    $method_before = $_SERVER['REQUEST_METHOD'] ?? null;
    if ($method_set)
    {
        if (null === $opts['method'])
        {
            unset($_SERVER['REQUEST_METHOD']);
        }
        else
        {
            $_SERVER['REQUEST_METHOD'] = $opts['method'];
        }
    }
    $redirect = $opts['redirect'] ?? 'throw';
    if ('throw' === $redirect)
    {
        add_filter('wp_redirect', 'compat_filter_wp_redirect', 10, 2);
    }
    elseif ('prevent' === $redirect)
    {
        add_filter('wp_redirect', 'compat_filter_wp_redirect_prevent', 10, 2);
    }
    unset($GLOBALS['compat_redirect']);
    $record = $opts['record'] ?? [];
    compat_base_record_hooks($record, true);
    header_remove();
    http_response_code(200);
    $GLOBALS['compat_hooks'] = [];
    $GLOBALS['compat_statements'] = [];
    compat_reset_notices();
    $before = $wpdb->num_queries;
    compat_base_log_start();
    add_filter('query', 'compat_fn_old_sql', PHP_INT_MAX);

    $attempt = compat_attempt_raw(static function () use ($name, $args)
    {
        $args = compat_base_value($args);
        if ('go_to' === $name)
        {
            return compat_base_go_to($args[0], $args[1] ?? []);
        }
        return $name(...$args);
    });

    compat_base_log_stop();
    remove_filter('query', 'compat_fn_old_sql', PHP_INT_MAX);
    $queries = $wpdb->num_queries - $before;
    $headers = headers_list();
    $status = http_response_code();
    if (isset($GLOBALS['compat_redirect']))
    {
        $GLOBALS['compat_last_redirect'] = $GLOBALS['compat_redirect'];
    }
    compat_base_record_hooks($record, false);
    remove_filter('wp_redirect', 'compat_filter_wp_redirect', 10);
    remove_filter('wp_redirect', 'compat_filter_wp_redirect_prevent', 10);
    compat_run_remove_filters($filters);
    if ($method_set)
    {
        if (null === $method_before)
        {
            unset($_SERVER['REQUEST_METHOD']);
        }
        else
        {
            $_SERVER['REQUEST_METHOD'] = $method_before;
        }
    }
    if (array_key_exists('returned', $attempt))
    {
        $attempt = ['answer' => compat_base_plain($attempt['returned'])];
    }
    elseif (Compat_Redirect::class === ($attempt['threw'] ?? null))
    {
        $attempt = ['answer' => '{redirected}'];
    }
    $wp_query = compat_fn_query_global('wp_query');
    // The same as the scenario's previous compat_fn() step reported: `=previous` (most calls after a request leave the
    // main query as it was).
    $previous = $GLOBALS['compat_fn_previous_wp_query'] ?? null;
    $GLOBALS['compat_fn_previous_wp_query'] = $wp_query;
    if (null !== $previous && $previous === $wp_query && is_array($wp_query))
    {
        $wp_query = '=previous';
    }
    $identical = array_key_exists('wp_query', $GLOBALS) && array_key_exists('wp_the_query', $GLOBALS)
        && $GLOBALS['wp_query'] === $GLOBALS['wp_the_query'];
    $report = $setup + $attempt;
    if ('go_to' === $name)
    {
        // What WP parsed, and whether the random-content redirect is hooked (WP::handle_random() adds it at 100).
        $report['wp'] = [
            'request' => compat_plain($GLOBALS['wp']->request),
            'matched_rule' => compat_plain($GLOBALS['wp']->matched_rule),
            'query_vars' => compat_base_plain($GLOBALS['wp']->query_vars),
            'redirect_hooked' => has_action('template_redirect', 'wp_random_content_redirect'),
        ];
    }
    $override = $GLOBALS['wp_query'] ?? null;
    if ($override instanceof Compat_Loop_Override)
    {
        // The overridden calls the step made on the subclass, as compat_loop() reports them.
        $report['calls'] = $override->compat_calls;
        $override->compat_calls = [];
    }
    $report += [
        'wp_query' => $wp_query,
        'wp_the_query' => $identical ? '=wp_query' : compat_fn_query_global('wp_the_query'),
        'identical' => $identical,
        'globals' => compat_base_globals(),
        'hooks' => $GLOBALS['compat_hooks'],
        'statements' => $GLOBALS['compat_statements'],
        'num_queries' => $queries,
        'random_content' => compat_fn_random_cache(),
        'post_queries' => compat_fn_post_queries(),
        'redirect' => compat_plain($GLOBALS['compat_redirect'] ?? null),
        'headers' => $headers,
        'status' => $status,
    ];
    return $report + compat_diagnostics();
}

/**
 * vars.php's subject through `WP`: fires `init` again (as the test does) and answers `$wp->public_query_vars`.
 *
 * @return list<string>
 */
function compat_fn_public_query_vars(): array
{
    do_action('init');
    return $GLOBALS['wp']->public_query_vars;
}

/**
 * The `$wp_query` conditionals assertQueryTrue() checks, as `name=answer` pairs of the ones that are true (the
 *  PHPUnit helper's list), so a request step's conditionals are reported whole.
 */
function compat_fn_conditionals(): string
{
    $true = [];
    foreach (['is_404', 'is_admin', 'is_archive', 'is_attachment', 'is_author', 'is_category', 'is_comment_feed',
        'is_date', 'is_day', 'is_embed', 'is_feed', 'is_front_page', 'is_home', 'is_privacy_policy', 'is_month',
        'is_page', 'is_paged', 'is_post_type_archive', 'is_preview', 'is_robots', 'is_favicon', 'is_sitemap',
        'is_search', 'is_single', 'is_singular', 'is_tag', 'is_tax', 'is_time', 'is_trackback', 'is_year'] as $name)
    {
        if ('is_admin' === $name)
        {
            $answer = is_admin();
        }
        else
        {
            $answer = $name();
        }
        if ($answer)
        {
            $true[] = $name;
        }
    }
    return implode(',', $true);
}

/** On `template_redirect` at a test's priority: does nothing (a stand-in for a callback the suites add). */
function compat_fn_noop(...$args)
{
    return $args[0] ?? null;
}

/** On `pre_get_posts`: sets the query's `post_type` to `quote`. */
function compat_fn_pre_get_posts_quote($q)
{
    $q->set('post_type', 'quote');
}

/** On `pre_get_posts`: sets the query's `post_type` to `page` (not randomable). */
function compat_fn_pre_get_posts_page($q)
{
    $q->set('post_type', 'page');
}

/** On `pre_get_posts`: excludes post 100 from the query. */
function compat_fn_pre_get_posts_exclude($q)
{
    $q->set('post__not_in', [100]);
}

/** On `pre_get_posts`: a theme's archive customisation of the main query (`orderby`, `order`, `posts_per_page`). */
function compat_fn_pre_get_posts_archive($q)
{
    if ($q->is_main_query())
    {
        $q->set('orderby', 'title');
        $q->set('order', 'ASC');
        $q->set('posts_per_page', 12);
    }
}

/** On `pre_get_posts`: sets `posts_per_page` to 10. */
function compat_fn_pre_get_posts_ppp($q)
{
    $q->set('posts_per_page', 10);
}

/** On `pre_get_posts`: sets `offset` to 2. */
function compat_fn_pre_get_posts_offset($q)
{
    $q->set('offset', 2);
}

/** On `pre_get_posts`: sets `nopaging` true. */
function compat_fn_pre_get_posts_nopaging($q)
{
    $q->set('nopaging', true);
}

/** On `pre_get_posts`: sets `suppress_filters` true. */
function compat_fn_pre_get_posts_suppress($q)
{
    $q->set('suppress_filters', true);
}

/** On `pre_get_posts`: records is_main_query() (the function), which raises its notice inside the hook. */
function compat_fn_pre_get_posts_is_main_query($q)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'pre_get_posts', 'is_main_query' => is_main_query(), 'method' => $q->is_main_query()];
}

/** On `pre_get_posts`: sets the query's `post_type` to an array holding a non-string, as a plugin might. */
function compat_fn_pre_get_posts_odd_types($q)
{
    $q->set('post_type', [5, 'post', null]);
}

/** On `query`: answers the highest post ID as on a site without posts (`SELECT MAX(ID)` of no rows: null). */
function compat_fn_no_posts_max_id($query)
{
    return is_string($query) && str_contains($query, 'SELECT MAX(ID)') ? 'SELECT MAX(ID) FROM wp_posts WHERE 1 = 0' : $query;
}

/** On `posts_orderby`, `post_limits`, `posts_where` at priority 30: a theme's SQL customisations. */
function compat_fn_sql_orderby($orderby)
{
    return 'wp_posts.post_title ASC';
}

/** On `post_limits` at priority 30: `LIMIT 0, 10`. */
function compat_fn_sql_limits($limits)
{
    return 'LIMIT 0, 10';
}

/** On `the_posts`: answers the posts keyed from 5 (a list no longer). */
function compat_fn_the_posts_keyed($posts)
{
    return is_array($posts) ? array_combine(array_map(static fn ($i) => $i + 5, array_keys($posts)), $posts) : $posts;
}

/** On `random_rewrite_rules`: answers no rules. */
function compat_fn_no_random_rules($rules)
{
    return [];
}

/** On `wp`: records that it fired and whether `template_redirect` has. */
function compat_fn_on_wp($wp)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp', 'template_redirect' => did_action('template_redirect')];
}

/** On `template_redirect` at priority 50: replaces `$wp_query` with a new query of the home page. */
function compat_fn_replace_query()
{
    $GLOBALS['wp_query'] = new WP_Query(['p' => 1]);
}

/** On `template_redirect` at priority 50: query_posts() for post 1, then wp_reset_query(). */
function compat_fn_query_posts_and_reset()
{
    query_posts(['p' => 1]);
    wp_reset_query();
}

/** On `template_redirect` at priority 50: query_posts() for post 1, left in place. */
function compat_fn_query_posts_only()
{
    query_posts(['p' => 1]);
}

/** On `get_pages`: answers the pages reversed. */
function compat_fn_get_pages_reverse($pages)
{
    return is_array($pages) ? array_reverse($pages) : $pages;
}

/** On `get_pages_query_args`: limits the query to page 30. */
function compat_fn_get_pages_query_args($query_args, $parsed_args)
{
    $query_args['post__in'] = [30];
    return $query_args;
}

/** On `get_pages`, `get_pages_query_args` and `wp_get_recent_posts`: records the hook and its arguments. */
function compat_fn_record(...$args)
{
    $GLOBALS['compat_hooks'][] = ['hook' => current_filter(), 'args' => compat_base_plain($args)];
    return $args[0] ?? null;
}

/** On `pre_get_posts` in getPages: records the query's vars (get_pages() runs a WP_Query). */
function compat_fn_record_query($q)
{
    $GLOBALS['compat_hooks'][] = ['hook' => current_filter(), 'query_vars' => compat_query_vars_diff($q->query_vars)];
}

/**
 * A new query (`new WP_Query( $args )`, or `new WP_Query()` for null) and calls on it, as compat_base_call() runs
 *  them: answers each call's answer (or what it threw), then the true flags.
 *
 * @return array<string, mixed>
 */
function compat_fn_query_calls($args, array $calls): array
{
    $kept = SpeedySpecCompat::$vars['q'] ?? null;
    $q = null === $args ? new WP_Query() : new WP_Query(compat_base_value($args));
    SpeedySpecCompat::$vars['q'] = $q;
    $answers = [];
    foreach ($calls as $call)
    {
        $attempt = compat_attempt_raw(static fn () => compat_base_call((string) $call[0], compat_base_value(array_slice($call, 1))));
        $answers[] = array_key_exists('returned', $attempt) ? compat_base_plain($attempt['returned']) : $attempt;
    }
    $cursor = compat_base_cursor($q);
    SpeedySpecCompat::$vars['q'] = $kept;
    return ['answers' => $answers, 'cursor' => $cursor];
}

/**
 * Requests the location the last captured redirect went to (randomContentRedirect.php's second go_to()), and answers
 *  the `s` query var and the main query's `query`.
 *
 * @return array<string, mixed>
 */
function compat_fn_follow_redirect(): array
{
    $location = $GLOBALS['compat_last_redirect']['location'] ?? null;
    if (!is_string($location))
    {
        return ['location' => null];
    }
    compat_base_go_to($location, ['template_redirect' => false]);
    return [
        'location' => $location,
        's' => compat_plain(get_query_var('s')),
        'query' => compat_base_plain($GLOBALS['wp_the_query']->query),
    ];
}

/** On `request`: adds `random` to the query vars (randomContentRedirect.php's filter). */
function compat_fn_request_random($query_vars)
{
    $query_vars['random'] = '1';
    return $query_vars;
}

/** On `random_rewrite_rules`: makes the home page a random-content request (`$` => `index.php?random=1`). */
function compat_fn_random_home_rule($rules)
{
    $rules['$'] = 'index.php?random=1';
    return $rules;
}

/** On `posts_where`: for the main query, no post is eligible (`AND 1 = 0`). */
function compat_fn_where_main_none($where, $query)
{
    return $query->is_main_query() ? "{$where} AND 1 = 0" : $where;
}

/** On `posts_where`: the password clause twice, so the pool's removal (applied only when it occurs once) is skipped. */
function compat_fn_where_double_password($where)
{
    global $wpdb;
    return $where . " AND {$wpdb->posts}.post_password = ''";
}

/** Sets `$GLOBALS['post']` to the post, as a plugin might. */
function compat_fn_set_global_post($id)
{
    $GLOBALS['post'] = get_post($id);
    return compat_base_plain($GLOBALS['post']);
}

/** On `pre_get_posts`: a random-content query's post type becomes `wptests_book`. */
function compat_fn_pre_get_posts_book($q)
{
    if (wp_is_random_content_query($q))
    {
        $q->set('post_type', 'wptests_book');
    }
}

/** On `pre_get_posts`: a random-content query's post types become `post` and `page`. */
function compat_fn_pre_get_posts_post_and_page($q)
{
    if (wp_is_random_content_query($q))
    {
        $q->set('post_type', ['post', 'page']);
    }
}

/** On `pre_get_posts`: a random-content query leaves out the `arts` category. */
function compat_fn_pre_get_posts_not_arts($q)
{
    if (wp_is_random_content_query($q))
    {
        $q->set('category__not_in', [11]);
    }
}

/** On `pre_get_posts` at priority 30: a random-content query's sample is the `compat_sample_ids` option. */
function compat_fn_pre_get_posts_sample($q)
{
    if (wp_is_random_content_query($q))
    {
        $q->set('random_sample_ids', get_option('compat_sample_ids'));
    }
}

/** On `pre_get_posts`: the main query's var named by the `compat_theme_var` option (`[var, value]`) is set, as a theme would. */
function compat_fn_pre_get_posts_theme_var($q)
{
    if ($q->is_main_query())
    {
        [$var, $value] = get_option('compat_theme_var');
        $q->set($var, $value);
    }
}

/** On `query`: answers the highest post ID as 4000000000 (randomContentRedirect.php's set_highest_post_id()). */
function compat_fn_highest_post_id($query)
{
    return is_string($query) && str_contains($query, 'SELECT MAX(ID)') ? 'SELECT 4000000000' : $query;
}

/** On `post_link`: a permalink on another site. */
function compat_fn_post_link_elsewhere($link)
{
    return 'https://elsewhere.example/post/';
}

/** On a filter: answers `'yes'`. */
function compat_fn_yes($value)
{
    return 'yes';
}

/** On `wp_redirect` at priority 5: records whether `wp` has fired, and answers the location unchanged. */
function compat_fn_redirect_after_wp($location)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_redirect', 'after_wp' => did_action('wp')];
    return $location;
}

/** On `wp` or `template_redirect`: query_posts() for pages, replacing the current query. */
function compat_fn_query_posts_pages()
{
    query_posts(['post_type' => 'page']);
}

/** A secondary query with the `random` var: whether it is random, a random-content query, and its request. */
function compat_fn_secondary_random(): array
{
    $q = new WP_Query(['random' => '1']);
    return [
        'is_random' => $q->is_random(),
        'random_content_query' => wp_is_random_content_query($q),
        'request' => compat_plain($q->request),
        'sample' => compat_plain($q->get('random_sample_ids', false)),
    ];
}

/** Calls a method on `$wp_the_query`. */
function compat_fn_main_call($method, ...$args)
{
    return $GLOBALS['wp_the_query']->$method(...compat_base_value($args));
}

/** Sets a property of `$wp_the_query`. */
function compat_fn_main_set($name, $value)
{
    $GLOBALS['wp_the_query']->$name = $value;
    return null;
}

/** A new `WP` with the query vars given, and its handle_random() (randomContentRedirect.php's direct calls). */
function compat_fn_handle_random($query_vars)
{
    $wp = new WP();
    $wp->query_vars = $query_vars;
    return $wp->handle_random();
}

/** Whether WP::handle_random()'s six callbacks are still hooked. */
function compat_fn_random_callbacks(): array
{
    return [
        'pre_get_posts' => has_action('pre_get_posts', 'wp_random_content_pre_get_posts'),
        'posts_orderby' => has_filter('posts_orderby', 'wp_random_content_posts_orderby'),
        'post_limits' => has_filter('post_limits', 'wp_random_content_post_limits'),
        'posts_where' => has_filter('posts_where', 'wp_random_content_posts_where'),
        'posts_fields' => has_filter('posts_fields', 'wp_random_content_posts_fields'),
        'posts_pre_query' => has_filter('posts_pre_query', 'wp_random_content_posts_pre_query'),
    ];
}

/**
 * compat_change() inside a compat_fn() step, so the change's statements (a rewrite-rules flush among them) and hooks
 *  are reported with the step.
 *
 * @return mixed
 */
function compat_fn_change($op, ...$args)
{
    return compat_change($op, $args);
}
