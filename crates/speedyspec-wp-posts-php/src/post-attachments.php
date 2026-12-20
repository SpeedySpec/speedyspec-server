declare(strict_types=1);

namespace
{
    use SpeedySpec\WpPosts\Native as N;

    // post.php (WordPress 7.2-RC2): the attachment functions, native.

    function get_attached_file($attachment_id, $unfiltered = false)
    {
        return N\get_attached_file($attachment_id, $unfiltered);
    }

    function update_attached_file($attachment_id, $file)
    {
        return N\update_attached_file($attachment_id, $file);
    }

    function _wp_relative_upload_path($path)
    {
        return N\_wp_relative_upload_path($path);
    }

    function wp_get_attachment_metadata($attachment_id = 0, $unfiltered = false)
    {
        return N\wp_get_attachment_metadata($attachment_id, $unfiltered);
    }

    function wp_update_attachment_metadata($attachment_id, $data)
    {
        return N\wp_update_attachment_metadata($attachment_id, $data);
    }

    function wp_get_attachment_caption($post_id = 0)
    {
        return N\wp_get_attachment_caption($post_id);
    }

    function wp_get_edit_root_attachment_id($attachment_id)
    {
        return N\wp_get_edit_root_attachment_id($attachment_id);
    }

    function _wp_delete_edit_root_attachment_id($post_id)
    {
        N\_wp_delete_edit_root_attachment_id($post_id);
    }

    function wp_get_attachment_url($attachment_id = 0)
    {
        return N\wp_get_attachment_url($attachment_id);
    }

    function wp_get_attachment_thumb_url($post_id = 0)
    {
        return N\wp_get_attachment_thumb_url($post_id);
    }

    function wp_attachment_is($type, $post = null)
    {
        return N\wp_attachment_is($type, $post);
    }

    function wp_attachment_is_image($post = null)
    {
        return N\wp_attachment_is_image($post);
    }

    function wp_get_original_image_path($attachment_id, $unfiltered = false)
    {
        return N\wp_get_original_image_path($attachment_id, $unfiltered);
    }

    function wp_get_original_image_url($attachment_id)
    {
        return N\wp_get_original_image_url($attachment_id);
    }

    function is_local_attachment($url)
    {
        return N\is_local_attachment($url);
    }

    function wp_mime_type_icon($mime = 0, $preferred_ext = '.png')
    {
        return N\wp_mime_type_icon($mime, $preferred_ext);
    }

    function wp_insert_attachment($args, $file = false, $parent_post_id = 0, $wp_error = false, $fire_after_hooks = true)
    {
        return N\wp_insert_attachment($args, $file, $parent_post_id, $wp_error, $fire_after_hooks);
    }

    function wp_delete_attachment($post_id, $force_delete = false)
    {
        return N\wp_delete_attachment($post_id, $force_delete);
    }

    function wp_delete_attachment_files($post_id, $meta, $backup_sizes, $file)
    {
        return N\wp_delete_attachment_files($post_id, $meta, $backup_sizes, $file);
    }

    function clean_attachment_cache($id, $clean_terms = false)
    {
        return N\clean_attachment_cache($id, $clean_terms);
    }

    function set_post_thumbnail($post, $thumbnail_id)
    {
        return N\set_post_thumbnail($post, $thumbnail_id);
    }

    function delete_post_thumbnail($post)
    {
        return N\delete_post_thumbnail($post);
    }
}
