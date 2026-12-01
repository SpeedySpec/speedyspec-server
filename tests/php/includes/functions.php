<?php

declare(strict_types=1);

/**
 * WordPress's test helpers that `WP_UnitTestCase::go_to()` and the query tests call, copied from WordPress 7.2-RC2's
 *  tests/phpunit/includes (GPL-2.0 or later).
 */

/**
 * Clears the query var globals, so they do not pollute `WP` and `WP_Query`, and adds the query vars of the public
 *  taxonomies and viewable post types, as WordPress's tests/phpunit/includes/utils.php `_cleanup_query_vars()` does
 *  (7.2-RC2, L596-617).
 */
function _cleanup_query_vars()
{
    // Clean out globals to stop them polluting wp and wp_query.
    foreach ($GLOBALS['wp']->public_query_vars as $v)
    {
        unset($GLOBALS[$v]);
    }

    foreach ($GLOBALS['wp']->private_query_vars as $v)
    {
        unset($GLOBALS[$v]);
    }

    foreach (get_taxonomies(array(), 'objects') as $t)
    {
        if ($t->publicly_queryable && !empty($t->query_var))
        {
            $GLOBALS['wp']->add_query_var($t->query_var);
        }
    }

    foreach (get_post_types(array(), 'objects') as $t)
    {
        if (is_post_type_viewable($t) && !empty($t->query_var))
        {
            $GLOBALS['wp']->add_query_var($t->query_var);
        }
    }
}

/**
 * Deletes every post, attachments through `wp_delete_attachment()`, as WordPress's tests/phpunit/includes/functions.php
 *  `_delete_all_posts()` does.
 */
function _delete_all_posts()
{
    global $wpdb;

    $all_posts = $wpdb->get_results("SELECT ID, post_type from {$wpdb->posts}", ARRAY_A);
    if (!$all_posts)
    {
        return;
    }

    foreach ($all_posts as $data)
    {
        if ('attachment' === $data['post_type'])
        {
            wp_delete_attachment($data['ID'], true);
        }
        else
        {
            wp_delete_post($data['ID'], true);
        }
    }
}

/**
 * Strips leading and trailing whitespace from each line, and drops empty lines, as WordPress's
 *  tests/phpunit/includes/utils.php `strip_ws()` does.
 */
function strip_ws($txt)
{
    $lines = explode("\n", $txt);
    $result = array();
    foreach ($lines as $line)
    {
        if (trim($line))
        {
            $result[] = trim($line);
        }
    }

    return trim(implode("\n", $result));
}

/**
 * Calls a function and returns what it echoed, as WordPress's tests/phpunit/includes/utils.php `get_echo()` does.
 */
function get_echo(callable $callback, array $args = array()): string
{
    ob_start();
    call_user_func_array($callback, $args);
    return (string) ob_get_clean();
}

/**
 * The exception a test throws to end a request early, as WordPress's tests/phpunit/includes/exceptions.php has it
 *  (`PHPUnit_Framework_Exception` is its alias of `PHPUnit\Framework\Exception`).
 */
class WP_Tests_Exception extends PHPUnit\Framework\Exception
{
}
