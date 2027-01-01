import CoreGraphics
import Foundation
import InkColdBridge
import InkCoreFFI
import os

// UniFFI 0.28 does not emit Sendable for objects. Rust's DocumentSession is Send + Sync.
// Only expose the thread-safe PDF operations here, without transferring any generated records.
private final class PdfSession: @unchecked Sendable {
    private let session: DocumentSession

    init(_ session: DocumentSession) { self.session = session }

    func createPdfNote(
        title: String,
        folderID: String?,
        pdfFileURL: URL,
        pages: [ImportedPdfPage]
    ) async throws -> WorkspaceNote {
        try Task.checkCancellation()
        let specs = pages.map {
            PdfPageSpecRecord(widthPt: $0.widthPt, heightPt: $0.heightPt, rotationDeg: $0.rotationDeg)
        }
        return try mappingErrors {
            WorkspaceNote(try session.createDocumentFromPdf(
                title: title,
                folderId: folderID,
                pdfPath: pdfFileURL.path(percentEncoded: false),
                pages: specs
            ))
        }
    }

    func url(noteID: String, hash: String) async throws -> URL {
        try Task.checkCancellation()
        return try mappingErrors {
            let path: String
            do {
                path = try session.documentPdfPath(docId: noteID, pdfHash: hash)
            } catch ColdCoreError.InvalidArgument {
                _ = try session.openDocument(docId: noteID)
                path = try session.documentPdfPath(docId: noteID, pdfHash: hash)
            }

            return URL(fileURLWithPath: path)
        }
    }
}

/// The note library on disk: folders and notes in `meta.sqlite`, one `.lnote` package per note.
///
/// Rust does the work and blocks while it does, so the actor has a queue of its own instead of a
/// thread of the shared pool.
actor RustNoteLibrary: NoteLibrary {
    private let queue = DispatchSerialQueue(label: "com.inkforge.notes.library", qos: .userInitiated)
    private let workspace: WorkspaceStore
    private let documents: DocumentSession
    private let pdfSession: PdfSession
    nonisolated let folder: URL
    nonisolated let pictures: NotePictures?
    private let forPictures: Bool
    private var pictureRevision: UInt64 = 0

    nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

    /// Opens the library in `folder`, or starts an empty one. Never call it on the main thread.
    init(folder: URL, pictures: NotePictures? = nil, forPictures: Bool = false) throws {
        // Not percent-encoded: the path contains "Application Support".
        let path = folder.path(percentEncoded: false)
        self.folder = folder
        self.pictures = pictures
        self.forPictures = forPictures
        workspace = try mappingErrors { try WorkspaceStore.open(workspaceDir: path) }
        documents = try mappingErrors { try DocumentSession.open(workspaceDir: path) }
        pdfSession = PdfSession(documents)
        // Once per app start, not each time a note is read for its picture.
        guard !forPictures else { return }
        do {
            try workspace.purgeExpiredTrash()
        } catch {
            Logger(subsystem: "com.inkforge.notes", category: "Trash")
                .error("Could not clean up expired notes: \(String(describing: error), privacy: .private)")
        }
    }

    // MARK: - Workspace

    func contents() async throws -> WorkspaceContents {
        let contents = try mappingErrors {
            WorkspaceContents(
                folders: try workspace.listFolders(includeTrashed: true).map(WorkspaceFolder.init),
                notes: try workspace.listDocuments(includeTrashed: true).map(WorkspaceNote.init)
            )
        }
        await reconcilePictures(contents.notes)
        return contents
    }

    func createNote(title: String, folderID: String?) throws -> WorkspaceNote {
        try mappingErrors {
            WorkspaceNote(try documents.createDocument(title: title, folderId: folderID))
        }
    }

    func renameNote(id: String, title: String) throws {
        try mappingErrors { try workspace.updateTitle(docId: id, newTitle: title) }
    }

    func moveNotes(ids: [String], toFolder folderID: String?) throws {
        try mappingErrors {
            _ = try workspace.moveDocumentsBatch(docIds: ids, targetFolderId: folderID)
        }
    }

    func reorderNote(id: String, after previousKey: String?, before nextKey: String?) throws -> String {
        try mappingErrors {
            try workspace.reorderDocument(docId: id, prevOrderKey: previousKey, nextOrderKey: nextKey)
        }
    }

    func setFavorite(id: String, _ isFavorite: Bool) throws {
        try mappingErrors { try workspace.setFavorite(docId: id, isFavorite: isFavorite) }
    }

    func trashNote(id: String) async throws {
        try mappingErrors { try workspace.softDeleteDocument(docId: id) }
        await refreshPictureEligibility()
    }

    func deletePermanently(ids: [String]) throws {
        try mappingErrors { try workspace.deleteTrashedDocuments(docIds: ids) }
    }

    func restoreNote(id: String) async throws {
        try mappingErrors { try workspace.restoreDocument(docId: id) }
        await refreshPictureEligibility()
    }

    func createFolder(name: String, parentID: String?, colorHex: String) throws -> WorkspaceFolder {
        try mappingErrors {
            WorkspaceFolder(
                try workspace.createFolder(name: name, parentId: parentID, colorHex: colorHex)
            )
        }
    }

    func reorderFolder(id: String, after previousKey: String?, before nextKey: String?) throws -> String {
        try mappingErrors {
            try workspace.reorderFolder(folderId: id, prevOrderKey: previousKey, nextOrderKey: nextKey)
        }
    }

    func trashFolder(id: String) async throws {
        try mappingErrors { try workspace.softDeleteFolder(folderId: id) }
        await refreshPictureEligibility()
    }

    func restoreFolder(id: String) async throws {
        try mappingErrors { try workspace.restoreFolder(folderId: id) }
        await refreshPictureEligibility()
    }

    // MARK: - Notes

    func openNote(id: String) throws -> any NoteDocument {
        do {
            let record = try documents.openDocument(docId: id)
            if forPictures, record.isVaultEncrypted || record.trashedAtMs != nil {
                throw NoteLibraryError.notFound
            }
        } catch ColdCoreError.InvalidArgument {
            // The ID is the only argument.
            throw NoteLibraryError.notFound
        } catch {
            throw NoteLibraryError(error)
        }
        return RustNoteDocument(
            id: id, pages: try mappingErrors { try pages(ofNote: id) }, library: self
        )
    }

    private func pages(ofNote id: String) throws -> [NotePage] {
        try documents.listPages(docId: id).map {
            NotePage(
                id: $0.pageId,
                size: CGSize(width: CGFloat($0.widthPt), height: CGFloat($0.heightPt)),
                // Paper that cannot be read is shown blank. The note itself must open.
                paper: $0.pdfPointer == nil ? (try? PaperTemplate(json: $0.templateSpecJson)) : nil,
                pdf: $0.pdfPointer.map { NotePdfPage(pdfHash: $0.pdfHash, pageIndex: Int($0.pageIndex)) }
            )
        }
    }

    private func reconcilePictures(_ notes: [WorkspaceNote]) async {
        guard let pictures else { return }
        pictureRevision += 1
        await pictures.reconcile(notes, revision: pictureRevision)
    }

    private func refreshPictureEligibility() async {
        guard pictures != nil else { return }
        let notes = try? workspace.listDocuments(includeTrashed: false).map(WorkspaceNote.init)
        if notes == nil {
            Logger(subsystem: "com.inkforge.notes", category: "NotePictures")
                .error("Could not refresh the list of notes allowed to have pictures")
        }
        await reconcilePictures(notes ?? [])
    }

    /// Locking the vault closes its notes in Rust. Once the vault is open again, the first call
    /// for a note that is still on screen opens it there again.
    private func reopening<Result>(_ noteID: String, _ body: () throws -> Result) throws -> Result {
        do {
            return try body()
        } catch ColdCoreError.InvalidArgument {
            _ = try documents.openDocument(docId: noteID)
            return try body()
        }
    }

    fileprivate func strokes(noteID: String, pageID: String) throws -> [StoredStroke] {
        try mappingErrors {
            try reopening(noteID) { try documents.readPageStrokes(docId: noteID, pageId: pageID) }
        }
        .map(StoredStroke.init)
    }

    fileprivate func setPaper(
        _ paper: PaperTemplate, scope: PaperTemplateScope, noteID: String, pageID: String, actorID: String
    ) throws -> [NotePage] {
        do {
            let json = try paper.json()
            try reopening(noteID) {
                _ = try documents.applyTemplate(
                    docId: noteID, pageId: pageID,
                    scope: scope == .allPages ? .allPages : .currentPage,
                    templateSpecJson: json, actorId: actorID
                )
            }
            _ = try documents.saveDocumentAtomic(docId: noteID)
            return try pages(ofNote: noteID)
        } catch {
            try? documents.discardPendingChanges(docId: noteID)
            throw NoteLibraryError(error)
        }
    }

    fileprivate func stepPaper(noteID: String, actorID: String, redo: Bool) throws -> [NotePage] {
        let result = try mappingErrors {
            try reopening(noteID) {
                if redo {
                    return try documents.redoScoped(docId: noteID, actorId: actorID)
                }
                return try documents.undoScoped(docId: noteID, actorId: actorID)
            }
        }
        guard result.lastActionTag != nil else { throw NoteLibraryError.notFound }
        do {
            _ = try documents.saveDocumentAtomic(docId: noteID)
            return try pages(ofNote: noteID)
        } catch {
            try? documents.discardPendingChanges(docId: noteID)
            throw NoteLibraryError(error)
        }
    }

    fileprivate func pdfURL(noteID: String, pdfHash: String) async throws -> URL {
        let worker = pdfSession
        return try await worker.url(noteID: noteID, hash: pdfHash)
    }

    fileprivate func save(_ strokes: [StoredStroke], noteID: String, pageID: String) throws {
        do {
            let records = strokes.map(PageStrokeRecord.init)
            try reopening(noteID) {
                try documents.writePageStrokes(docId: noteID, pageId: pageID, strokes: records)
            }
            _ = try documents.saveDocumentAtomic(docId: noteID)
        } catch {
            // The caller still has the ink. A second copy here would come back when the user
            // discards the changes and opens the note again.
            try? documents.discardPendingChanges(docId: noteID)
            throw NoteLibraryError(error)
        }
    }
}

extension RustNoteLibrary: TemplatedNoteCreating {
    func createNote(
        title: String, folderID: String?, template: PaperTemplate, inVault: Bool
    ) throws -> WorkspaceNote {
        try mappingErrors {
            WorkspaceNote(try documents.createDocumentWithTemplate(
                title: title, folderId: folderID, templateSpecJson: template.json(), inVault: inVault
            ))
        }
    }
}

extension RustNoteLibrary: PdfNoteImporting {
    func createPdfNote(
        title: String,
        folderID: String?,
        pdfFileURL: URL,
        pages: [ImportedPdfPage]
    ) async throws -> WorkspaceNote {
        let worker = pdfSession
        return try await worker.createPdfNote(
            title: title, folderID: folderID, pdfFileURL: pdfFileURL, pages: pages
        )
    }
}

private struct RustNoteDocument: PaperNoteDocument, PdfBackedNoteDocument {
    let id: String
    let pages: [NotePage]
    let library: RustNoteLibrary
    let actorID = UUID().uuidString

    func strokes(onPage pageID: String) async throws -> [StoredStroke] {
        try await library.strokes(noteID: id, pageID: pageID)
    }

    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws {
        try await library.save(strokes, noteID: id, pageID: pageID)
    }

    func setPaper(
        _ paper: PaperTemplate, scope: PaperTemplateScope, onPage pageID: String
    ) async throws -> [NotePage] {
        try await library.setPaper(paper, scope: scope, noteID: id, pageID: pageID, actorID: actorID)
    }

    func stepPaper(redo: Bool) async throws -> [NotePage] {
        try await library.stepPaper(noteID: id, actorID: actorID, redo: redo)
    }

    func pdfURL(forHash pdfHash: String) async throws -> URL {
        try await library.pdfURL(noteID: id, pdfHash: pdfHash)
    }
}

// MARK: - Errors

private func mappingErrors<Result>(_ body: () throws -> Result) throws -> Result {
    do {
        return try body()
    } catch {
        throw NoteLibraryError(error)
    }
}

private extension NoteLibraryError {
    init(_ error: any Error) {
        self = switch error {
        case let error as NoteLibraryError: error
        case ColdCoreError.UnsupportedMinReader: .needsNewerApp
        case ColdCoreError.CryptoAuthFailed: .locked
        case ColdCoreError.CorruptPackage, ColdCoreError.IntegrityMismatch: .damaged
        case ColdCoreError.StorageIo(let detail), ColdCoreError.InvalidArgument(let detail):
            .storage(detail)
        case ColdCoreError.OomBudgetExceeded: .storage("There is not enough memory.")
        default: .storage(String(describing: error))
        }
    }
}

// MARK: - Records

private extension WorkspaceFolder {
    init(_ record: FolderMetaRecord) {
        self.init(
            id: record.folderId, parentID: record.parentId, name: record.name,
            orderKey: record.orderKey, colorHex: record.colorHex, iconName: record.iconName,
            trashedAtMs: record.trashedAtMs
        )
    }
}

private extension WorkspaceNote {
    init(_ record: DocumentMetaRecord) {
        self.init(
            id: record.docId, folderID: record.folderId, title: record.title,
            orderKey: record.orderKey, pageCount: Int(record.pageCount),
            strokeCount: Int(clamping: record.strokeCount), isFavorite: record.isFavorite,
            isLocked: record.isVaultEncrypted, trashedAtMs: record.trashedAtMs,
            createdAtMs: record.createdUnixMs, updatedAtMs: record.updatedUnixMs
        )
    }
}

private extension StoredStroke {
    init(_ record: PageStrokeRecord) throws {
        guard let brush = BrushConfigC(blob: record.brushBlob) else { throw NoteLibraryError.damaged }
        self.init(
            id: StrokeID(lo: record.strokeIdLo, hi: record.strokeIdHi),
            layerID: record.layerId,
            brush: brush,
            points: record.points.map {
                StrokePoint(
                    x: $0.x, y: $0.y, width: $0.width, force: $0.force,
                    tilt_packed: $0.tiltPacked, dt_micros: $0.dtMicros
                )
            },
            createdAtMs: record.createdAtMs,
            shapeFlags: record.shapeFlags
        )
    }
}

private extension PageStrokeRecord {
    init(_ stroke: StoredStroke) {
        self.init(
            strokeIdLo: stroke.id.lo, strokeIdHi: stroke.id.hi, layerId: stroke.layerID,
            brushBlob: stroke.brush.blob, createdAtMs: stroke.createdAtMs,
            shapeFlags: stroke.shapeFlags,
            points: stroke.points.map {
                StrokePointRecord(
                    x: $0.x, y: $0.y, width: $0.width, force: $0.force,
                    tiltPacked: $0.tilt_packed, dtMicros: $0.dt_micros
                )
            }
        )
    }
}

/// The 49 bytes a brush is stored as (docs/CONTRACTS.md section 5.5), all numbers little-endian.
extension BrushConfigC {
    private static let blobVersion: UInt8 = 1
    private static let blobLength = 49

    var blob: Data {
        var bytes = Data(capacity: Self.blobLength)
        bytes.append(contentsOf: [Self.blobVersion, brush_kind, width_source, nib_rule, rotation_mode])
        let words = [
            base_width.bitPattern, min_width_mul.bitPattern, max_width_mul.bitPattern,
            nib_angle_rad.bitPattern, nib_thin.bitPattern, streamline.bitPattern,
            opacity.bitPattern, rgba_packed, stamp_spacing.bitPattern, flags, 0
        ]
        for word in words {
            withUnsafeBytes(of: word.littleEndian) { bytes.append(contentsOf: $0) }
        }
        return bytes
    }

    /// `nil` for anything but a version 1 blob.
    init?(blob: Data) {
        let bytes = [UInt8](blob)
        guard bytes.count == Self.blobLength, bytes[0] == Self.blobVersion else { return nil }
        let words = stride(from: 5, to: bytes.count, by: 4).map { offset in
            bytes[offset..<offset + 4].reversed().reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        }
        guard words[10] == 0 else { return nil }
        let numbers = words.map(Float.init(bitPattern:))
        self.init(
            brush_kind: bytes[1], width_source: bytes[2], nib_rule: bytes[3],
            rotation_mode: bytes[4], base_width: numbers[0], min_width_mul: numbers[1],
            max_width_mul: numbers[2], nib_angle_rad: numbers[3], nib_thin: numbers[4],
            streamline: numbers[5], opacity: numbers[6], rgba_packed: words[7],
            stamp_spacing: numbers[8], flags: words[9], reserved: 0
        )
    }
}
