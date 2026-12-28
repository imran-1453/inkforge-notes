use super::{Key, Result, VaultError};
use argon2::{Algorithm, Argon2, Params, Version};

// V1 accepts exactly one cost profile. Only the unit-test binary uses less memory.
#[cfg(not(test))]
const MEMORY_KIB: u32 = 65_536;
#[cfg(test)]
const MEMORY_KIB: u32 = 32;
const PASSES: u32 = 3;
const LANES: u32 = 4;

pub(super) fn profile() -> [u8; 12] {
    let mut bytes = [0; 12];
    bytes[..4].copy_from_slice(&MEMORY_KIB.to_le_bytes());
    bytes[4..8].copy_from_slice(&PASSES.to_le_bytes());
    bytes[8..].copy_from_slice(&LANES.to_le_bytes());
    bytes
}

pub(super) fn derive(secret: &[u8], salt: &[u8; 32]) -> Result<Key> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(32))
        .map_err(|_| VaultError::CryptoUnavailable)?;
    let mut key = Key::default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(secret, salt, &mut *key)
        .map_err(|_| VaultError::CryptoUnavailable)?;
    Ok(key)
}

pub(super) fn validate(pass: &str) -> Result<()> {
    let mut classes = [false; 4];
    for c in pass.chars() {
        classes[0] |= c.is_lowercase();
        classes[1] |= c.is_uppercase();
        classes[2] |= c.is_numeric();
        classes[3] |= !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control();
    }
    if pass.chars().count() < 8 || classes.into_iter().filter(|b| *b).count() < 2 {
        return Err(VaultError::WeakPassphrase);
    }
    Ok(())
}
