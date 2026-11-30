<?php

/**
 * PHP 8.5's ksort() (SORT_REGULAR) of seeded arrays with mixed keys: ints, numeric strings that stay strings
 *  ("05", "1.5", " 7", "1e1", "-0", and the ones beyond the int range, "9223372036854775808"), leading-numeric
 *  strings ("5abc", "12 "), '' and plain words. Run once under
 *  the static PHP (`$P/bin/php tests/fixtures/ksort.php`) to write ksort.json, which is checked in; the Rust test
 *  (`ksort_matches_php_cli` in tests/run.rs) reads only the JSON.
 *
 *  No `strict_types`: WordPress's files declare none, so the builtins coerce as they do there.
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

mt_srand(20261130);

$keys = [
    0, 1, 2, 5, 9, 10, 11, 42, 100, -1, -5, -100, PHP_INT_MAX, PHP_INT_MIN,
    '05', '007', '1.5', '-0', '0.0', ' 7', '7 ', '1e1', '1e3', '0x1A', '+3', '-2.5', '9.0', '10.0', '9', '10',
    // Numeric strings beyond the int range stay string keys: zendi_smart_strcmp()'s overflow branch, and an int
    // against one compares as floats.
    '9223372036854775808', '-9223372036854775809', '18446744073709551616', '9223372036854775808.0', '1e1000',
    '-1e1000',
    '5abc', '12 apples', '3x', '1e', '-', '.', '',
    'a', 'b', 'abc', 'B', 'z', 'post_type', 'orderby', 'post__in', 'Post', '_x', "\xc3\xa9",
];

$cases = [];
for ($i = 0; $i < 600; $i++) {
    $size = mt_rand(0, 40);
    $array = [];
    for ($j = 0; $j < $size; $j++) {
        $array[fixture_pick($keys)] = $j;
    }
    $input = fixture_encode($array);
    ksort($array);
    $cases[] = ['input' => $input, 'sorted' => array_keys($array)];
}

fixture_write('ksort', $cases);
