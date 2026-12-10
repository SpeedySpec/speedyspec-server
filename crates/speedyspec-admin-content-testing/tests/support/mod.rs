//! The fakes the tests share: this crate's own. `speedyspec-admin-content`'s tests live here, since this crate
//! depends on it (a dev-dependency back would be a cycle the release tooling refuses).

pub mod fakes {
    pub use speedyspec_admin_content_testing::*;
}
