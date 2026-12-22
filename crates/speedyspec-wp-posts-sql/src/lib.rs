//! `wp_posts` over the `wpdb` port: the post repository and the row mapper.

mod comments;
mod mapper;
mod repository;

pub use comments::SqlPostCommentStatuses;
pub use mapper::PostMapper;
pub use repository::SqlPostRepository;
