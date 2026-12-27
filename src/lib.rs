//! Read-only view of the running agent sessions and their conversations.
//! Each supported agent is a [`source`] registered with the feed; omp is
//! the first source under [`sources`].

pub mod checkout;
pub mod feed;
pub mod model;
pub mod source;
pub mod sources;
pub mod status;
pub mod tail;
pub mod transcript;
pub mod tui;
