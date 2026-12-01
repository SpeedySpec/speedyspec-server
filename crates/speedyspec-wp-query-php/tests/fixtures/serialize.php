<?php

/**
 * PHP 8.5's serialize() of seeded plain values (null, bools, ints, strings and arrays of them, nested), the values
 *  PhpObjectValues::serialize() makes in Rust for query_vars_hash. Each array is built by assigning its entries in
 *  order (`$a[ $k ] = $v`), as PHP builds one from the Rust value: numeric-string keys become ints ("5" is 5, "-5"
 *  is -5; "05", "-0", "+5", " 5", "1e3" and the ones beyond the int range stay strings), and a key given twice keeps
 *  its first place and its last value. Strings include bytes >= 0x80, valid UTF-8 or not.
 *
 *  Run once under the static PHP (`$P/bin/php tests/fixtures/serialize.php`) to write serialize.json, which is
 *  checked in; the Rust test (tests/serialize.rs) reads only the JSON.
 *
 *  The encoding (tests/serialize.rs decodes it): null, bools and ints as JSON's own; a string as {"hex": "..."}; an
 *  array as {"array": [[key, value], ...]}, its entries as given, before PHP built the array, with an int key as a
 *  JSON number and a string key as {"hex": "..."}. Each case's `serialized` is {"hex": "..."}.
 */

/** One of `$choices`, by the seeded generator. */
function fixture_pick(array $choices)
{
    return $choices[mt_rand(0, count($choices) - 1)];
}

/** A string or int as the fixture encodes it. */
function fixture_scalar($value)
{
    return is_string($value) ? ['hex' => bin2hex($value)] : $value;
}

/** Random bytes, each >= 0x80. */
function fixture_high_bytes(): string
{
    $out = '';
    for ($i = mt_rand(1, 6); $i > 0; $i--) {
        $out .= chr(mt_rand(0x80, 0xff));
    }
    return $out;
}

const FIXTURE_KEYS = [
    0, 1, 2, 5, 9, 10, 42, -1, -5, -100, PHP_INT_MAX, PHP_INT_MIN,
    '0', '1', '5', '10', '42', '-1', '-5', '9223372036854775807', '-9223372036854775808',
    '05', '007', '00', '-0', '+5', ' 5', '5 ', '1e3', '1.5', '0x1A', '-05',
    '9223372036854775808', '-9223372036854775809', '18446744073709551616',
    '', 'a', 'p', 'post_type', 'orderby', "\xc3\xa9", "\xff", "\x80\x81", "caf\xc3\xa9", "5\x80",
];

const FIXTURE_STRINGS = [
    '', '0', '1', '5', '-5', '05', '-0', '007', '+5', '1e3', '1.5', ' 5', 'abc', 'post', 'publish', 'DESC',
    '9223372036854775808', '-9223372036854775809', "\xc3\xa9t\xc3\xa9", "\xe2\x82\xac", "\xff\xfe", "a\x00b", '"',
    ';', '}', 's:1:"a";',
];

/**
 * A seeded plain value at `$depth`, as [the fixture's encoding of it as given, the PHP value].
 *
 * @return array{0: mixed, 1: mixed}
 */
function fixture_value(int $depth): array
{
    $kind = mt_rand(0, $depth < 3 ? 9 : 6);
    switch ($kind) {
        case 0:
            return [null, null];
        case 1:
            $b = (bool) mt_rand(0, 1);
            return [$b, $b];
        case 2:
            $i = fixture_pick([0, 1, -1, 5, 42, -42, 1000000, PHP_INT_MAX, PHP_INT_MIN, mt_rand(-99999, 99999)]);
            return [$i, $i];
        case 3:
        case 4:
            $s = fixture_pick(FIXTURE_STRINGS);
            return [fixture_scalar($s), $s];
        case 5:
            $s = fixture_high_bytes();
            return [fixture_scalar($s), $s];
        case 6:
            $s = fixture_pick(FIXTURE_STRINGS) . fixture_high_bytes() . fixture_pick(FIXTURE_STRINGS);
            return [fixture_scalar($s), $s];
        default:
            $given = [];
            $array = [];
            for ($n = mt_rand(0, 6); $n > 0; $n--) {
                $k = mt_rand(0, 3) ? fixture_pick(FIXTURE_KEYS) : fixture_high_bytes();
                [$encoded, $v] = fixture_value($depth + 1);
                $given[] = [fixture_scalar($k), $encoded];
                $array[$k] = $v;
            }
            return [['array' => $given], $array];
    }
}

mt_srand(20261201);

$cases = [];
for ($i = 0; $i < 600; $i++) {
    // Most cases are arrays, as query_vars are.
    [$given, $value] = $i % 5 ? fixture_value(0) : fixture_value(3);
    while ($i % 5 && !is_array($value)) {
        [$given, $value] = fixture_value(0);
    }
    $cases[] = ['value' => $given, 'serialized' => ['hex' => bin2hex(serialize($value))]];
}

$json = json_encode(
    ['php' => PHP_VERSION, 'seed' => 20261201, 'cases' => $cases],
    JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR
);
file_put_contents(__DIR__ . '/serialize.json', $json . "\n");
