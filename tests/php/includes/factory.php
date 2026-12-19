<?php

declare(strict_types=1);

/**
 * Stands in for WordPress's test factory (tests/phpunit/includes/factory): networks, for the option tests; users, for
 * the locale tests; posts, for the routing tests; and, for the meta tests, posts, users, comments, terms and blogs
 * stored as rows.
 *
 * WordPress's network factory calls `populate_network()` (wp-admin's schema, with users and roles), which is not
 * loaded here; the option tests only need a network id that is not the current one. Sites and users are not made:
 * the one option test that creates them (`Tests_Option_Multisite::test_with_another_site`) is excluded.
 *
 * With `SPEEDYSPEC_FACTORY_POSTS_INSERT` defined (the post-writing tests' bootstrap), posts are made through
 * `wp_insert_post()` and updated through `wp_update_post()`, as WordPress's own post factory makes them.
 *
 * With `SPEEDYSPEC_FACTORY_ROWS` defined (the meta tests' bootstrap), each object is the minimal row its table needs,
 * written through `$wpdb->insert` (the post's type and parent, the comment's post, the term and its taxonomy, the
 * user's login, the blog's path): what `get_object_subtype()` and the meta functions read. WordPress's insert
 * functions (`wp_insert_post()` and the rest) are not run.
 */
final class WP_UnitTest_Factory
{
    /** @var WP_UnitTest_Factory_For_Network */
    public $network;

    /** @var WP_UnitTest_Factory_For_User */
    public $user;

    /** @var WP_UnitTest_Factory_For_Post */
    public $post;

    /** @var WP_UnitTest_Factory_For_Attachment */
    public $attachment;

    /** @var WP_UnitTest_Factory_For_Comment */
    public $comment;

    /** @var WP_UnitTest_Factory_For_Term */
    public $term;

    /** @var WP_UnitTest_Factory_For_Term */
    public $category;

    /** @var WP_UnitTest_Factory_For_Term */
    public $tag;

    /** @var WP_UnitTest_Factory_For_Blog */
    public $blog;

    public function __construct()
    {
        $this->network = new WP_UnitTest_Factory_For_Network();
        $this->user = new WP_UnitTest_Factory_For_User();
        $this->post = self::inserts_posts() ? new WP_UnitTest_Factory_For_Inserted_Post()
            : new WP_UnitTest_Factory_For_Post();
        $this->attachment = new WP_UnitTest_Factory_For_Attachment();
        $this->comment = new WP_UnitTest_Factory_For_Comment();
        $this->term = new WP_UnitTest_Factory_For_Term();
        $this->category = new WP_UnitTest_Factory_For_Term('category');
        $this->tag = new WP_UnitTest_Factory_For_Term('post_tag');
        $this->blog = new WP_UnitTest_Factory_For_Blog();
    }

    /**
     * Whether objects are stored as rows (`SPEEDYSPEC_FACTORY_ROWS`).
     */
    public static function stores_rows(): bool
    {
        return defined('SPEEDYSPEC_FACTORY_ROWS') && SPEEDYSPEC_FACTORY_ROWS;
    }

    /**
     * Whether posts are made through `wp_insert_post()`, as WordPress's own factory makes them
     *  (`SPEEDYSPEC_FACTORY_POSTS_INSERT`, the post-writing tests' bootstrap).
     */
    public static function inserts_posts(): bool
    {
        return defined('SPEEDYSPEC_FACTORY_POSTS_INSERT') && SPEEDYSPEC_FACTORY_POSTS_INSERT;
    }

    /**
     * Whether users are made through `wp_insert_user()` with WordPress's factory defaults, as WordPress's own factory
     *  makes them (`SPEEDYSPEC_FACTORY_USERS_INSERT`, the user tests' bootstrap).
     */
    public static function inserts_users(): bool
    {
        return defined('SPEEDYSPEC_FACTORY_USERS_INSERT') && SPEEDYSPEC_FACTORY_USERS_INSERT;
    }

    /**
     * Inserts one row and returns its id.
     *
     * @param string $table
     *   The table.
     * @param array<string, mixed> $row
     *   The columns.
     *
     * @return int
     *   `$wpdb->insert_id`.
     */
    public static function insert(string $table, array $row): int
    {
        global $wpdb;
        if (false === $wpdb->insert($table, $row))
        {
            throw new RuntimeException("The factory could not insert into $table: {$wpdb->last_error}");
        }
        return (int) $wpdb->insert_id;
    }
}

/**
 * Makes users through `wp_insert_user()`, which the suite that needs users provides (for the locale tests, the
 * in-memory stand-in in includes/i18n-doubles.php), or as a `wp_users` row (login, nicename and email; no role).
 */
final class WP_UnitTest_Factory_For_User
{
    private static int $next = 1;

    /**
     * Creates a user and returns its id.
     *
     * @param array<string, mixed> $args
     *     `role`, `locale` and other fields, as WordPress's factory takes them.
     * @return int
     *     The new user's id.
     */
    public function create($args = array())
    {
        if (WP_UnitTest_Factory::inserts_users())
        {
            // WordPress's factory: a login and email from a sequence and the password `password` unless given, and an
            // exception when wp_insert_user() fails (class-wp-unittest-factory-for-user.php).
            $n = self::$next++;
            $id = wp_insert_user($args + array(
                'user_login' => "User $n",
                'user_pass' => 'password',
                'user_email' => "user_$n@example.org",
            ));
            if (is_wp_error($id) || !$id)
            {
                throw new RuntimeException('Unable to create the user' . (is_wp_error($id) ? ': ' . $id->get_error_message() : ''));
            }
            return (int) $id;
        }
        if (!WP_UnitTest_Factory::stores_rows())
        {
            return (int) wp_insert_user($args);
        }
        global $wpdb;
        $n = self::$next++;
        $login = $args['user_login'] ?? "User $n";
        // With `SPEEDYSPEC_FACTORY_USER_FIELDS` (the query tests' bootstrap), the user's nicename, display name and
        // nickname are the ones given, the nickname defaulting to the login, as wp_insert_user() stores them, and
        // the user gets the default role (`default_role`) when given none, as wp_insert_user() gives it.
        $fields = defined('SPEEDYSPEC_FACTORY_USER_FIELDS') && SPEEDYSPEC_FACTORY_USER_FIELDS;
        $id = WP_UnitTest_Factory::insert($wpdb->users, array(
            'user_login' => $login,
            'user_nicename' => $fields && isset($args['user_nicename']) ? $args['user_nicename'] : sanitize_title($login),
            'user_email' => $args['user_email'] ?? "user_$n@example.org",
            'user_registered' => '2026-01-01 00:00:00',
            'display_name' => $fields && isset($args['display_name']) ? $args['display_name'] : $login,
        ));
        if ($fields)
        {
            update_user_meta($id, 'nickname', $args['nickname'] ?? $login);
            $role = $args['role'] ?? get_option('default_role');
            if (!empty($role))
            {
                (new WP_User($id))->set_role($role);
            }
        }
        // With `SPEEDYSPEC_FACTORY_ROLES` (a bootstrap with WordPress's roles), the user gets the role as
        // wp_insert_user() gives it.
        elseif (defined('SPEEDYSPEC_FACTORY_ROLES') && SPEEDYSPEC_FACTORY_ROLES && !empty($args['role']))
        {
            (new WP_User($id))->set_role($args['role']);
        }
        return $id;
    }

    /**
     * Creates `$count` users, as WordPress's factory does.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new users' ids.
     */
    public function create_many($count, $args = array())
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args);
        }
        return $ids;
    }

    /**
     * Creates a user and reads it back as a `WP_User`, as WordPress's factory does.
     *
     * @return WP_User
     *   The new user.
     */
    public function create_and_get($args = array())
    {
        $id = $this->create($args);
        $user = new WP_User($id);
        if (!$user->exists())
        {
            throw new RuntimeException("Unable to retrieve the object with ID $id.");
        }
        return $user;
    }
}

/**
 * Makes networks: a `wp_site` row on multisite (when the table exists), numbered from 2 as WordPress's factory does.
 */
final class WP_UnitTest_Factory_For_Network
{
    private static int $next = 2;

    /**
     * Creates a network and returns its id.
     *
     * @param array $args
     *   `domain`, `path` and `network_id`, as WordPress's factory takes them.
     *
     * @return int
     *   The new network's id.
     */
    public function create($args = array())
    {
        global $wpdb;
        $id = (int) ($args['network_id'] ?? self::$next);
        self::$next = max(self::$next, $id) + 1;
        if (is_multisite() && !empty($wpdb->site))
        {
            $wpdb->insert(
                $wpdb->site,
                array(
                    'id' => $id,
                    'domain' => $args['domain'] ?? 'example.org',
                    'path' => $args['path'] ?? "/testpath$id/",
                )
            );
        }
        return $id;
    }
}

/**
 * Hands out post ids without storing posts: posts are not ported, and a test class whose `wpSetUpBeforeClass()`
 *  makes posts it never reads (the rewrite endpoint tests, whose tests that visit posts are excluded) still runs.
 *  With rows, it writes a `wp_posts` row with every column the post tests read (author, type, status, name, title,
 *  content, dates, mime type, menu order, parent, pings), from the arguments or the defaults, sanitized for the
 *  database as `wp_insert_post()` does. Unlike WordPress's factory, content and excerpt default to empty, the date to
 *  a fixed one (its GMT date the same), and the status is not adjusted for a future date.
 */
final class WP_UnitTest_Factory_For_Post
{
    private static int $next = 1;

    /**
     * Gives the next post id.
     *
     * @param array $args
     *   Ignored: nothing is stored.
     *
     * @return int
     *   A new post id.
     */
    public function create($args = array())
    {
        if (!WP_UnitTest_Factory::stores_rows())
        {
            return self::$next++;
        }
        global $wpdb;
        $n = self::$next++;
        $title = $args['post_title'] ?? "Post title $n";
        $date = empty($args['post_date']) ? '2026-01-01 00:00:00' : $args['post_date'];
        $row = array(
            'post_author' => 0,
            'post_type' => 'post',
            'post_parent' => 0,
            'post_status' => 'publish',
            'post_title' => $title,
            'post_name' => sanitize_title($title),
            'post_content' => '',
            'post_excerpt' => '',
            'post_mime_type' => '',
            'menu_order' => 0,
            'to_ping' => '',
            'pinged' => '',
            'post_content_filtered' => '',
            'post_date' => $date,
            'post_date_gmt' => $date,
            'post_modified' => $date,
            'post_modified_gmt' => $date,
        );
        // Every other column the test gives is written as it is, as wp_insert_post() would store it unfiltered.
        $columns = array('post_author', 'post_type', 'post_parent', 'post_status', 'post_name', 'post_content',
            'post_excerpt', 'post_mime_type', 'menu_order', 'to_ping', 'pinged', 'post_date_gmt', 'post_modified',
            'post_modified_gmt', 'post_password', 'comment_status', 'ping_status', 'guid', 'comment_count');
        foreach (array_intersect_key($args, array_flip($columns)) as $column => $value)
        {
            $row[$column] = $value;
        }
        $row['post_parent'] = (int) $row['post_parent'];
        $row['menu_order'] = (int) $row['menu_order'];
        // wp_insert_post() sanitizes the fields for the database (the `*_save_pre` filters) and unslashes them.
        if (function_exists('sanitize_post'))
        {
            $row = wp_unslash(sanitize_post($row, 'db'));
            unset($row['ID'], $row['filter']);
        }
        $id = WP_UnitTest_Factory::insert($wpdb->posts, $row);
        // wp_insert_post() cleans the post's caches (bumping `last_changed`) and reads the post back, which caches it.
        if (function_exists('clean_post_cache'))
        {
            clean_post_cache($id);
            get_post($id);
        }
        return $id;
    }

    /**
     * Creates a post and reads it back with {@link get_post()}, as WordPress's factory does.
     *
     * @param array $args
     *   As for {@see create()}.
     *
     * @return WP_Post|null
     *   The new post.
     */
    public function create_and_get($args = array())
    {
        return get_post($this->create($args));
    }

    /**
     * Creates `$count` posts and returns their ids.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new posts' ids.
     */
    public function create_many($count, $args = array())
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args);
        }
        return $ids;
    }
}

/**
 * Makes posts through `wp_insert_post()` and updates them through `wp_update_post()`, as WordPress's own post factory
 *  does (tests/phpunit/includes/factory/class-wp-unittest-factory-for-post.php over
 *  class-wp-unittest-factory-for-thing.php, GPL-2.0 or later): the same defaults (`publish`, the numbered title,
 *  content and excerpt, `post`), the same sequence numbering and the same exceptions for a post that cannot be made.
 *  Generator callbacks (`callback()`) are not supported: none of the post-writing tests uses them.
 */
final class WP_UnitTest_Factory_For_Inserted_Post
{
    /** @var int WordPress's `WP_UnitTest_Generator_Sequence::$incr`, shared by every object made. */
    private static int $incr = -1;

    /** @var array<string, string|int> The defaults, a `%s` in a template taking the object's number. */
    public $default_generation_definitions = array(
        'post_status' => 'publish',
        'post_title' => 'Post title %s',
        'post_content' => 'Post content %s',
        'post_excerpt' => 'Post excerpt %s',
        'post_type' => 'post',
    );

    /**
     * Creates a post through `wp_insert_post()` and returns its id.
     *
     * @param array $args
     *   What `wp_insert_post()` takes; the defaults fill what is missing.
     * @param array|null $generation_definitions
     *   Defaults in place of the factory's.
     *
     * @return int
     *   The new post's id.
     */
    public function create($args = array(), $generation_definitions = null)
    {
        return $this->create_object($this->generate_args($args, $generation_definitions));
    }

    /**
     * Creates a post and reads it back with {@link get_post()}.
     *
     * @param array $args
     *   As for {@see create()}.
     * @param array|null $generation_definitions
     *   As for {@see create()}.
     *
     * @return WP_Post
     *   The new post.
     */
    public function create_and_get($args = array(), $generation_definitions = null)
    {
        return $this->get_object_by_id($this->create($args, $generation_definitions));
    }

    /**
     * Creates `$count` posts and returns their ids.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     * @param array|null $generation_definitions
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new posts' ids.
     */
    public function create_many($count, $args = array(), $generation_definitions = null)
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args, $generation_definitions);
        }
        return $ids;
    }

    /**
     * Fills the defaults into `$args`, numbering the templates with the next sequence number.
     *
     * @param array $args
     *   The given fields.
     * @param array|null $generation_definitions
     *   The defaults, or null for the factory's.
     *
     * @return array
     *   The fields with the defaults.
     */
    public function generate_args($args = array(), $generation_definitions = null)
    {
        $generation_definitions ??= $this->default_generation_definitions;
        $incr = zeroise(++self::$incr, 7);
        foreach ($generation_definitions as $field => $default)
        {
            if (!isset($args[$field]))
            {
                $args[$field] = is_string($default) ? sprintf($default, $incr) : $default;
            }
        }
        return $args;
    }

    /**
     * Inserts the post as given.
     *
     * @param array $args
     *   What `wp_insert_post()` takes.
     *
     * @return int
     *   The new post's id.
     */
    public function create_object($args)
    {
        return self::valid_id(wp_insert_post($args, true), 'Unable to create the post');
    }

    /**
     * Updates the post through `wp_update_post()`.
     *
     * @param int $post_id
     *   The post.
     * @param array $fields
     *   The fields to change.
     *
     * @return int
     *   The post's id.
     */
    public function update_object($post_id, $fields)
    {
        $fields['ID'] = $post_id;
        return self::valid_id(wp_update_post($fields, true), 'Unable to update the post');
    }

    /**
     * Reads the post.
     *
     * @param int $post_id
     *   The post.
     *
     * @return WP_Post
     *   The post.
     */
    public function get_object_by_id($post_id)
    {
        $post = get_post($post_id);
        if (!$post instanceof WP_Post)
        {
            throw new RuntimeException("Unable to retrieve the object with ID $post_id.");
        }
        return $post;
    }

    /**
     * Throws, as WordPress's factory does, when `$id` is a `WP_Error` or not a positive integer.
     *
     * @return int
     *   `$id`.
     */
    private static function valid_id($id, string $message): int
    {
        if (is_wp_error($id))
        {
            throw new RuntimeException(sprintf('%s: %s', $message, $id->get_error_message()));
        }
        if (!is_int($id) || $id <= 0)
        {
            throw new RuntimeException($message);
        }
        return $id;
    }
}

/**
 * Makes attachments through WordPress's own `wp_insert_attachment()`, as WordPress's attachment factory does
 *  (tests/phpunit/includes/factory/class-wp-unittest-factory-for-attachment.php), for a suite that loads the post
 *  write path; `create_upload_object()` uploads, for a suite that loads media.
 */
final class WP_UnitTest_Factory_For_Attachment
{
    /**
     * Creates an attachment with the post factory's defaults filled in, as WordPress's attachment factory inherits
     *  them from its post factory.
     *
     * @param array $args
     *   As for {@see create_object()}.
     *
     * @return int
     *   The new attachment's id.
     */
    public function create($args = array())
    {
        return $this->create_object((new WP_UnitTest_Factory_For_Inserted_Post())->generate_args($args));
    }

    /**
     * Creates an attachment and returns its id.
     *
     * @param array|string $args
     *   What wp_insert_attachment() takes, with `file` and `post_parent`; a file path in the legacy form.
     * @param int $legacy_parent
     *   The parent, in the legacy form.
     * @param array $legacy_args
     *   The arguments, in the legacy form.
     *
     * @return int
     *   The new attachment's id.
     */
    public function create_object($args, $legacy_parent = 0, $legacy_args = array())
    {
        if (is_string($args))
        {
            $file = $args;
            $args = $legacy_args;
            $args['post_parent'] = $legacy_parent;
            $args['file'] = $file;
        }
        $r = array_merge(array('file' => '', 'post_parent' => 0), $args);
        $id = wp_insert_attachment($r, $r['file'], $r['post_parent'], true);
        if (is_wp_error($id) || !$id)
        {
            $message = is_wp_error($id) ? $id->get_error_message() : 'no id';
            throw new RuntimeException("Unable to create the attachment: $message");
        }
        return $id;
    }

    /**
     * Uploads a file and makes an attachment of it, as WordPress's attachment factory does: `wp_upload_bits()`, then
     *  `wp_insert_attachment()` and the generated metadata.
     *
     * @param string $file
     *   The file to upload.
     * @param int $parent_post_id
     *   The parent post.
     *
     * @return int|WP_Error
     *   The attachment's id.
     */
    public function create_upload_object($file, $parent_post_id = 0)
    {
        $contents = file_get_contents($file);
        $upload = wp_upload_bits(wp_basename($file), null, $contents);
        $type = '';
        if (!empty($upload['type']))
        {
            $type = $upload['type'];
        }
        else
        {
            $mime = wp_check_filetype($upload['file']);
            if ($mime)
            {
                $type = $mime['type'];
            }
        }
        $attachment = array(
            'post_title' => wp_basename($upload['file']),
            'post_content' => '',
            'post_type' => 'attachment',
            'post_parent' => $parent_post_id,
            'post_mime_type' => $type,
            'guid' => $upload['url'],
        );
        $attachment_id = wp_insert_attachment($attachment, $upload['file'], $parent_post_id, true);
        if (is_wp_error($attachment_id))
        {
            return $attachment_id;
        }
        wp_update_attachment_metadata($attachment_id, wp_generate_attachment_metadata($attachment_id, $upload['file']));
        return $attachment_id;
    }
}

/**
 * Makes comments as `wp_comments` rows (the post, the type and the content), for the meta tests.
 *
 * With `SPEEDYSPEC_FACTORY_COMMENTS_INSERT` defined (the query tests' bootstrap), comments are made through
 *  `wp_insert_comment()` and updated through `wp_update_comment()`, as WordPress's own comment factory does
 *  (tests/phpunit/includes/factory/class-wp-unittest-factory-for-comment.php, GPL-2.0 or later): the same defaults
 *  (the numbered author and author URL, approved, `This is a comment`), slashed, and the same exceptions for a comment
 *  that cannot be made. The numbers come from the post factory's sequence: RC2's generate_args() numbers every
 *  object of every factory from `WP_UnitTest_Generator_Sequence::$incr`, one static counter, zero-padded to 7
 *  (class-wp-unittest-factory-for-thing.php L188-L191), so a comment factory of its own would not be RC2's.
 */
final class WP_UnitTest_Factory_For_Comment
{
    /** @var array<string, string|int> WordPress's comment factory's defaults, a `%s` taking the object's number. */
    public $default_generation_definitions = array(
        'comment_author' => 'Commenter %s',
        'comment_author_url' => 'http://example.com/%s/',
        'comment_approved' => 1,
        'comment_content' => 'This is a comment',
    );

    /**
     * Whether comments are made through `wp_insert_comment()` (`SPEEDYSPEC_FACTORY_COMMENTS_INSERT`).
     */
    private static function inserts_comments(): bool
    {
        return defined('SPEEDYSPEC_FACTORY_COMMENTS_INSERT') && SPEEDYSPEC_FACTORY_COMMENTS_INSERT;
    }

    /**
     * Creates a comment and returns its id.
     *
     * @param array $args
     *   `comment_post_ID`, `comment_type` and `comment_content`, as WordPress's factory takes them.
     * @param array|null $generation_definitions
     *   With `SPEEDYSPEC_FACTORY_COMMENTS_INSERT`, defaults in place of the factory's.
     *
     * @return int
     *   The new comment's id.
     */
    public function create($args = array(), $generation_definitions = null)
    {
        global $wpdb;
        if (self::inserts_comments())
        {
            $args = (new WP_UnitTest_Factory_For_Inserted_Post())->generate_args(
                $args,
                $generation_definitions ?? $this->default_generation_definitions
            );
            $id = wp_insert_comment(wp_slash($args));
            if (false === $id || !is_int($id) || $id <= 0)
            {
                throw new RuntimeException("Unable to create the comment: {$wpdb->last_error}");
            }
            return $id;
        }
        return WP_UnitTest_Factory::insert($wpdb->comments, array(
            'comment_post_ID' => (int) ($args['comment_post_ID'] ?? 0),
            'comment_author' => 'Commenter',
            'comment_content' => $args['comment_content'] ?? 'This is a comment',
            'comment_type' => $args['comment_type'] ?? 'comment',
            'comment_date' => '2026-01-01 00:00:00',
            'comment_date_gmt' => '2026-01-01 00:00:00',
        ));
    }

    /**
     * Creates `$count` comments and returns their ids.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new comments' ids.
     */
    public function create_many($count, $args = array(), $generation_definitions = null)
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args, $generation_definitions);
        }
        return $ids;
    }

    /**
     * Creates `$count` comments on a post, as WordPress's factory does, and counts them on the post as
     *  `wp_insert_comment()` does (`wp_update_comment_count()`, when comment.php is loaded).
     *
     * @param int $post_id
     *   The post.
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     * @param array|null $generation_definitions
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new comments' ids.
     */
    public function create_post_comments($post_id, $count = 1, $args = array(), $generation_definitions = null)
    {
        $args['comment_post_ID'] = $post_id;
        $ids = $this->create_many($count, $args, $generation_definitions);
        if (!self::inserts_comments() && function_exists('wp_update_comment_count'))
        {
            wp_update_comment_count($post_id);
        }
        return $ids;
    }

    /**
     * Creates a comment and reads it back with {@link get_comment()}, as WordPress's factory does.
     *
     * @return WP_Comment
     *   The new comment.
     */
    public function create_and_get($args = array(), $generation_definitions = null)
    {
        $id = $this->create($args, $generation_definitions);
        $comment = get_comment($id);
        if (!$comment instanceof WP_Comment)
        {
            throw new RuntimeException("Unable to retrieve the object with ID $id.");
        }
        return $comment;
    }

    /**
     * Updates a comment through `wp_update_comment()`, as WordPress's factory does.
     *
     * @return int
     *   The comment's id.
     */
    public function update_object($comment_id, $fields)
    {
        $fields['comment_ID'] = $comment_id;
        $result = wp_update_comment(wp_slash($fields), true);
        if (is_wp_error($result))
        {
            throw new RuntimeException('Unable to update the comment: ' . $result->get_error_message());
        }
        return $comment_id;
    }
}

/**
 * Makes terms as a `wp_terms` row and its `wp_term_taxonomy` row (`post_tag` unless another taxonomy is given), for
 *  the meta tests.
 */
final class WP_UnitTest_Factory_For_Term
{
    private static int $next = 1;

    /** @var string The taxonomy a term is made in when `$args` names none. */
    private string $taxonomy;

    public function __construct(string $taxonomy = 'post_tag')
    {
        $this->taxonomy = $taxonomy;
    }

    /**
     * Whether terms are made with WordPress's own wp_insert_term() (`SPEEDYSPEC_FACTORY_TERMS`), as WordPress's
     *  factory makes them, instead of as bare rows.
     */
    private static function inserts_terms(): bool
    {
        return defined('SPEEDYSPEC_FACTORY_TERMS') && SPEEDYSPEC_FACTORY_TERMS && function_exists('wp_insert_term');
    }

    /**
     * Creates a term and returns its id.
     *
     * @param array $args
     *   `taxonomy` and `name`, as WordPress's factory takes them.
     *
     * @return int|WP_Error
     *   The new term's id (with `SPEEDYSPEC_FACTORY_TERMS`, wp_insert_term()'s error).
     */
    public function create($args = array())
    {
        if (self::inserts_terms())
        {
            return $this->create_object($args);
        }
        global $wpdb;
        $n = self::$next++;
        $name = $args['name'] ?? "Term $n";
        $id = WP_UnitTest_Factory::insert($wpdb->terms, array('name' => $name, 'slug' => sanitize_title($name)));
        WP_UnitTest_Factory::insert($wpdb->term_taxonomy, array(
            'term_id' => $id,
            'taxonomy' => $args['taxonomy'] ?? $this->taxonomy,
            'description' => '',
        ));
        return $id;
    }

    /**
     * WordPress's factory's create_object(): wp_insert_term() with the generated name and description.
     *
     * @return int|WP_Error
     */
    public function create_object($args)
    {
        $n = self::$next++;
        $args = array_merge(
            array('taxonomy' => $this->taxonomy, 'name' => "Term $n", 'description' => "Term description $n"),
            $args
        );
        $pair = wp_insert_term($args['name'], $args['taxonomy'], $args);
        return is_wp_error($pair) ? $pair : $pair['term_id'];
    }

    /**
     * Creates a term and returns it, as get_term() gives it.
     */
    public function create_and_get($args = array())
    {
        $id = $this->create($args);
        return is_wp_error($id) ? $id : get_term($id, $args['taxonomy'] ?? $this->taxonomy);
    }

    /**
     * Sets a post's terms, as WordPress's factory does (`wp_set_post_terms()`).
     *
     * @return array|false|WP_Error
     *   What `wp_set_post_terms()` returns.
     */
    public function add_post_terms($post_id, $terms, $taxonomy, $append = true)
    {
        return wp_set_post_terms($post_id, $terms, $taxonomy, $append);
    }

    /**
     * Creates `$count` terms and returns their ids.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new terms' ids.
     */
    public function create_many($count, $args = array())
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args);
        }
        return $ids;
    }
}

/**
 * Makes sites as `wp_blogs` rows on the current network, for the meta tests on multisite. WordPress's
 *  `wp_insert_site()` (which also makes the site's tables) is not run.
 *
 * With `SPEEDYSPEC_FACTORY_SITE_TABLES` defined (the roles tests' bootstrap), the site also gets what
 *  `wp_initialize_site()` gives it that the tests read: its tables (`wp_get_db_schema( 'blog', $id )`), WordPress's
 *  default roles (`populate_roles()`), and the `user_id` given as its administrator.
 */
final class WP_UnitTest_Factory_For_Blog
{
    private static int $next = 1;

    /**
     * Creates a site and returns its id.
     *
     * @param array $args
     *   `domain` and `path`, as WordPress's factory takes them.
     *
     * @return int
     *   The new site's id.
     */
    public function create($args = array())
    {
        global $wpdb;
        $n = self::$next++;
        $id = WP_UnitTest_Factory::insert($wpdb->blogs, array(
            'site_id' => get_current_network_id(),
            'domain' => $args['domain'] ?? 'example.org',
            'path' => $args['path'] ?? "/testpath$n/",
            'registered' => '2026-01-01 00:00:00',
            'last_updated' => '2026-01-01 00:00:00',
        ) + array_intersect_key($args, array_flip(array('public', 'archived', 'mature', 'spam', 'deleted'))));
        if (defined('SPEEDYSPEC_FACTORY_SITE_TABLES') && SPEEDYSPEC_FACTORY_SITE_TABLES)
        {
            self::initialize($id, $args['user_id'] ?? 0);
        }
        return $id;
    }

    /**
     * Creates `$count` sites, as WordPress's factory does.
     *
     * @param int $count
     *   How many.
     * @param array $args
     *   As for {@see create()}.
     *
     * @return int[]
     *   The new sites' ids.
     */
    public function create_many($count, $args = array())
    {
        $ids = array();
        for ($i = 0; $i < $count; $i++)
        {
            $ids[] = $this->create($args);
        }
        return $ids;
    }

    /**
     * What `wp_initialize_site()` gives a new site that the tests read: its tables, the default roles, and its
     *  administrator.
     */
    private static function initialize(int $id, $user_id): void
    {
        global $wpdb;
        require_once ABSPATH . 'wp-admin/includes/schema.php';
        foreach (preg_split('/;\s*\n/', wp_get_db_schema('blog', $id)) as $statement)
        {
            $statement = trim($statement);
            if ('' !== $statement)
            {
                $wpdb->query(preg_replace('/^CREATE TABLE /', 'CREATE TABLE IF NOT EXISTS ', $statement));
            }
        }
        switch_to_blog($id);
        populate_roles();
        if ($user_id)
        {
            (new WP_User($user_id))->set_role('administrator');
        }
        restore_current_blog();
    }
}
