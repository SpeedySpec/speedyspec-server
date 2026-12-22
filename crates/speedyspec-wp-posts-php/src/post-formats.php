declare(strict_types=1);

namespace
{
    use SpeedySpec\WpPosts\Native as N;

    // post-formats.php (WordPress 7.2-RC2), native. default-filters.php hooks the four callbacks by name.

    function get_post_format($post = null)
    {
        return N\get_post_format($post);
    }

    function has_post_format($format = array(), $post = null)
    {
        return N\has_post_format($format, $post);
    }

    function set_post_format($post, $format)
    {
        return N\set_post_format($post, $format);
    }

    function get_post_format_strings()
    {
        return N\get_post_format_strings();
    }

    function get_post_format_slugs()
    {
        return N\get_post_format_slugs();
    }

    function get_post_format_string($slug)
    {
        return N\get_post_format_string($slug);
    }

    function get_post_format_link($format)
    {
        return N\get_post_format_link($format);
    }

    function _post_format_request($qvs)
    {
        return N\_post_format_request($qvs);
    }

    function _post_format_link($link, $term, $taxonomy)
    {
        return N\_post_format_link($link, $term, $taxonomy);
    }

    function _post_format_get_term($term)
    {
        return N\_post_format_get_term($term);
    }

    function _post_format_get_terms($terms, $taxonomies, $args)
    {
        return N\_post_format_get_terms($terms, $taxonomies, $args);
    }

    function _post_format_wp_get_object_terms($terms)
    {
        return N\_post_format_wp_get_object_terms($terms);
    }
}
