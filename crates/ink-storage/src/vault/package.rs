use super::{ContentKind, NoteDekHeader, VaultError, VaultSession};
use ink_doc::{ContentSealer, DocError, RecordKind, SealedPackage};
use std::path::Path;

struct NoteSealer<'a> {
    vault: &'a mut VaultSession,
    note: NoteDekHeader,
    id: String,
}

impl From<VaultError> for DocError {
    fn from(e: VaultError) -> Self {
        match e {
            VaultError::MalformedEnvelope => DocError::CorruptPackage,
            _ => DocError::CryptoAuthFailed,
        }
    }
}
impl From<RecordKind> for ContentKind {
    fn from(kind: RecordKind) -> Self {
        match kind {
            RecordKind::BaseNote => Self::BaseNote,
            RecordKind::Page => Self::Page,
            RecordKind::Chunk => Self::Chunk,
            RecordKind::Attachment => Self::Attachment,
        }
    }
}

impl ContentSealer for NoteSealer<'_> {
    fn document_id(&self) -> &str {
        &self.id
    }
    fn header(&self) -> Vec<u8> {
        self.note.to_bytes()
    }
    fn seal(&mut self, kind: RecordKind, bytes: &[u8]) -> Result<Vec<u8>, DocError> {
        self.vault
            .encrypt(&self.note, &self.id, kind.into(), bytes)
            .map_err(Into::into)
    }
    fn open(&mut self, kind: RecordKind, bytes: &[u8]) -> Result<Vec<u8>, DocError> {
        let mut plain = self
            .vault
            .decrypt(&self.note, &self.id, kind.into(), bytes)?;
        Ok(std::mem::take(&mut *plain))
    }
}

impl VaultSession {
    /// Allocate a fresh DEK before the first generation is staged.
    pub fn new_package(&mut self, root: &Path, id: &str) -> Result<SealedPackage<'_>, DocError> {
        SealedPackage::new(root, || {
            let note = self.wrap_new_note_dek(id)?;
            Ok(Box::new(NoteSealer {
                vault: self,
                note,
                id: id.into(),
            }))
        })
    }

    /// Use the workspace document ID, never an ID supplied by the untrusted header.
    pub fn open_package(&mut self, root: &Path, id: &str) -> Result<SealedPackage<'_>, DocError> {
        let note = NoteDekHeader::from_bytes(&SealedPackage::header(root, id)?.1)?;
        note.open(self.mek()?, id)?;
        SealedPackage::open(
            root,
            Box::new(NoteSealer {
                vault: self,
                note,
                id: id.into(),
            }),
        )
    }
}
