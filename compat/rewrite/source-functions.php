<?php

/**
 * Helpers that load a WordPress file's source changed or in part, for compat/rewrite/setup.php's port side and for
 *  tests/php/query-bootstrap.php: `class-wp.php` with `class-wp.patch` applied, and single functions out of
 *  `rewrite.php` and `query.php`.
 *
 *  There is no `declare(strict_types=1)`, as in setup.php.
 */

/**
 * Extracts one top-level function's source from a WordPress file.
 *
 * @return string
 *   The function's declaration.
 */
function speedyspec_compat_function(string $file, string $name)
{
    $source = file_get_contents($file);
    $start = strpos($source, "function $name(");
    if (false === $start)
    {
        throw new RuntimeException("$file declares no $name()");
    }
    $end = strpos($source, "\n}\n", $start);
    return substr($source, $start, $end - $start + 3);
}

/**
 * Applies a one-hunk unified diff to a file's source.
 *
 * @return string
 *   The patched source.
 */
function speedyspec_compat_patched(string $file, string $patch)
{
    $source = file_get_contents($file);
    $old = array();
    $new = array();
    foreach (explode("\n", file_get_contents($patch)) as $line)
    {
        if (str_starts_with($line, '---') || str_starts_with($line, '+++') || str_starts_with($line, '@@') || '' === $line)
        {
            continue;
        }
        $text = substr($line, 1);
        if ('-' === $line[0])
        {
            $old[] = $text;
        }
        elseif ('+' === $line[0])
        {
            $new[] = $text;
        }
        else
        {
            $old[] = $text;
            $new[] = $text;
        }
    }
    $old = implode("\n", $old);
    if (!str_contains($source, $old))
    {
        throw new RuntimeException("$patch does not apply to $file");
    }
    return str_replace($old, implode("\n", $new), $source);
}
