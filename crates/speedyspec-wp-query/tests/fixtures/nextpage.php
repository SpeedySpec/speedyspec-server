<?php

/**
 * PHP 8.5's answers for generate_postdata()'s `$pages` (class-wp-query.php L4995-L5012, 7.2-RC2): the content's
 *  newline forms of `<!--nextpage-->` folded, the nextpage block delimiters removed, a leading `<!--nextpage-->`
 *  dropped with `substr( $content, 15 )`, then `explode()`; or `array( $content )` where it holds no
 *  `<!--nextpage-->`. On seeded contents built from the fragments that rule turns on (the separator, its newline and
 *  block forms, broken separators, text and line breaks). Run once under the static PHP
 *  (`$P/bin/php tests/fixtures/nextpage.php`) to write nextpage.json, which is checked in; the Rust test
 *  (`nextpage_split_matches_php_cli` in tests/cursor.rs) reads only the JSON.
 */

/** One of `$choices`, by the seeded generator. */
function fixture_pick(array $choices)
{
    return $choices[mt_rand(0, count($choices) - 1)];
}

/** generate_postdata()'s split of `$content`, its own statements. */
function nextpage_pages(string $content): array
{
    if ( str_contains( $content, '<!--nextpage-->' ) ) {
        $content = str_replace( "\n<!--nextpage-->\n", '<!--nextpage-->', $content );
        $content = str_replace( "\n<!--nextpage-->", '<!--nextpage-->', $content );
        $content = str_replace( "<!--nextpage-->\n", '<!--nextpage-->', $content );

        // Remove the nextpage block delimiters, to avoid invalid block structures in the split content.
        $content = str_replace( '<!-- wp:nextpage -->', '', $content );
        $content = str_replace( '<!-- /wp:nextpage -->', '', $content );

        // Ignore nextpage at the beginning of the content.
        if ( str_starts_with( $content, '<!--nextpage-->' ) ) {
            $content = substr( $content, 15 );
        }

        $pages = explode( '<!--nextpage-->', $content );
    } else {
        $pages = array( $content );
    }
    return $pages;
}

mt_srand(20261201);
$fragments = ['<!--nextpage-->', '<!--nextpage-->', "\n", "\n\n", '<!-- wp:nextpage -->', '<!-- /wp:nextpage -->',
    "\n<!--nextpage-->\n", '<!--nextpage', '-->', '<!--', 'nextpage-->', ' ', 'Page', 'A', "\r\n", '<!-- nextpage -->',
    '<!--NEXTPAGE-->', '<p>B</p>', "\t"];
$cases = [];
for ($i = 0; $i < 600; $i++) {
    $content = '';
    $n = mt_rand(0, 8);
    for ($j = 0; $j < $n; $j++) {
        $content .= fixture_pick($fragments);
    }
    $cases[] = ['content' => $content, 'pages' => nextpage_pages($content)];
}

$json = json_encode(
    ['php' => PHP_VERSION, 'seed' => 20261201, 'cases' => $cases],
    JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR
);
file_put_contents(__DIR__ . '/nextpage.json', $json . "\n");
