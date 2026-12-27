//! Agent sources: one [`Source`](crate::source::Source) implementation per
//! supported agent. The feed polls the sources it is given; `main`
//! registers the supported ones.

pub mod omp;

pub use omp::Omp;
