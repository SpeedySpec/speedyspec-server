<?php

/**
 * PHP 8.5's `shuffle()` over the MT19937 state `mt_srand( $seed )` leaves (ext/standard/array.c's
 *  `php_array_data_shuffle()` drawing `php_mt_rand_range( 0, $n_left )` per position, ext/random's range rejecting
 *  the biased draws), as the random-content pool shuffles its post IDs (query.php L1667) under the replay's seeded
 *  `mt_srand( 20261201 )`: on seeded cases each of a seed, then two shuffles of lists of 0 to 1200 values in a row
 *  (the stream goes on between them), then an `mt_rand()`, an `mt_rand( 1, 7 )` and three `mt_rand( 0, 3000000000 )` after. Run once under the static
 *  PHP (`$P/bin/php tests/fixtures/shuffle.php`) to write shuffle.json, which is checked in; the Rust test
 *  (`shuffle_matches_php_cli` in tests/functions.rs) reads only the JSON.
 */

$cases = [];
mt_srand(20261201);
$plan = [];
for ($i = 0; $i < 520; $i++) {
    $seed = $i < 8 ? [20261201, 0, 1, -1, 2147483647, -2147483648, 4294967295, 12345][$i] : mt_rand();
    $sizes = [mt_rand(0, 3) === 0 ? mt_rand(0, 3) : mt_rand(0, 60), mt_rand(0, 9) === 0 ? mt_rand(900, 1200) : mt_rand(0, 60)];
    $plan[] = [$seed, $sizes];
}
foreach ($plan as [$seed, $sizes]) {
    mt_srand($seed);
    $case = ['seed' => $seed, 'shuffled' => []];
    foreach ($sizes as $n) {
        $values = $n ? range(1, $n) : [];
        shuffle($values);
        $case['shuffled'][] = $values;
    }
    // A wide range rejects about a third of its draws (ext/random's bias check), as a narrow one almost never does.
    $case['after'] = [mt_rand(), mt_rand(1, 7), mt_rand(0, 3000000000), mt_rand(0, 3000000000), mt_rand(0, 3000000000)];
    $cases[] = $case;
}

$json = json_encode(['php' => PHP_VERSION, 'cases' => $cases], JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
file_put_contents(__DIR__ . '/shuffle.json', $json . "\n");
