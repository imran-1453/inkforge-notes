use super::{aead, kdf};
use super::{DeviceEnvelope, Key, NoteDekHeader, Result, VaultError, VaultKeyHeader};
use aead::ContentKind;
use std::fmt;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultStatus {
    NotCreated,
    Locked,
    Unlocked,
}

/// Returned only at creation. Drop as soon as local presentation closes.
pub struct RecoveryKey(Zeroizing<[u8; 24]>);

impl RecoveryKey {
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 24] {
        &self.0
    }
}

#[derive(Clone, Copy)]
pub enum Credential<'a> {
    Passphrase(&'a str),
    Recovery(&'a [u8]),
    Device(&'a [u8], &'a DeviceEnvelope),
}

fn device_key(bytes: &[u8]) -> Result<Key> {
    if bytes.len() != 32 {
        return Err(VaultError::InvalidArgument);
    }
    let mut key = Key::default();
    key.copy_from_slice(bytes);
    Ok(key)
}

/// Share one session across windows. Call lock on backgrounding and the timer
/// deadline. Access also checks elapsed time, independent of timer delivery.
pub struct VaultSession {
    header: Option<VaultKeyHeader>,
    unlocked: Option<(Key, Instant)>,
    timeout: Duration,
}

impl fmt::Debug for VaultSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultSession")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Default for VaultSession {
    fn default() -> Self {
        Self {
            header: None,
            unlocked: None,
            timeout: Duration::from_secs(300),
        }
    }
}

impl VaultSession {
    #[must_use]
    pub fn from_header(header: VaultKeyHeader) -> Self {
        Self {
            header: Some(header),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn header(&self) -> Option<&VaultKeyHeader> {
        self.header.as_ref()
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.unlocked.as_ref()?.1.checked_add(self.timeout)
    }

    /// Record successful foreground work without consuming an expired snapshot key.
    pub fn record_activity(&mut self) -> Result<Instant> {
        let now = Instant::now();
        if self.deadline().is_none_or(|deadline| now >= deadline) {
            return Err(VaultError::VaultLocked);
        }
        let deadline = now
            .checked_add(self.timeout)
            .ok_or(VaultError::VaultLocked)?;
        self.unlocked.as_mut().ok_or(VaultError::VaultLocked)?.1 = now;
        Ok(deadline)
    }

    /// Admit one operation before expiry. The workspace checks again before
    /// publishing its result. Leave an expired key only for the final snapshot.
    pub fn finish_io<T, E: From<VaultError>>(
        &mut self,
        io: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        if self.deadline().is_none_or(|d| Instant::now() >= d) {
            return Err(VaultError::VaultLocked.into());
        }
        let mut scoped = std::mem::take(self);
        let timeout = std::mem::replace(&mut scoped.timeout, Duration::MAX);
        let result = io(&mut scoped);
        scoped.timeout = timeout;
        *self = scoped;
        result
    }

    /// Consume the session for the final encrypted recovery write. Even a
    /// failed write drops the key before the caller resumes.
    pub fn lock_after(mut self, snapshot: impl FnOnce(&mut Self)) {
        self.timeout = Duration::MAX;
        snapshot(&mut self);
    }

    pub fn status(&mut self) -> VaultStatus {
        if self
            .unlocked
            .as_ref()
            .is_some_and(|(_, start)| start.elapsed() >= self.timeout)
        {
            self.lock();
        }
        if self.unlocked.is_some() {
            VaultStatus::Unlocked
        } else if self.header.is_some() {
            VaultStatus::Locked
        } else {
            VaultStatus::NotCreated
        }
    }

    pub fn set_timeout_ms(&mut self, ms: u64) -> Result<()> {
        if ms > 300_000 {
            return Err(VaultError::InvalidArgument);
        }
        self.status();
        self.timeout = Duration::from_millis(ms);
        self.status();
        Ok(())
    }

    fn activate(&mut self, mek: Key) {
        self.unlocked = Some((mek, Instant::now()));
        self.status();
    }

    pub fn create(&mut self, pass: &str) -> Result<RecoveryKey> {
        if self.header.is_some() {
            return Err(VaultError::InvalidArgument);
        }
        kdf::validate(pass)?;
        let mek = aead::random()?;
        let recovery = RecoveryKey(aead::random()?);
        self.header = Some(VaultKeyHeader::new(pass, recovery.as_bytes(), &mek)?);
        self.activate(mek);
        Ok(recovery)
    }

    fn authenticate(&self, credential: Credential<'_>) -> Result<Key> {
        let header = self.header().ok_or(VaultError::InvalidArgument)?;
        let mek = match credential {
            Credential::Passphrase(pass) => header.pass_key(pass)?,
            Credential::Recovery(secret) => header.recovery_key(secret)?,
            Credential::Device(bytes, envelope) => envelope.open(&device_key(bytes)?)?,
        };
        header.verify(&mek)?;
        Ok(mek)
    }

    pub fn unlock(&mut self, credential: Credential<'_>) -> Result<()> {
        if self.status() != VaultStatus::Locked {
            return Err(VaultError::InvalidArgument);
        }
        let mek = self.authenticate(credential)?;
        self.activate(mek);
        Ok(())
    }

    pub fn lock(&mut self) {
        self.unlocked = None;
    }

    /// Replace the in-memory header only after all fallible operations succeed.
    /// The storage owner must persist the updated header atomically.
    pub fn change_passphrase(&mut self, current: Credential<'_>, new: &str) -> Result<()> {
        if matches!(current, Credential::Device(..)) {
            return Err(VaultError::InvalidArgument);
        }
        kdf::validate(new)?;
        let mek = self.authenticate(current)?;
        let header = self.header().ok_or(VaultError::InvalidArgument)?;
        self.header = Some(header.rewrap(new, &mek)?);
        Ok(())
    }

    pub(super) fn mek(&mut self) -> Result<&Key> {
        self.status();
        self.unlocked
            .as_ref()
            .map(|(key, _)| key)
            .ok_or(VaultError::VaultLocked)
    }

    pub fn device_envelope(&mut self, key: &[u8]) -> Result<DeviceEnvelope> {
        DeviceEnvelope::new(&device_key(key)?, self.mek()?)
    }

    pub fn wrap_new_note_dek(&mut self, doc_id: &str) -> Result<NoteDekHeader> {
        NoteDekHeader::new(self.mek()?, doc_id)
    }

    /// Compress chunks before calling this method.
    pub fn encrypt(
        &mut self,
        note: &NoteDekHeader,
        doc_id: &str,
        kind: ContentKind,
        plain: &[u8],
    ) -> Result<Vec<u8>> {
        aead::encrypt(&note.open(self.mek()?, doc_id)?, doc_id, kind, plain)
    }

    pub fn decrypt(
        &mut self,
        note: &NoteDekHeader,
        doc_id: &str,
        kind: ContentKind,
        input: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        let plain = aead::decrypt(&note.open(self.mek()?, doc_id)?, doc_id, kind, input)?;
        self.mek()?;
        Ok(plain)
    }
}
