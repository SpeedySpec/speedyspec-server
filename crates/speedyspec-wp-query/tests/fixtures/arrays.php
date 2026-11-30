<?php

/**
 * PHP 8.5's answers for the array builtins get_posts() needs, on seeded cases: array_diff() and array_intersect()
 *  (string comparison), array_splice() (re-keying), strict in_array() and array_search(), WordPress 7.2-RC2's
 *  wp_parse_id_list() (with wp_parse_list() and absint(), copied verbatim below), phase 2's
 *  `sort( array_map( 'absint', array_unique( (array) $v ) ) )` and `array_map( 'absint', $v )`, wp_slash(), and
 *  `(int) ceil( $found / $per_page )`. Run once under the static PHP (`$P/bin/php tests/fixtures/arrays.php`) to
 *  write arrays.json, which is checked in; the Rust test (`array_builtins_match_php_cli` in tests/run.rs) reads only
 *  the JSON.
 *
 *  No `strict_types`: WordPress's files declare none, so the builtins coerce as they do there. A throwable is
 *  recorded as {"error": class, "message": text}.
 */
/**
 * The value encoding the Rust tests decode (tests/support/parse.rs's arg()): null, bools, ints and strings as JSON's
 *  own (a string that is not UTF-8 as {"bytes": base64}), a float as {"float": x}, an array as
 *  {"array": [[key, value], ...]} with an int key as a JSON number.
 */
function fixture_encode($value)
{
    if (is_float($value)) {
        return ['float' => $value];
    }
    if (is_string($value)) {
        return mb_check_encoding($value, 'UTF-8') ? $value : ['bytes' => base64_encode($value)];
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

/** Writes `$cases` as `<name>.json` beside this file. */
function fixture_write(string $name, array $cases): void
{
    $json = json_encode(
        ['php' => PHP_VERSION, 'seed' => 20261130, 'cases' => $cases],
        JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR
    );
    file_put_contents(__DIR__ . "/$name.json", $json . "\n");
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

// functions.php, 7.2-RC2.
function wp_parse_list( $input_list ): array {
	if ( is_int( $input_list ) ) {
		$input_list = array( (string) $input_list );
	} elseif ( ! is_array( $input_list ) ) {
		$parsed_list = preg_split( '/[\s,]+/', $input_list, -1, PREG_SPLIT_NO_EMPTY );
		return is_array( $parsed_list ) ? $parsed_list : array();
	}

	// Validate all entries of the list are scalar.
	$input_list = array_filter( $input_list, 'is_scalar' );

	return $input_list;
}

// functions.php, 7.2-RC2.
function wp_parse_id_list( $input_list ): array {
	$input_list = wp_parse_list( $input_list );

	return array_unique( array_map( 'absint', $input_list ) );
}

// formatting.php, 7.2-RC2.
function wp_slash( $value ) {
	if ( is_array( $value ) ) {
		return array_map( 'wp_slash', $value );
	}

	if ( is_string( $value ) ) {
		return addslashes( $value );
	}

	return $value;
}

/** `$run()`'s answer, or the throwable it raised. */
function fixture_attempt(callable $run)
{
    try {
        return ['result' => fixture_encode($run())];
    } catch (Throwable $e) {
        return ['error' => get_class($e), 'message' => $e->getMessage()];
    }
}

// Engine warnings ('Array to string conversion') and deprecations change no answer here.
error_reporting(E_ALL & ~E_WARNING & ~E_DEPRECATED);

mt_srand(20261130);

$scalars = [
    0, 1, 2, 3, 5, 7, 10, -1, -3, 12, PHP_INT_MAX, PHP_INT_MIN,
    0.0, 1.0, 1.5, -2.5, 3.0, 1e20, -0.0,
    '0', '1', '2', '3', '5', '01', '1.0', '1.5', ' 3', '3 ', '-1', '1e1', '7abc', 'abc', '', 'post', 'Post',
    "it's", 'a"b', 'back\\slash', "nul\0byte",
    true, false, null,
];
$keys = [0, 1, 2, 3, 5, 9, -1, 'a', 'b', 'post_type', 'x1', '01', ''];

/** A seeded value: mostly a scalar, sometimes a short array of them. */
function fixture_value(array $scalars, int $depth = 0)
{
    if ($depth < 2 && 0 === mt_rand(0, 7)) {
        return fixture_list($scalars, mt_rand(0, 3), $depth + 1);
    }
    return fixture_pick($scalars);
}

/** A seeded list of `$size` values. */
function fixture_list(array $scalars, int $size, int $depth = 0): array
{
    $list = [];
    for ($i = 0; $i < $size; $i++) {
        $list[] = fixture_value($scalars, $depth);
    }
    return $list;
}

/** A seeded array with mixed keys. */
function fixture_keyed(array $scalars, array $keys, int $size): array
{
    $array = [];
    for ($i = 0; $i < $size; $i++) {
        if (0 === mt_rand(0, 2)) {
            $array[] = fixture_pick($scalars);
        } else {
            $array[fixture_pick($keys)] = fixture_pick($scalars);
        }
    }
    return $array;
}

$id_inputs = [
    '1,2,3', ' 4  5,,6 ', "7\t8\n9", 'a,b', '-3,3', '1.9, 2.1', '', ',', '0', '10,010,10', '1e3', '12abc,13',
];

$cases = [];
for ($i = 0; $i < 600; $i++) {
    $a = fixture_keyed($scalars, $keys, mt_rand(0, 8));
    $b = fixture_list($scalars, mt_rand(0, 6));
    $needle = fixture_value($scalars);
    $cases[] = ['fn' => 'array_diff', 'args' => [fixture_encode($a), fixture_encode($b)],
        'answer' => fixture_attempt(static fn () => array_diff($a, $b))];
    $cases[] = ['fn' => 'array_intersect', 'args' => [fixture_encode($a), fixture_encode($b)],
        'answer' => fixture_attempt(static fn () => array_intersect($a, $b))];
    $haystack = 0 === mt_rand(0, 1) ? $a : array_merge($b, [$needle]);
    $cases[] = ['fn' => 'in_array_strict', 'args' => [fixture_encode($needle), fixture_encode($haystack)],
        'answer' => fixture_attempt(static fn () => in_array($needle, $haystack, true))];
    $cases[] = ['fn' => 'array_search_strict', 'args' => [fixture_encode($needle), fixture_encode($haystack)],
        'answer' => fixture_attempt(static fn () => array_search($needle, $haystack, true))];

    $splice = $a;
    $offset = mt_rand(-10, 10);
    $length = fixture_pick([null, 0, 1, 2, 5, -1, -3, 20]);
    $replacement = fixture_pick([null, [], [fixture_pick($scalars)], fixture_list($scalars, 2)]);
    $cases[] = ['fn' => 'array_splice', 'args' => [fixture_encode($a), $offset, $length, fixture_encode($replacement)],
        'answer' => fixture_attempt(static function () use (&$splice, $offset, $length, $replacement) {
            $removed = null === $replacement
                ? array_splice($splice, $offset, $length)
                : array_splice($splice, $offset, $length, $replacement);
            return [$splice, $removed];
        })];

    $ids = match (mt_rand(0, 3)) {
        0 => fixture_pick($id_inputs),
        1 => fixture_pick($scalars),
        default => fixture_keyed($scalars, $keys, mt_rand(0, 6)),
    };
    if (is_array($ids) && 0 === mt_rand(0, 3)) {
        $ids[] = [1, 2];
    }
    $cases[] = ['fn' => 'wp_parse_id_list', 'args' => [fixture_encode($ids)],
        'answer' => fixture_attempt(static fn () => wp_parse_id_list($ids))];
    $cases[] = ['fn' => 'sorted_unique_absints', 'args' => [fixture_encode($ids)],
        'answer' => fixture_attempt(static function () use ($ids) {
            $list = array_map('absint', array_unique((array) $ids));
            sort($list);
            return $list;
        })];
    $cases[] = ['fn' => 'absint_map', 'args' => [fixture_encode($ids)],
        'answer' => fixture_attempt(static fn () => array_map('absint', $ids))];

    $slash = 0 === mt_rand(0, 1) ? fixture_value($scalars) : fixture_keyed($scalars, $keys, mt_rand(0, 5));
    if (is_array($slash) && 0 === mt_rand(0, 2)) {
        $slash['nested'] = fixture_keyed($scalars, $keys, 2);
    }
    $cases[] = ['fn' => 'wp_slash', 'args' => [fixture_encode($slash)],
        'answer' => fixture_attempt(static fn () => wp_slash($slash))];

    $found = fixture_pick([0, 1, 4, 5, 6, 17, 100, 3, PHP_INT_MAX, -7]);
    $per_page = fixture_pick([1, 2, 3, 4, 5, 7, -1, -3, 0, PHP_INT_MAX, PHP_INT_MIN, 10]);
    $cases[] = ['fn' => 'ceil_div', 'args' => [$found, $per_page],
        'answer' => fixture_attempt(static fn () => max(0, (int) ceil($found / $per_page)))];
}

fixture_write('arrays', $cases);
