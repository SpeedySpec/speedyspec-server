//! The Repository for links, with the Data Mapper between a row and a local user id.

use std::rc::Rc;

use speedyspec_admin_members_contracts::{Link, MemberId, MemberLinks, MembersError};
use speedyspec_wp_db_contracts::{WpValue, Wpdb};

use crate::sql::{UNREADABLE, affected, column, int, rows, run, table, unit_of_work};

/// Links over `{base}speedyspec_member_links`.
pub struct SqlMemberLinks {
    db: Rc<dyn Wpdb>,
}

impl SqlMemberLinks {
    /// The repository over `db`.
    pub fn new(db: Rc<dyn Wpdb>) -> Self {
        Self { db }
    }

    fn links(&self) -> String {
        table(self.db.as_ref(), "speedyspec_member_links")
    }
}

impl MemberLinks for SqlMemberLinks {
    fn get(&self, user: u64, member: MemberId) -> Result<Option<i64>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!(
                "SELECT local_user_id FROM {} WHERE user_id = %d AND member_id = %d",
                self.links()
            ),
            &[int(user)?, int(member.get())?],
        )?
        .first()
        .map(|row| {
            column(row, "local_user_id")
                .and_then(|s| s.parse().ok())
                .ok_or(MembersError::Storage(UNREADABLE))
        })
        .transpose()
    }

    /// Replaces the link, if there is one, in one transaction.
    fn put(&self, link: &Link) -> Result<(), MembersError> {
        let db = self.db.as_ref();
        let key = [int(link.user)?, int(link.member.get())?];
        unit_of_work(db, || {
            affected(
                db,
                &format!(
                    "DELETE FROM {} WHERE user_id = %d AND member_id = %d",
                    self.links()
                ),
                &key,
            )?;
            run(
                db,
                &format!(
                    "INSERT INTO {} (user_id, member_id, local_user_id) VALUES (%d, %d, %d)",
                    self.links()
                ),
                &[
                    key[0].clone(),
                    key[1].clone(),
                    WpValue::Int(link.local_user),
                ],
            )
            .map(drop)
        })
    }

    fn remove_member(&self, member: MemberId) -> Result<(), MembersError> {
        affected(
            self.db.as_ref(),
            &format!("DELETE FROM {} WHERE member_id = %d", self.links()),
            &[int(member.get())?],
        )
        .map(drop)
    }

    fn remove_user(&self, user: u64) -> Result<(), MembersError> {
        affected(
            self.db.as_ref(),
            &format!("DELETE FROM {} WHERE user_id = %d", self.links()),
            &[int(user)?],
        )
        .map(drop)
    }
}
