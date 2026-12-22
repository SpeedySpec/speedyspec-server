//! Reading posts: the `post.php` read use cases behind the [`Posts`](speedyspec_wp_posts_contracts::Posts) contract,
//! the `posts` cache functions, their messages, and the outbound ports they call.

mod api;
mod cache;
mod counts;
mod entry;
mod get;
mod messages;
mod pages;
mod pings;
mod ports;
mod text;

pub use api::{PostRead, PostsApi, PostsDeps, read_hooks};
pub(crate) use api::{int, meta_error, options_error, truthy};
pub use entry::PostEntry;
pub use get::PostObject;
pub(crate) use get::{Loaded, Reader, is_numeric};
pub use messages::*;
pub use ports::{
    AuthorSqlSupport, CacheInvalidation, MediaIcons, Microtime, MimeLists, NoMediaIcons,
    NoMimeLists, PlainAuthorSql, Taxonomy, Users,
};
