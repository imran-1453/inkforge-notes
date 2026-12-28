//! Clean-room `.lnote` (`packageV2`) document container, compact binary stroke codec & Undo/Redo.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/05_document_format_storage_and_undo.md` (`T-024`..`T-026`).

pub mod atomic_io;
pub mod basenote;
pub mod chunk_store;
pub mod codec;
pub mod error;
pub mod format;
pub mod manifest;
pub mod packager;
pub mod page;
pub mod path_guard;
pub mod recovery;
pub mod undo;
pub mod zip_envelope;

pub use basenote::{BaseNote, BaseNoteMeta, DocumentKind, PageOrderEntry, ScrollState};
pub use codec::{
    decode_stroke_points_inks, decode_strokes_inkb, decode_strokes_zstd, encode_stroke_points_inks,
    encode_strokes_inkb, encode_strokes_zstd, BrushKind, ChannelMask, CodecError, InkbBatchHeader,
    InksStrokeHeader, StrokePoint, StrokeRecord, BRUSH_FLAGS_RESERVED_MASK, DEFAULT_ZSTD_LEVEL,
    INKB_BATCH_VERSION, INKB_BATCH_VERSION_V1, INKB_BATCH_VERSION_V2, INKB_MAGIC,
    INKS_CODEC_VERSION, INKS_MAGIC, MAX_DECOMPRESSED_BLOB_BYTES, MAX_POINTS_PER_STROKE,
    MAX_STROKES_PER_BLOB,
};
pub use error::DocError;
pub use format::OnDiskFormat;
pub use manifest::{
    DocId, LayerId, LnoteManifest, PackageManifest, PageId, Sha256Hex, StrokeId,
    CURRENT_FORMAT_VERSION, FORMAT_ID, FORMAT_VERSION, MAX_READABLE_FORMAT_VERSION,
    MIN_READER_VERSION, MIN_WRITER_READER_VERSION, VAULT_READER,
};
pub use packager::sealed::{ContentSealer, RecordKind, SealedPackage};
pub use packager::{LnotePackager, SaveCrashPoint};
pub use page::{LayerRecord, PackageHealthReport, PageRecord, PdfPagePointer};
pub use undo::{
    apply_affine_to_stroke, apply_command_forward, apply_command_inverse, can_coalesce,
    coalesce_into, compose_affine, load_page_snapshot, store_page_snapshot, union_dirty_rect,
    Affine2D, ArenaSlotId, HlcTimestamp, InMemoryDocument, InMemoryLayer, InMemoryPage,
    InMemoryStroke, OpId, PayloadArena, RecolorChange, TransactionBuilder, TransactionLabel,
    UndoCommand, UndoEngine, UndoEvent, UndoHistory, UndoTransaction,
    ARENA_COMPACTION_MIN_SLAB_BYTES, DEFAULT_COALESCE_WINDOW_MS, DEFAULT_MAX_TRANSACTIONS,
    DEFAULT_UNDO_BUDGET_BYTES, SINGLE_TX_HARD_CAP_BYTES,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PackageManifest {
        PackageManifest {
            format: FORMAT_ID.to_string(),
            format_version: FORMAT_VERSION,
            min_reader: MIN_READER_VERSION,
            writer_version: "1.0.0".to_string(),
            document_id: "01JABCDEF1234567890ABCDEFG".to_string(),
            written_at: "2026-04-20T12:34:56Z".to_string(),
            page_count: 12,
            pdf_count: 1,
            audio_count: 2,
            encrypted_vault: false,
            schema_checksum: None,
            active_generation: None,
        }
    }

    #[test]
    fn min_reader_gate_blocks_outdated_clients() {
        let manifest = sample_manifest();
        assert!(!manifest.is_readable_by(1));
        assert!(manifest.is_readable_by(2));
    }

    #[test]
    fn manifest_serializes_to_contracts_camel_case_json() {
        let manifest = sample_manifest();
        let value = serde_json::to_value(&manifest).expect("manifest should serialize to JSON");

        assert_eq!(value["format"], FORMAT_ID);
        assert_eq!(value["formatVersion"], 2);
        assert_eq!(value["minReader"], 2);
        assert_eq!(value["writerVersion"], "1.0.0");
        assert_eq!(value["documentId"], "01JABCDEF1234567890ABCDEFG");
        assert_eq!(value["writtenAt"], "2026-04-20T12:34:56Z");
        assert_eq!(value["pageCount"], 12);
        assert_eq!(value["pdfCount"], 1);
        assert_eq!(value["audioCount"], 2);
        assert_eq!(value["encryptedVault"], false);
        assert!(value.get("schemaChecksum").is_none());
        assert!(value.get("activeGeneration").is_none());

        let roundtrip: LnoteManifest =
            serde_json::from_value(value).expect("manifest JSON should round-trip");
        assert_eq!(roundtrip, manifest);
    }
}
