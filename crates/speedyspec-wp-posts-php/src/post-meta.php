declare(strict_types=1);

namespace
{
    use SpeedySpec\WpPosts\Native as N;

    // post.php (WordPress 7.2-RC2): the post meta wrappers, native. Add, update and delete write to the post a
    // revision belongs to; the metadata itself is the meta area's.

    function add_post_meta($post_id, $meta_key, $meta_value, $unique = false)
    {
        return N\add_post_meta($post_id, $meta_key, $meta_value, $unique);
    }

    function delete_post_meta($post_id, $meta_key, $meta_value = '')
    {
        return N\delete_post_meta($post_id, $meta_key, $meta_value);
    }

    function get_post_meta($post_id, $key = '', $single = false)
    {
        return N\get_post_meta($post_id, $key, $single);
    }

    function update_post_meta($post_id, $meta_key, $meta_value, $prev_value = '')
    {
        return N\update_post_meta($post_id, $meta_key, $meta_value, $prev_value);
    }

    function delete_post_meta_by_key($post_meta_key)
    {
        return N\delete_post_meta_by_key($post_meta_key);
    }

    function register_post_meta($post_type, $meta_key, array $args)
    {
        return N\register_post_meta($post_type, $meta_key, $args);
    }

    function unregister_post_meta($post_type, $meta_key)
    {
        return N\unregister_post_meta($post_type, $meta_key);
    }

    function get_post_custom($post_id = 0)
    {
        return N\get_post_custom($post_id);
    }

    function get_post_custom_keys($post_id = 0)
    {
        return N\get_post_custom_keys($post_id);
    }

    function get_post_custom_values($key = '', $post_id = 0)
    {
        return N\get_post_custom_values($key, $post_id);
    }
}
