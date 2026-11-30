<?php

/**
 * PHP 8.5's answers for get_posts()'s paging LIMIT without an offset (class-wp-query.php L2832-L2835, 7.2-RC2):
 *  `'LIMIT ' . absint( ( $page - 1 ) * $query_vars['posts_per_page'] ) . ', ' . $query_vars['posts_per_page']`, on
 *  seeded cases. `posts_per_page` is any value a `posts_where` callback may leave in the vars: ints (overflowing
 *  ones included), floats, numeric, leading-numeric and non-numeric strings, booleans, null and arrays. Run once
 *  under the static PHP (`$P/bin/php tests/fixtures/paging.php`) to write paging.json, which is checked in; the Rust
 *  test (`paged_limits_match_php_cli` in tests/run.rs) reads only the JSON.
 *
 *  No `strict_types`: WordPress's files declare none. A throwable is recorded as {"error": class, "message": text}.
 */

/**
 * The value encoding the Rust tests decode (tests/support/parse.rs's arg()): null, bools, ints and strings as JSON's
 *  own, a float as {"float": x}, an array as {"array": [[key, value], ...]}.
 */
function fixture_encode($value)
{
    if (is_float($value)) {
        return ['float' => $value];
    }
    if (is_array($value)) {
        $pairs = [];
        foreach ($value as $k => $v) {
            $pairs[] = [$k, fixture_encode($v)];
        }
        return ['array' => $pairs];
    }
    return $value;
}

/** One of `$choices`, by the seeded generator. */
function fixture_pick(array $choices)
{
    return $choices[mt_rand(0, count($choices) - 1)];
}

// load.php, 7.2-RC2.
function absint( $maybeint ): int {
	if ( is_float( $maybeint ) ) {
		if ( ! is_finite( $maybeint ) ) {
			return 0;
		}

		if ( $maybeint <= (float) PHP_INT_MIN || $maybeint >= (float) PHP_INT_MAX ) {
			return PHP_INT_MAX;
		}
	}

	$maybeint = (int) $maybeint;

	if ( PHP_INT_MIN === $maybeint ) {
		return PHP_INT_MAX;
	}

	return abs( $maybeint );
}

/**
 * The LIMIT of page `$page`, as get_posts() builds it, with its own expression: PHP names the operands of an
 *  unsupported `*` in the order the engine runs them, which for a variable on the right (not a dimension read) is
 *  swapped (`string * int`), so the expression is WordPress's byte for byte.
 */
function paging_limits(int $page, array $query_vars): string
{
    $pgstrt = absint( ( $page - 1 ) * $query_vars['posts_per_page'] ) . ', ';
    return 'LIMIT ' . $pgstrt . $query_vars['posts_per_page'];
}

mt_srand(20261130);
$pages = [1, 2, 3, 5, 10, 1000, PHP_INT_MAX, PHP_INT_MAX - 1, 4611686018427387904];
$fixed = [0, 1, 2, 5, 10, -1, -5, PHP_INT_MAX, PHP_INT_MIN, 4611686018427387904, 2.5, -1.5, 0.0, 1e20, -1e20, 1e300,
    '5', ' 5', '5 ', "\t5\n", '5abc', ' 5abc', 'abc', '', ' ', '1e3', '1e', '0x1A', '-3', '+4', '2.5', '.5', '5.',
    '9223372036854775808', '-9223372036854775809', '1e400', true, false, null, [], [1], ['a' => 1]];
$cases = [];
for ($i = 0; $i < 600; $i++) {
    $page = $i < 100 ? fixture_pick([1, 2, 3]) : fixture_pick($pages);
    $ppp = mt_rand(0, 3) === 0 ? mt_rand(-50, 50) : fixture_pick($fixed);
    if (mt_rand(0, 5) === 0) {
        $ppp = (string) mt_rand(-100, 100) . fixture_pick(['', ' ', 'x', '.5', 'e2']);
    }
    $case = ['page' => $page, 'ppp' => fixture_encode($ppp)];
    try {
        $case['limits'] = @paging_limits($page, ['posts_per_page' => $ppp]);
    } catch (Throwable $e) {
        $case['error'] = get_class($e);
        $case['message'] = $e->getMessage();
    }
    $cases[] = $case;
}

$json = json_encode(
    ['php' => PHP_VERSION, 'seed' => 20261130, 'cases' => $cases],
    JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR
);
file_put_contents(__DIR__ . '/paging.json', $json . "\n");
