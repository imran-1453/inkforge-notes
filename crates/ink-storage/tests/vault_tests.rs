use ink_storage::vault::{
    ContentKind, Credential, VaultError, VaultKeyHeader, VaultSession, VaultStatus,
};

#[test]
fn vault_real_argon2id_chacha20_roundtrip() {
    let mut vault = VaultSession::default();
    let pass = "not-a-real-passphrase7";
    let recovery = vault.create(pass).unwrap();
    assert_eq!(recovery.as_bytes().len(), 24);
    let bytes = vault.header().unwrap().to_bytes();
    assert_eq!(&bytes[..6], b"INKV\x01\x00");
    assert_eq!(&bytes[6..18], &[0, 0, 1, 0, 3, 0, 0, 0, 4, 0, 0, 0]);
    let note = vault.wrap_new_note_dek("doc").unwrap();
    let plain = vec![0x27; 65536];
    let sealed = vault
        .encrypt(&note, "doc", ContentKind::Chunk, &plain)
        .unwrap();
    assert_eq!(&sealed[..6], b"INKE\x01\x00");
    assert!(!sealed.windows(32).any(|w| w == &plain[..32]));
    vault.lock();
    let mut loaded = VaultSession::from_header(VaultKeyHeader::from_bytes(&bytes).unwrap());
    assert_eq!(loaded.status(), VaultStatus::Locked);
    loaded.unlock(Credential::Passphrase(pass)).unwrap();
    assert_eq!(
        *loaded
            .decrypt(&note, "doc", ContentKind::Chunk, &sealed)
            .unwrap(),
        plain
    );
}

#[test]
fn vault_weak_passphrase_rejected_before_kdf() {
    for pass in ["1234567", "abcdefgh", "Üç1", "12345678", "!@#$%^&*"] {
        let mut vault = VaultSession::default();
        assert_eq!(vault.create(pass).unwrap_err(), VaultError::WeakPassphrase);
        assert_eq!(vault.status(), VaultStatus::NotCreated);
    }
}
