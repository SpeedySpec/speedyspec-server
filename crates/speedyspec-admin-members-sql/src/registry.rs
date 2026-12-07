//! The Repository for members, with the Data Mapper between a row and a [`Member`].

use std::rc::Rc;

use speedyspec_admin_members_contracts::{
    Connection, InstallationId, Member, MemberId, MemberRegistry, MembersError, NewMember,
};
use speedyspec_wp_db_contracts::{WpRow, Wpdb};

use crate::sql::{
    BlogSequence, UNREADABLE, affected, column, column_u64, int, now, nullable, rows, run, scalar,
    table, text, unit_of_work,
};

const COLUMNS: &str = "id, installation, name, home, site_url, network, connection, revision";

/// Members over `{base}speedyspec_members`.
pub struct SqlMemberRegistry {
    db: Rc<dyn Wpdb>,
    multisite: bool,
    sequence: BlogSequence,
}

impl SqlMemberRegistry {
    /// The registry over `db`. On a `multisite` hub ids are allocated above every blog id, and `sequence` then raises
    /// the blogs table's auto-increment past the new member's id.
    pub fn new(db: Rc<dyn Wpdb>, multisite: bool, sequence: BlogSequence) -> Self {
        Self {
            db,
            multisite,
            sequence,
        }
    }

    fn members(&self) -> String {
        table(self.db.as_ref(), "speedyspec_members")
    }

    /// The next id: `max(MAX(blog_id), MAX(members.id), blogs counter - 1, 1) + 1`, read under the allocation lock.
    /// The counter term keeps a deleted blog's id from being reused; a single-site hub has no blogs, so only the
    /// members count.
    fn next_id(&self) -> Result<u64, MembersError> {
        let db = self.db.as_ref();
        let members = scalar(
            db,
            &format!("SELECT COALESCE(MAX(id), 0) AS n FROM {}", self.members()),
            &[],
        )?;
        let (blogs, counter) = if self.multisite {
            let blogs = table(db, "blogs");
            (
                scalar(
                    db,
                    &format!("SELECT COALESCE(MAX(blog_id), 0) AS n FROM {blogs}"),
                    &[],
                )?,
                self.sequence.next_blog_id(db)?.saturating_sub(1),
            )
        } else {
            (0, 0)
        };
        Ok(members.max(blogs).max(counter).max(1).saturating_add(1))
    }
}

/// `kind` is written from the connection and never read back as truth.
fn kind(network: bool, connection: &Connection) -> &'static str {
    match connection {
        Connection::Token(_) => "token",
        Connection::Database(_) if network => "network",
        Connection::Database(_) => "installation",
    }
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, MembersError> {
    serde_json::to_string(value).map_err(|_| MembersError::Storage(UNREADABLE))
}

/// The Data Mapper: a row to a [`Member`].
fn to_member(row: &WpRow) -> Result<Member, MembersError> {
    let unreadable = || MembersError::Storage(UNREADABLE);
    let installation = column(row, "installation").ok_or_else(unreadable)?;
    let network = match column(row, "network") {
        Some(json) => serde_json::from_str(&json).map_err(|_| unreadable())?,
        None => None,
    };
    let connection = column(row, "connection").ok_or_else(unreadable)?;
    Ok(Member {
        id: MemberId::new(column_u64(row, "id")?).map_err(|_| unreadable())?,
        installation: InstallationId::parse(&installation).map_err(|_| unreadable())?,
        name: column(row, "name").ok_or_else(unreadable)?,
        home: column(row, "home").ok_or_else(unreadable)?,
        site_url: column(row, "site_url").ok_or_else(unreadable)?,
        network,
        connection: serde_json::from_str(&connection).map_err(|_| unreadable())?,
        revision: column_u64(row, "revision")?,
    })
}

impl MemberRegistry for SqlMemberRegistry {
    fn list(&self) -> Result<Vec<Member>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!("SELECT {COLUMNS} FROM {} ORDER BY id", self.members()),
            &[],
        )?
        .iter()
        .map(to_member)
        .collect()
    }

    fn get(&self, id: MemberId) -> Result<Option<Member>, MembersError> {
        rows(
            self.db.as_ref(),
            &format!("SELECT {COLUMNS} FROM {} WHERE id = %d", self.members()),
            &[int(id.get())?],
        )?
        .first()
        .map(to_member)
        .transpose()
    }

    /// Allocates the id and inserts the member.
    ///
    /// Replicas never coordinate, so a database lock serializes allocation ([`BlogSequence::lock`]); it is released
    /// on every exit path. Under the lock, in one transaction: allocate the id; on a multisite hub raise the blogs
    /// counter past it; only then insert the member. The counter is therefore never lowered, a blog created later
    /// never takes the id, and a failed insert merely leaves a gap in the ids. (On MySQL the `ALTER` commits
    /// implicitly, which is harmless under the lock: the insert that follows is its own statement.)
    fn add(&self, member: &NewMember) -> Result<MemberId, MembersError> {
        let db = self.db.as_ref();
        let installation = member.installation.as_str();
        let network = member.network.as_ref().map(json).transpose()?;
        let connection = json(&member.connection)?;
        let when = now();
        self.sequence.lock(db)?;
        let id = unit_of_work(db, || {
            let id = self.next_id()?;
            if self.multisite {
                self.sequence.raise_above(db, id)?;
            }
            let mut args = vec![
                int(id)?,
                text(&installation),
                text(&member.name),
                text(&member.home),
                text(&member.site_url),
                text(kind(member.network.is_some(), &member.connection)),
            ];
            let network_sql = nullable(network.as_deref(), &mut args);
            args.extend([text(&connection), text(&when), text(&when)]);
            run(
                db,
                &format!(
                    "INSERT INTO {} (id, installation, name, home, site_url, kind, network, connection, \
                     revision, created, updated) VALUES (%d, %s, %s, %s, %s, %s, {network_sql}, %s, 1, %s, %s)",
                    self.members()
                ),
                &args,
            )?;
            Ok(id)
        });
        self.sequence.unlock(db);
        MemberId::new(id?)
    }

    fn update(&self, member: &Member) -> Result<Member, MembersError> {
        let db = self.db.as_ref();
        let network = member.network.as_ref().map(json).transpose()?;
        let mut args = vec![
            text(&member.installation.as_str()),
            text(&member.name),
            text(&member.home),
            text(&member.site_url),
            text(kind(member.network.is_some(), &member.connection)),
        ];
        let network_sql = nullable(network.as_deref(), &mut args);
        args.extend([
            text(&json(&member.connection)?),
            text(&now()),
            int(member.id.get())?,
            int(member.revision)?,
        ]);
        let changed = affected(
            db,
            &format!(
                "UPDATE {} SET installation = %s, name = %s, home = %s, site_url = %s, kind = %s, \
                 network = {network_sql}, connection = %s, revision = revision + 1, updated = %s \
                 WHERE id = %d AND revision = %d",
                self.members()
            ),
            &args,
        )?;
        if changed == 0 {
            return Err(if self.get(member.id)?.is_some() {
                MembersError::Conflict
            } else {
                MembersError::NotFound
            });
        }
        self.get(member.id)?.ok_or(MembersError::NotFound)
    }

    fn remove(&self, id: MemberId) -> Result<bool, MembersError> {
        let db = self.db.as_ref();
        let id = int(id.get())?;
        unit_of_work(db, || {
            for logical in ["speedyspec_member_grants", "speedyspec_member_links"] {
                affected(
                    db,
                    &format!("DELETE FROM {} WHERE member_id = %d", table(db, logical)),
                    std::slice::from_ref(&id),
                )?;
            }
            let removed = affected(
                db,
                &format!("DELETE FROM {} WHERE id = %d", self.members()),
                std::slice::from_ref(&id),
            )?;
            Ok(removed > 0)
        })
    }

    fn is_member(&self, id: u64) -> Result<bool, MembersError> {
        let Ok(id) = int(id) else {
            return Ok(false);
        };
        Ok(!rows(
            self.db.as_ref(),
            &format!(
                "SELECT 1 AS n FROM {} WHERE id = %d LIMIT 1",
                self.members()
            ),
            &[id],
        )?
        .is_empty())
    }
}
