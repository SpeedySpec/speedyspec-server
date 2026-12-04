//! `wp_users` over the `wpdb` port: the user repository and the row mapper.

mod mapper;
mod repository;

pub use mapper::UserMapper;
pub use repository::SqlUserRepository;
