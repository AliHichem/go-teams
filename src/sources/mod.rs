//! Agent sources: one [`Source`](crate::source::Source) implementation per
//! supported agent. The feed polls the sources it is given; `main`
//! registers the supported ones.

pub mod claude;
pub mod codex;
pub mod cursor;
pub mod omp;

pub use claude::Claude;
pub use codex::Codex;
pub use cursor::Cursor;
pub use omp::Omp;
