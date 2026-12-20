pub mod password;
pub mod rules;
pub mod session;
pub mod store;

pub use password::{encode_password, verify_password, PasswordScheme};
pub use rules::{AccessRules, CatalogMode, LayerRule, RestRule, ServiceRule};
pub use session::{AuthContext, AuthMethod, SessionInfo, SessionManager};
pub use store::{GroupRecord, RoleRecord, SecurityConfig, SecurityManager, UserRecord};

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SecurityError {
    #[error("Authentication required")]
    Unauthorized,
    #[error("Access denied: {0}")]
    Forbidden(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Already exists: {0}")]
    AlreadyExists(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Core error: {0}")]
    Core(#[from] rgs_core::CoreError),
}

pub type SecurityResult<T> = Result<T, SecurityError>;
