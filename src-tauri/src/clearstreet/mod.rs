//! ClearStreet Trading API client (PLAN.md §5).

pub mod api;
pub mod client;
pub mod envelope;
pub mod models;
pub mod pagination;
pub mod rate_limit;
pub mod read_only;

#[cfg(test)]
pub(crate) mod test_server;

pub use api::ClearStreetApi;
pub use client::HttpClient;
pub use envelope::{ApiError, Envelope, ResponseMetadata};
pub use rate_limit::RateLimiter;
pub use read_only::{ReadOnlyApi, ReadOnlyClient};
