//! Cold-path vault. Store the device envelope separately from the workspace.
//! Callers own and must clear borrowed credentials after use.
mod aead;
mod header;
mod kdf;
mod session;

pub use aead::ContentKind;
pub use header::{DeviceEnvelope, NoteDekHeader, VaultKeyHeader};
pub use session::{Credential, RecoveryKey, VaultSession, VaultStatus};

use zeroize::Zeroizing;

type Key = Zeroizing<[u8; 32]>;
type Result<T> = std::result::Result<T, VaultError>;

/// The bridge can map credential and state errors without exposing any secrets.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VaultError {
    #[error("passphrase requires eight characters and two character classes")]
    WeakPassphrase,
    #[error("invalid argument or state transition")]
    InvalidArgument,
    #[error("authentication failed")]
    AuthenticationFailed,
    #[error("vault is locked")]
    VaultLocked,
    #[error("malformed vault envelope")]
    MalformedEnvelope,
    #[error("cryptographic operation unavailable")]
    CryptoUnavailable,
}
