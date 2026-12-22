//! `SqlPostCommentStatuses` (Repository): post.php's statements on `$wpdb->comments` for a post's trash.

use std::rc::Rc;

use speedyspec_wp_db_contracts::{QueryOutcome, WpValue, Wpdb};
use speedyspec_wp_posts_contracts::{PostCommentStatuses, PostError, PostId};

use crate::repository::{hidden_checked, int, surfaced, text};

pub struct SqlPostCommentStatuses {
    wpdb: Rc<dyn Wpdb>,
}

impl SqlPostCommentStatuses {
    /// The repository for `$wpdb->comments`.
    pub fn new(wpdb: Rc<dyn Wpdb>) -> SqlPostCommentStatuses {
        SqlPostCommentStatuses { wpdb }
    }

    /// `$wpdb->comments`, read now.
    fn table(&self) -> String {
        self.wpdb.table_name("comments")
    }

    /// `$wpdb->query( $sql )`; a failure other than a hook's is `wpdb`'s false, which post.php ignores.
    fn run(&self, sql: &[u8]) -> Result<(), PostError> {
        hidden_checked(|| match self.wpdb.query_bytes(sql) {
            Ok(_) => Ok(()),
            Err(e) => surfaced(e),
        })
    }
}

impl PostCommentStatuses for SqlPostCommentStatuses {
    /// `$wpdb->get_results( $wpdb->prepare( "SELECT comment_ID, comment_approved FROM $wpdb->comments WHERE
    /// comment_post_ID = %d", $post_id ) )`.
    fn statuses(&self, post: PostId) -> Result<Vec<(Vec<u8>, Vec<u8>)>, PostError> {
        let template = format!(
            "SELECT comment_ID, comment_approved FROM {} WHERE comment_post_ID = %d",
            self.table()
        );
        hidden_checked(|| {
            let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), &[int(post.0)]) else {
                return Ok(Vec::new());
            };
            match self.wpdb.query_bytes(&sql) {
                Ok(QueryOutcome::Rows(rows)) => Ok(rows
                    .iter()
                    .map(|row| (text(row, 0), text(row, 1)))
                    .collect()),
                Ok(_) => Ok(Vec::new()),
                Err(e) => surfaced(e).map(|()| Vec::new()),
            }
        })
    }

    /// `$wpdb->update( $wpdb->comments, array( 'comment_approved' => 'post-trashed' ), array( 'comment_post_ID' =>
    /// $post_id ) )`: the rows changed, `None` where it returns false.
    fn trash(&self, post: PostId) -> Result<Option<u64>, PostError> {
        hidden_checked(|| {
            match self.wpdb.update(
                &self.table(),
                &[(
                    "comment_approved".to_owned(),
                    WpValue::Str("post-trashed".to_owned()),
                )],
                &[("comment_post_ID".to_owned(), int(post.0))],
                None,
                None,
            ) {
                Ok(n) => Ok(Some(n)),
                Err(e) => surfaced(e).map(|()| None),
            }
        })
    }

    /// `$wpdb->query( $wpdb->prepare( "UPDATE $wpdb->comments SET comment_approved = %s WHERE comment_ID IN
    /// ($in_comment_ids)", $status ) )`, the ids joined with `, `.
    fn restore(&self, status: &[u8], ids: &[i64]) -> Result<(), PostError> {
        let in_ids = ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let template = format!(
            "UPDATE {} SET comment_approved = %s WHERE comment_ID IN ({in_ids})",
            self.table()
        );
        let status = match String::from_utf8(status.to_vec()) {
            Ok(text) => WpValue::Str(text),
            Err(e) => WpValue::Bytes(e.into_bytes()),
        };
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), &[status]) else {
            return Ok(());
        };
        self.run(&sql)
    }
}
