<?php

/**
 * PHP 8.5's answers for `_wp_random_content_sample_clause( array $post_ids )` (query.php L1485, 7.2-RC2):
 *  `"{$wpdb->posts}.ID IN (" . implode( ',', array_map( 'intval', $post_ids ) ) . ')'`, on seeded lists of the odd
 *  ids a plugin may set on `random_sample_ids`: ints (the extremes included), floats (fractions, exponents, negative
 *  zero, ones past the int range, NAN and INF), numeric, padded, hexadecimal, exponent and leading-number strings,
 *  booleans, null, nested arrays and stdClass objects (`intval()` of one is 1, and PHP warns). A value that is not an
 *  array is the typed parameter's TypeError. Run once under the static PHP (`$P/bin/php
 *  tests/fixtures/sample_clause.php`) to write sample_clause.json, which is checked in; the Rust test
 *  (`sample_clause_bytes` in tests/functions.rs) reads only the JSON.
 *
 *  No `strict_types`: WordPress's files declare none. A throwable is recorded as {"error": class, "message": text}.
 */

/** RC2's body, `$wpdb->posts` being `wp_posts`. */
function _wp_random_content_sample_clause(array $post_ids): string
{
    return "wp_posts.ID IN (" . implode(',', array_map('intval', $post_ids)) . ')';
}

/** The value encoding of tests/support/parse.rs's arg(), as strval.php writes it. */
function fixture_encode($value)
{
    if (is_float($value)) {
        if (is_nan($value)) {
            return ['float' => 'NAN'];
        }
        if (is_infinite($value)) {
            return ['float' => $value > 0 ? 'INF' : '-INF'];
        }
        return ['float' => $value];
    }
    if (is_array($value)) {
        $pairs = [];
        foreach ($value as $k => $v) {
            $pairs[] = [$k, fixture_encode($v)];
        }
        return ['array' => $pairs];
    }
    if ($value instanceof stdClass) {
        return ['compat_object' => fixture_encode(get_object_vars($value))];
    }
    return $value;
}

/** One of `$choices`, by the seeded generator. */
function fixture_pick(array $choices)
{
    return $choices[mt_rand(0, count($choices) - 1)];
}

/** An id a plugin might set. */
function fixture_id()
{
    $kind = mt_rand(0, 9);
    if ($kind < 3) {
        return mt_rand(-5, 5000000);
    }
    if ($kind === 3) {
        return [] === ($a = fixture_pick([[], [1], [0, 0], ['x' => 2]])) ? [] : $a;
    }
    if ($kind === 4) {
        $o = new stdClass();
        if (mt_rand(0, 1)) {
            $o->ID = 5;
        }
        return $o;
    }
    return fixture_pick([
        0, 1, -1, 7, PHP_INT_MAX, PHP_INT_MIN, 5.0, 5.9, -5.9, -0.0, 0.5, 1e3, 1e20, -1e20, 9.2233720368547758E+18,
        1.8446744073709552E+19, NAN, INF, -INF, '3', '03', ' 4', '4 ', '5abc', 'abc', '', '0', '-0', '1e3', '1.9',
        '0x1A', '0b11', '+7', '9223372036854775808', '-9223372036854775809', true, false, null,
    ]);
}

mt_srand(20261201);
$cases = [];
for ($i = 0; $i < 600; $i++) {
    if ($i % 50 === 49) {
        $ids = fixture_pick([null, 5, '1,2', 1.5, true, false, '', new stdClass()]);
    } else {
        $ids = [];
        $n = mt_rand(0, 6);
        $map = mt_rand(0, 3) === 0;
        for ($j = 0; $j < $n; $j++) {
            if ($map) {
                $ids[fixture_pick(['a', 'b', 9, '7'])] = fixture_id();
            } else {
                $ids[] = fixture_id();
            }
        }
    }
    $case = ['ids' => fixture_encode($ids)];
    try {
        $case['clause'] = @_wp_random_content_sample_clause($ids);
    } catch (Throwable $e) {
        $case['error'] = get_class($e);
        // The message without the call site PHP appends to a user function's TypeError.
        $case['message'] = preg_replace('/, called in .*$/s', '', $e->getMessage());
    }
    $cases[] = $case;
}

$json = json_encode(
    ['php' => PHP_VERSION, 'seed' => 20261201, 'cases' => $cases],
    JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR
);
file_put_contents(__DIR__ . '/sample_clause.json', $json . "\n");
