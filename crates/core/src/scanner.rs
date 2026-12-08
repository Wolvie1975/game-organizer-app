//! Shared scanner interface for media and games scanners.

use crate::Result;

/// Summary returned by a [`Scanner`] run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanOutput {
    pub files: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

/// A pluggable source scanner (media drives, Steam, Heroic, ROM roots, etc.).
pub trait Scanner<C>: Send + Sync {
    fn name(&self) -> &'static str;
    fn scan(&self, ctx: &C) -> Result<ScanOutput>;
}
