//! Cold-path vault. Store the device envelope separately from the workspace.
//! Callers own and must clear borrowed credentials after use.
mod aead;
mod header;
mod kdf;
mod package;
mod session;

pub use aead::ContentKind;
pub use header::{DeviceEnvelope, NoteDekHeader, VaultKeyHeader};
pub use session::{Credential, RecoveryKey, VaultSession, VaultStatus};

/// Owned bytes crossing the bridge are erased even on early returns.
pub type SecretBytes = zeroize::Zeroizing<Vec<u8>>;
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

macro_rules! redacted_debug {
    ($($ty:ty),+) => {$(
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($ty), "([REDACTED])"))
            }
        }
    )+};
}

redacted_debug!(
    Credential<'_>,
    DeviceEnvelope,
    VaultKeyHeader,
    NoteDekHeader,
    RecoveryKey
);

#[cfg(test)]
mod tests {
    use super::Credential::{Device, Passphrase, Recovery};
    use super::VaultError::{AuthenticationFailed, InvalidArgument, VaultLocked};
    use super::*;

    const PASS: &str = "secret-phrase";
    const NEW: &str = "Parola12";
    const KEY: &[u8; 32] = &[137; 32];
    const CHUNK: ContentKind = ContentKind::Chunk;

    fn created() -> (VaultSession, RecoveryKey) {
        let mut v = VaultSession::default();
        let recovery = v.create(PASS).unwrap();
        (v, recovery)
    }

    #[test]
    fn vault_rotation_is_atomic_and_preserves_access() {
        let (mut v, r) = created();
        let original = v.header().unwrap().to_bytes();
        let device = v.device_envelope(KEY).unwrap();
        let device = DeviceEnvelope::from_bytes(&device.to_bytes()).unwrap();
        let note = v.wrap_new_note_dek("a").unwrap();
        let data = v.encrypt(&note, "a", CHUNK, b"old").unwrap();
        assert_eq!(v.create(PASS).unwrap_err(), InvalidArgument);
        assert_eq!(v.unlock(Passphrase(PASS)), Err(InvalidArgument));
        assert_eq!(
            v.change_passphrase(Device(KEY, &device), NEW),
            Err(InvalidArgument)
        );
        assert_eq!(
            v.change_passphrase(Passphrase("wrong"), NEW),
            Err(AuthenticationFailed)
        );
        assert_eq!(original, v.header().unwrap().to_bytes());
        v.change_passphrase(Passphrase(PASS), NEW).unwrap();
        assert_eq!(v.status(), VaultStatus::Unlocked);
        let changed = v.header().unwrap().to_bytes();
        assert_ne!(original[18..50], changed[18..50]);
        assert_ne!(original[50..62], changed[50..62]);
        assert_eq!(original[110..202], changed[110..202]);
        v.lock();
        assert_eq!(v.unlock(Passphrase(PASS)), Err(AuthenticationFailed));
        for credential in [
            Passphrase(NEW),
            Recovery(r.as_bytes()),
            Device(KEY, &device),
        ] {
            v.unlock(credential).unwrap();
            assert_eq!(
                v.decrypt(&note, "a", CHUNK, &data).unwrap().as_slice(),
                b"old"
            );
            v.lock();
        }
        v.change_passphrase(Recovery(r.as_bytes()), PASS).unwrap();
        assert_eq!(v.status(), VaultStatus::Locked);
        v.unlock(Passphrase(PASS)).unwrap();
    }

    #[test]
    fn vault_lock_revokes_every_access_path() {
        let (mut v, _) = created();
        let note = v.wrap_new_note_dek("a").unwrap();
        let data = v.encrypt(&note, "a", CHUNK, b"").unwrap();
        let device = v.device_envelope(KEY).unwrap();
        let other = created().0.device_envelope(KEY).unwrap();
        v.lock();
        v.lock();
        assert_eq!(v.unlock(Device(KEY, &other)), Err(AuthenticationFailed));
        assert_eq!(
            v.unlock(Device(&[0; 32], &device)),
            Err(AuthenticationFailed)
        );
        assert_eq!(v.unlock(Recovery(&[0; 24])), Err(AuthenticationFailed));
        assert_eq!(v.unlock(Recovery(&[])), Err(InvalidArgument));
        assert_eq!(v.unlock(Device(&[], &device)), Err(InvalidArgument));
        assert_eq!(v.status(), VaultStatus::Locked);
        assert_eq!(v.device_envelope(KEY).unwrap_err(), VaultLocked);
        assert_eq!(v.wrap_new_note_dek("b").unwrap_err(), VaultLocked);
        assert_eq!(v.encrypt(&note, "a", CHUNK, b"").unwrap_err(), VaultLocked);
        assert_eq!(
            v.decrypt(&note, "a", CHUNK, &data).unwrap_err(),
            VaultLocked
        );
        v.unlock(Device(KEY, &device)).unwrap();
        v.set_timeout_ms(0).unwrap();
        assert_eq!(v.status(), VaultStatus::Locked);
        v.unlock(Passphrase(PASS)).unwrap();
        assert_eq!(v.status(), VaultStatus::Locked);
    }

    #[test]
    fn vault_debug_excludes_secrets() {
        fn assert_wiped<T: zeroize::ZeroizeOnDrop>() {}
        assert_wiped::<Key>();
        let (mut v, r) = created();
        let device = v.device_envelope(KEY).unwrap();
        for credential in [
            Passphrase(PASS),
            Recovery(r.as_bytes()),
            Device(KEY, &device),
        ] {
            let text = format!("{v:?}{r:?}{credential:?}{device:?}{:?}", v.header());
            for secret in [
                PASS.to_owned(),
                format!("{KEY:?}"),
                format!("{:?}", r.as_bytes()),
            ] {
                assert!(!text.contains(&secret));
            }
        }
    }

    fn corrupt(mut bytes: Vec<u8>, mut check: impl FnMut(&[u8])) {
        for i in 0..bytes.len() {
            bytes[i] ^= 1;
            check(&bytes);
            bytes[i] ^= 1;
        }
    }

    #[test]
    fn vault_rejects_each_modified_byte() {
        let (mut v, _) = created();
        let note = v.wrap_new_note_dek("a").unwrap();
        let data = v.encrypt(&note, "a", CHUNK, b"secret").unwrap();
        let device = v.device_envelope(KEY).unwrap();
        corrupt(data.clone(), |bad| {
            assert!(v.decrypt(&note, "a", CHUNK, bad).is_err());
        });
        corrupt(note.to_bytes(), |bad| {
            if let Ok(h) = NoteDekHeader::from_bytes(bad) {
                assert!(v.decrypt(&h, "a", CHUNK, &data).is_err());
            }
        });
        v.lock();
        corrupt(device.to_bytes(), |bad| {
            if let Ok(d) = DeviceEnvelope::from_bytes(bad) {
                assert!(v.unlock(Device(KEY, &d)).is_err());
            }
        });
        corrupt(v.header().unwrap().to_bytes(), |bad| {
            if let Ok(h) = VaultKeyHeader::from_bytes(bad) {
                assert!(VaultSession::from_header(h)
                    .unlock(Passphrase(PASS))
                    .is_err());
            }
        });
    }

    #[test]
    fn vault_rejects_invalid_lengths_and_costs_before_derivation() {
        let (v, _) = created();
        let mut bytes = v.header().unwrap().to_bytes();
        for i in 0..bytes.len() {
            assert!(VaultKeyHeader::from_bytes(&bytes[..i]).is_err());
        }
        for start in [6, 10, 14] {
            for value in [0, 255] {
                let mut bad = bytes.clone();
                bad[start..start + 4].fill(value);
                assert!(VaultKeyHeader::from_bytes(&bad).is_err());
            }
        }
        bytes.resize(1 << 20, 0);
        assert!(VaultKeyHeader::from_bytes(&bytes).is_err());
        assert!(DeviceEnvelope::from_bytes(&bytes).is_err());
        assert!(NoteDekHeader::from_bytes(&bytes).is_err());
    }

    #[test]
    fn vault_aad_nonce_and_note_isolation() {
        let (mut v, _) = created();
        let note = v.wrap_new_note_dek("a").unwrap();
        let note = NoteDekHeader::from_bytes(&note.to_bytes()).unwrap();
        let second = v.wrap_new_note_dek("a").unwrap();
        let data = v.encrypt(&note, "a", CHUNK, b"text").unwrap();
        assert_eq!(
            v.decrypt(&note, "b", CHUNK, &data).unwrap_err(),
            AuthenticationFailed
        );
        assert_eq!(
            v.decrypt(&second, "a", CHUNK, &data).unwrap_err(),
            AuthenticationFailed
        );
        for kind in [
            ContentKind::BaseNote,
            ContentKind::Page,
            ContentKind::Attachment,
            ContentKind::Title,
            ContentKind::Template,
            ContentKind::Backup,
            ContentKind::Recovery,
        ] {
            assert_eq!(
                v.decrypt(&note, "a", kind, &data).unwrap_err(),
                AuthenticationFailed
            );
        }
        let mut nonces = std::collections::HashSet::new();
        for _ in 0..128 {
            let sealed = v.encrypt(&note, "a", CHUNK, b"text").unwrap();
            assert!(nonces.insert(sealed[6..18].to_vec()));
        }
    }
}
