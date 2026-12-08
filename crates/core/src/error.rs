use thiserror::Error;

/// Errors from the core crate.
#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("catalog schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew { found: i64, supported: i64 },

    #[error("invalid value in catalog: {0}")]
    InvalidValue(String),

    #[error("scan error: {0}")]
    Scan(String),
}

pub type Result<T> = std::result::Result<T, Error>;
