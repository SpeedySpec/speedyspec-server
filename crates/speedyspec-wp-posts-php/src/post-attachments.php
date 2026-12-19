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
}
