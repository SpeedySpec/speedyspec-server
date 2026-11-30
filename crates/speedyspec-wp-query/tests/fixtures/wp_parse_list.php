<?php

/**
 * PHP 8.5's answers for `wp_parse_list( $input_list )` (functions.php L5136, 7.2-RC2), as `get_pages()` reads
 *  `authors` and `sort_column` and `wp_parse_id_list()` its input: on seeded cases of ints (the extremes included),
 *  floats, bools, null, strings of names, ids, commas, spaces, tabs and newlines in runs (leading and trailing ones
 *  included), Stringable and plain objects (the `preg_split()` subject's TypeError), and arrays mixing scalars with
 *  nested arrays and objects (only the scalars kept, keys and all). Run once under the static PHP (`$P/bin/php
 *  tests/fixtures/wp_parse_list.php`) to write wp_parse_list.json, which is checked in; the Rust test
 *  (`wp_parse_list_matches_php_cli` in tests/functions.rs) reads only the JSON.
 *
 *  No `strict_types`: WordPress's files declare none. A throwable is recorded as {"error": class, "message": text}.
 */

/** A Stringable, as the Rust tests' `Compat_Stringable` double is. */
class Compat_Stringable
{
    public function __construct(public string $text)
    {
    }

    public function __toString(): string
    {
        return $this->text;
    }
}

/** RC2's body. */
function wp_parse_list($input_list): array
{
    if (is_int($input_list)) {
        $input_list = array((string) $input_list);
    } elseif (!is_array($input_list)) {
        $parsed_list = preg_split('/[\s,]+/', $input_list, -1, PREG_SPLIT_NO_EMPTY);
        return is_array($parsed_list) ? $parsed_list : array();
    }

    // Validate all entries of the list are scalar.
    $input_list = array_filter($input_list, 'is_scalar');

    return $input_list;
}

/** The value encoding of tests/support/parse.rs's arg(), as strval.php writes it. */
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
    if ($value instanceof Compat_Stringable) {
        return ['compat_stringable' => $value->text];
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

/** A text of names and ids joined by runs of separators. */
function fixture_text(): string
{
    $out = fixture_pick(['', ' ', ',', "\t", "\n "]);
    $n = mt_rand(0, 5);
    for ($i = 0; $i < $n; $i++) {
        $out .= fixture_pick(['author1', 'admin', '5', '0', '-3', 'post_title', ' post_date', 'menu_order', 'x y', 'é', '1.5']);
        $out .= fixture_pick([',', ', ', ' ', ",,", " \t,\n", "\r\n", '']);
    }
    return $out;
}

/** A value of any kind a plugin might pass. */
function fixture_value(int $depth)
{
    $kind = mt_rand(0, 9);
    if ($kind < 4) {
        return fixture_text();
    }
    if ($kind === 4 && $depth > 0) {
        $out = [];
        $n = mt_rand(0, 4);
        $map = mt_rand(0, 2) === 0;
        for ($i = 0; $i < $n; $i++) {
            $item = mt_rand(0, 3) ? fixture_pick([5, '5', 'admin', 1.5, true, false, null, '', ' a, b ']) : fixture_value($depth - 1);
            if ($map) {
                $out[fixture_pick(['a', 'b', 7, '9'])] = $item;
            } else {
                $out[] = $item;
            }
        }
        return $out;
    }
    if ($kind === 5) {
        return mt_rand(0, 1) ? new Compat_Stringable(fixture_text()) : new stdClass();
    }
    return fixture_pick([0, 5, -5, PHP_INT_MAX, PHP_INT_MIN, 1.5, -0.0, 1e20, true, false, null]);
}

mt_srand(20261201);
$cases = [];
for ($i = 0; $i < 600; $i++) {
    $x = fixture_value(2);
    $case = ['x' => fixture_encode($x)];
    try {
        $case['list'] = fixture_encode(@wp_parse_list($x));
    } catch (Throwable $e) {
        $case['error'] = get_class($e);
        $case['message'] = $e->getMessage();
    }
    $cases[] = $case;
}

$json = json_encode(
    ['php' => PHP_VERSION, 'seed' => 20261201, 'cases' => $cases],
    JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR
);
file_put_contents(__DIR__ . '/wp_parse_list.json', $json . "\n");
