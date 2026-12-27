//! Agent sources: one [`Source`](crate::source::Source) implementation per
//! supported agent. The feed polls the sources it is given; `main`
//! registers the supported ones.

pub mod claude;
pub mod codex;
pub mod cursor;
pub mod gemini;
pub mod omp;
pub mod opencode;

pub use claude::Claude;
pub use codex::Codex;
pub use cursor::Cursor;
pub use gemini::Gemini;
pub use omp::Omp;
pub use opencode::OpenCode;
