<?php

/**
 * PHP 8.5's answers for the conditionals' argument match (class-wp-query.php L4610-L4643, 7.2-RC2, and its
 *  siblings): `$page = array_map( 'strval', (array) $page )`, then the strict `in_array()` of the queried object's
 *  `(string) $page_obj->ID`, `post_title` and `post_name`, then, for each value whose `strpos( $pagepath, '/' )` is
 *  truthy, a `get_page_by_path()` that finds the queried object; an empty argument is `true` before any of it. On seeded cases of every kind of argument a theme
 *  may pass: ints (big ones included), floats (fractions, exponents, negative zero), numeric and padded strings,
 *  paths, booleans, null, lists and maps mixing them, nested arrays (strval() gives 'Array' and warns), stdClass
 *  objects (strval() throws; the cast reads their properties) and Stringable ones. Run once under the static PHP
 *  (`$P/bin/php tests/fixtures/strval.php`) to write strval.json, which is checked in; the Rust test
 *  (`strval_in_array_matches_php_cli` in tests/cursor.rs) reads only the JSON.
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

/**
 * The value encoding the Rust tests decode (tests/support/parse.rs's arg()): null, bools, ints and strings as JSON's
 *  own, a float as {"float": x}, an array as {"array": [[key, value], ...]}, a stdClass as {"compat_object": fields},
 *  a Compat_Stringable as {"compat_stringable": text}.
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

/** A scalar, string or object a theme might pass, by the seeded generator. */
function fixture_scalar()
{
    return fixture_pick([
        5, -5, 0, 1, 50, PHP_INT_MAX, PHP_INT_MIN, 5.0, 5.5, -0.0, 0.0, 1e20, 1.0E+25, 0.1 + 0.2, 1e-7, 2.5e-5,
        123456789012345680.0, -5.0, '5', '05', ' 5', '5 ', '5.0', 'About Us', 'about', 'About', 'about ', 'parent/about',
        '/about', 'about/', 'a/b/c', '', '0', '1', 'Array', true, false, null,
        new Compat_Stringable('about'), new Compat_Stringable('5'), new Compat_Stringable('x/y'),
    ]);
}

/** A value of any kind, nested at most `$depth` arrays deep. */
function fixture_value(int $depth)
{
    $kind = mt_rand(0, 9);
    if ($depth > 0 && $kind < 4) {
        $out = [];
        $n = mt_rand(0, 4);
        $map = mt_rand(0, 2) === 0;
        for ($i = 0; $i < $n; $i++) {
            $item = fixture_value($depth - 1);
            if ($map) {
                $out[fixture_pick(['a', 'ID', '5', 'x', 'post_name', 7])] = $item;
            } else {
                $out[] = $item;
            }
        }
        return $out;
    }
    if ($kind === 4) {
        $object = new stdClass();
        if (mt_rand(0, 1)) {
            $object->ID = fixture_scalar();
        }
        if (mt_rand(0, 1)) {
            $object->name = fixture_pick(['about', 'About Us', 5]);
        }
        return $object;
    }
    return fixture_scalar();
}

mt_srand(20261201);
$cases = [];
for ($i = 0; $i < 600; $i++) {
    $x = fixture_value(2);
    $case = ['x' => fixture_encode($x)];
    try {
        $m = @array_map('strval', (array) $x);
        $case['mapped'] = fixture_encode($m);
        $identity = in_array((string) 5, $m, true) || in_array('About Us', $m, true) || in_array('about', $m, true);
        $paths = false;
        foreach ($m as $path) {
            if (strpos($path, '/')) {
                $paths = true;
            }
        }
        // is_page() answers true for an empty argument before it looks at anything (L4615).
        $case['in_array'] = $identity;
        $case['is_page'] = empty($x) || $identity;
        $case['with_paths'] = empty($x) || $identity || $paths;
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
file_put_contents(__DIR__ . '/strval.json', $json . "\n");
