use super::{Key, Result, VaultError};
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{AeadInPlace, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Tag};
use zeroize::Zeroizing;

const PREFIX: &[u8; 6] = b"INKE\x01\x00";

#[derive(Debug, Clone, Copy)]
pub enum ContentKind {
    Chunk,
    Title,
    Template,
    BaseNote,
    Page,
    Attachment,
    Backup,
    Recovery,
}

impl ContentKind {
    fn aad(self, doc_id: &str) -> String {
        let kind = match self {
            Self::Chunk => "chunk",
            Self::Title => "title",
            Self::Template => "template",
            Self::BaseNote => "basenote",
            Self::Page => "page",
            Self::Attachment => "attachment",
            Self::Backup => "backup",
            Self::Recovery => "recovery",
        };
        format!("inkforge:{kind}:v1:{doc_id}")
    }
}

pub(super) fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    OsRng
        .try_fill_bytes(&mut *bytes)
        .map_err(|_| VaultError::CryptoUnavailable)?;
    Ok(bytes)
}

pub(super) fn seal(key: &Key, aad: &[u8], data: &mut [u8]) -> Result<([u8; 12], [u8; 16])> {
    let nonce = *random()?;
    let tag = ChaCha20Poly1305::new((&**key).into())
        .encrypt_in_place_detached((&nonce).into(), aad, data)
        .map_err(|_| VaultError::CryptoUnavailable)?;
    Ok((nonce, tag.into()))
}

pub(super) fn open(
    key: &Key,
    aad: &[u8],
    nonce: &[u8; 12],
    data: &mut [u8],
    tag: &[u8; 16],
) -> Result<()> {
    ChaCha20Poly1305::new((&**key).into())
        .decrypt_in_place_detached(nonce.into(), aad, data, Tag::from_slice(tag))
        .map_err(|_| VaultError::AuthenticationFailed)
}

pub(super) fn encrypt(key: &Key, id: &str, kind: ContentKind, plain: &[u8]) -> Result<Vec<u8>> {
    let mut body = Zeroizing::new(plain.to_vec());
    let (nonce, tag) = seal(key, kind.aad(id).as_bytes(), &mut body)?;
    Ok([PREFIX.as_slice(), &nonce, &body, &tag].concat())
}

pub(super) fn decrypt(
    key: &Key,
    id: &str,
    kind: ContentKind,
    input: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let (nonce, rest) = input
        .strip_prefix(PREFIX)
        .and_then(<[_]>::split_first_chunk::<12>)
        .ok_or(VaultError::MalformedEnvelope)?;
    let (body, tag) = rest
        .split_last_chunk::<16>()
        .ok_or(VaultError::MalformedEnvelope)?;
    let mut plain = Zeroizing::new(body.to_vec());
    open(key, kind.aad(id).as_bytes(), nonce, &mut plain, tag)?;
    Ok(plain)
}

#[cfg(test)]
#[test]
fn vault_chunk_aad_matches_wire_contract() {
    let key = random().unwrap();
    let data = encrypt(&key, "a", ContentKind::Chunk, b"test").unwrap();
    let (nonce, body) = data[6..].split_first_chunk().unwrap();
    let (cipher, tag) = body.split_last_chunk().unwrap();
    let mut plain = cipher.to_vec();
    assert!(open(&key, b"inkforge:chunk:v1:b", nonce, &mut plain, tag).is_err());
    open(&key, b"inkforge:chunk:v1:a", nonce, &mut plain, tag).unwrap();
    assert_eq!(plain, b"test");
}
