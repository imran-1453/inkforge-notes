//! V1 integers are little endian. All wrapped keys are nonce || ciphertext || tag.
use super::{aead, kdf};
use super::{Key, Result, VaultError};

const VAULT: &[u8; 6] = b"INKV\x01\x00";
const NOTE: &[u8; 8] = b"INKD\x01\x00\x00\x00";
const DEVICE: &[u8; 6] = b"INKL\x01\x00";
const PASS_AAD: &[u8] = b"inkforge:vault:mek:v1";
const RECOVERY_AAD: &[u8] = b"inkforge:vault:recovery:v1";
const DEVICE_AAD: &[u8] = b"inkforge:vault:device:v1";
const MAX_ID: usize = 256;

fn take<const N: usize>(src: &mut &[u8]) -> Result<[u8; N]> {
    let (value, rest) = src
        .split_first_chunk()
        .ok_or(VaultError::MalformedEnvelope)?;
    *src = rest;
    Ok(*value)
}

#[derive(Clone)]
struct Wrapped {
    nonce: [u8; 12],
    ciphertext: [u8; 32],
    tag: [u8; 16],
}

impl Wrapped {
    fn new(kek: &Key, key: &Key, aad: &[u8]) -> Result<Self> {
        let mut body = key.clone();
        let (nonce, tag) = aead::seal(kek, aad, &mut *body)?;
        Ok(Self {
            nonce,
            ciphertext: *body,
            tag,
        })
    }

    fn unwrap(&self, kek: &Key, aad: &[u8]) -> Result<Key> {
        let mut body = Key::new(self.ciphertext);
        aead::open(kek, aad, &self.nonce, &mut *body, &self.tag)?;
        Ok(body)
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.nonce);
        out.extend(self.ciphertext);
        out.extend(self.tag);
    }

    fn read(src: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            nonce: take(src)?,
            ciphertext: take(src)?,
            tag: take(src)?,
        })
    }
}

#[derive(Clone)]
struct Slot {
    salt: [u8; 32],
    wrapped: Wrapped,
}

impl Slot {
    fn new(secret: &[u8], mek: &Key, aad: &[u8]) -> Result<Self> {
        let salt = *aead::random()?;
        let wrapped = Wrapped::new(&kdf::derive(secret, &salt)?, mek, aad)?;
        Ok(Self { salt, wrapped })
    }

    fn read(src: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            salt: take(src)?,
            wrapped: Wrapped::read(src)?,
        })
    }
}

/// INKV v1: prefix, Argon2 profile, password and recovery slots, integrity nonce and tag.
#[derive(Clone)]
pub struct VaultKeyHeader {
    password: Slot,
    recovery: Slot,
    nonce: [u8; 12],
    tag: [u8; 16],
}

impl VaultKeyHeader {
    pub(super) fn new(pass: &str, recovery: &[u8], mek: &Key) -> Result<Self> {
        let slot = Slot::new(recovery, mek, RECOVERY_AAD)?;
        Self::wrap(pass, slot, mek)
    }

    fn wrap(pass: &str, recovery: Slot, mek: &Key) -> Result<Self> {
        let password = Slot::new(pass.as_bytes(), mek, PASS_AAD)?;
        let mut header = Self {
            password,
            recovery,
            nonce: [0; 12],
            tag: [0; 16],
        };
        // Authenticate both slots even when only one credential is supplied.
        (header.nonce, header.tag) = aead::seal(mek, &header.body(), &mut [])?;
        Ok(header)
    }

    pub(super) fn rewrap(&self, pass: &str, mek: &Key) -> Result<Self> {
        Self::wrap(pass, self.recovery.clone(), mek)
    }

    pub(super) fn pass_key(&self, pass: &str) -> Result<Key> {
        let kek = kdf::derive(pass.as_bytes(), &self.password.salt)?;
        self.password.wrapped.unwrap(&kek, PASS_AAD)
    }

    pub(super) fn recovery_key(&self, secret: &[u8]) -> Result<Key> {
        if secret.len() != 24 {
            return Err(VaultError::InvalidArgument);
        }
        let kek = kdf::derive(secret, &self.recovery.salt)?;
        self.recovery.wrapped.unwrap(&kek, RECOVERY_AAD)
    }

    pub(super) fn verify(&self, mek: &Key) -> Result<()> {
        aead::open(mek, &self.body(), &self.nonce, &mut [], &self.tag)
    }

    fn body(&self) -> Vec<u8> {
        let mut out = VAULT.to_vec();
        out.extend(kdf::profile());
        for slot in [&self.password, &self.recovery] {
            out.extend(slot.salt);
            slot.wrapped.write(&mut out);
        }
        out
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.body();
        out.extend(self.nonce);
        out.extend(self.tag);
        out
    }

    /// Structural validation only. Unlock authenticates the entire header.
    pub fn from_bytes(input: &[u8]) -> Result<Self> {
        if input.len() != 230 {
            return Err(VaultError::MalformedEnvelope);
        }
        let mut src = input
            .strip_prefix(VAULT)
            .and_then(|s| s.strip_prefix(&kdf::profile()))
            .ok_or(VaultError::MalformedEnvelope)?;
        let password = Slot::read(&mut src)?;
        let recovery = Slot::read(&mut src)?;
        if password.salt == recovery.salt || password.wrapped.nonce == recovery.wrapped.nonce {
            return Err(VaultError::MalformedEnvelope);
        }
        Ok(Self {
            password,
            recovery,
            nonce: take(&mut src)?,
            tag: take(&mut src)?,
        })
    }
}

/// Device-local envelope, excluded from the portable INKV header.
pub struct DeviceEnvelope(Wrapped);

impl DeviceEnvelope {
    pub(super) fn new(key: &Key, mek: &Key) -> Result<Self> {
        Wrapped::new(key, mek, DEVICE_AAD).map(Self)
    }

    pub(super) fn open(&self, key: &Key) -> Result<Key> {
        self.0.unwrap(key, DEVICE_AAD)
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = DEVICE.to_vec();
        self.0.write(&mut out);
        out
    }

    pub fn from_bytes(input: &[u8]) -> Result<Self> {
        let mut src = input
            .strip_prefix(DEVICE)
            .filter(|s| s.len() == 60)
            .ok_or(VaultError::MalformedEnvelope)?;
        Wrapped::read(&mut src).map(Self)
    }
}

/// INKD, key version (u32), wrapped DEK, then a bounded UTF-8 document ID.
pub struct NoteDekHeader {
    id: String,
    wrapped: Wrapped,
}

impl NoteDekHeader {
    pub(super) fn new(mek: &Key, id: &str) -> Result<Self> {
        if id.is_empty() || id.len() > MAX_ID {
            return Err(VaultError::InvalidArgument);
        }
        let wrapped = Wrapped::new(
            mek,
            &aead::random()?,
            format!("inkforge:vault:dek:v1:{id}").as_bytes(),
        )?;
        Ok(Self {
            id: id.to_owned(),
            wrapped,
        })
    }

    pub(super) fn open(&self, mek: &Key, id: &str) -> Result<Key> {
        if self.id != id {
            return Err(VaultError::AuthenticationFailed);
        }
        self.wrapped
            .unwrap(mek, format!("inkforge:vault:dek:v1:{id}").as_bytes())
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = NOTE.to_vec();
        self.wrapped.write(&mut out);
        out.extend(self.id.as_bytes());
        out
    }

    pub fn from_bytes(input: &[u8]) -> Result<Self> {
        let mut src = input
            .strip_prefix(NOTE)
            .filter(|s| (61..=60 + MAX_ID).contains(&s.len()))
            .ok_or(VaultError::MalformedEnvelope)?;
        let wrapped = Wrapped::read(&mut src)?;
        let id = std::str::from_utf8(src).map_err(|_| VaultError::MalformedEnvelope)?;
        Ok(Self {
            id: id.to_owned(),
            wrapped,
        })
    }
}
