//! The Repository for grants, with the Data Mapper between a row and a [`Grant`].

use std::rc::Rc;

use speedyspec_admin_members_contracts::{Grant, MemberGrants, MemberId, MembersError};
use speedyspec_wp_db_contracts::{WpRow, Wpdb};

use crate::sql::{UNREADABLE, affected, column, column_u64, int, nullable, rows, run, table};

const COLUMNS: &str = "user_id, member_id, role, local_login, read_only, revision";

/// Grants over `{base}speedyspec_member_grants`.
pub struct SqlMemberGrants {
    db: Rc<dyn Wpdb>,
}

impl SqlMemberGrants {
    /// The repository over `db`.
    pub fn new(db: Rc<dyn Wpdb>) -> Self {
        Self { db }
    }

    fn grants(&self) -> String {
        table(self.db.as_ref(), "speedyspec_member_grants")
    }
}

/// The Data Mapper: a row to a [`Grant`].
fn to_grant(row: &WpRow) -> Result<Grant, MembersError> {
    Ok(Grant {
        user: column_u64(row, "user_id")?,
        member: MemberId::new(column_u64(row, "member_id")?)
            .map_err(|_| MembersError::Storage(UNREADABLE))?,
        role: column(row, "role"),
        local_login: column(row, "local_login"),
        read_only: column_u64(row, "read_only")? != 0,
        revision: column_u64(row, "revision")?,
    })
}

impl MemberGrants for SqlMemberGrants {
    fn for_user(&self, user: u64) -> Result<Vec<Grant>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!(
                "SELECT {COLUMNS} FROM {} WHERE user_id = %d ORDER BY member_id",
                self.grants()
            ),
            &[int(user)?],
        )?
        .iter()
        .map(to_grant)
        .collect()
    }

    fn for_member(&self, member: MemberId) -> Result<Vec<Grant>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!(
                "SELECT {COLUMNS} FROM {} WHERE member_id = %d ORDER BY user_id",
                self.grants()
            ),
            &[int(member.get())?],
        )?
        .iter()
        .map(to_grant)
        .collect()
    }

    fn get(&self, user: u64, member: MemberId) -> Result<Option<Grant>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!(
                "SELECT {COLUMNS} FROM {} WHERE user_id = %d AND member_id = %d",
                self.grants()
            ),
            &[int(user)?, int(member.get())?],
        )?
        .first()
        .map(to_grant)
        .transpose()
    }

    /// Compare-and-swap on `grant.revision`: a new grant has revision 0 and is stored at 1; an existing one is
    /// stored at revision + 1 only when `grant.revision` is still the stored revision. Anything else conflicts.
    fn put(&self, grant: &Grant) -> Result<Grant, MembersError> {
        let db = self.db.as_ref();
        let (user, member) = (int(grant.user)?, int(grant.member.get())?);
        let mut args = Vec::new();
        let role = nullable(grant.role.as_deref(), &mut args);
        let login = nullable(grant.local_login.as_deref(), &mut args);
        args.push(int(u64::from(grant.read_only))?);
        let exists = self.get(grant.user, grant.member)?.is_some();
        if exists {
            args.extend([int(grant.revision)?, user, member]);
            let changed = affected(
                db,
                &format!(
                    "UPDATE {} SET role = {role}, local_login = {login}, read_only = %d, revision = revision + 1 \
                     WHERE revision = %d AND user_id = %d AND member_id = %d",
                    self.grants()
                ),
                &args,
            )?;
            if changed == 0 {
                return Err(MembersError::Conflict);
            }
        } else {
            if grant.revision != 0 {
                return Err(MembersError::Conflict);
            }
            let mut insert = vec![user, member];
            insert.extend(args);
            run(
                db,
                &format!(
                    "INSERT INTO {} (user_id, member_id, role, local_login, read_only, revision) \
                     VALUES (%d, %d, {role}, {login}, %d, 1)",
                    self.grants()
                ),
                &insert,
            )?;
        }
        self.get(grant.user, grant.member)?
            .ok_or(MembersError::Storage(UNREADABLE))
    }

    fn remove(&self, user: u64, member: MemberId) -> Result<bool, MembersError> {
        Ok(affected(
            self.db.as_ref(),
            &format!(
                "DELETE FROM {} WHERE user_id = %d AND member_id = %d",
                self.grants()
            ),
            &[int(user)?, int(member.get())?],
        )? > 0)
    }
}
