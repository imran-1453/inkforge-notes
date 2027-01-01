import CoreGraphics
import Foundation
import InkCoreFFI

// What the screens need from storage. One adapter turns these into the Rust `WorkspaceStoreApi` and
// `DocumentSessionApi` (docs/CONTRACTS.md section 4); tests use an in-memory library.

/// Everything the workspace shows.
public struct WorkspaceContents: Sendable, Equatable {
    /// Trashed ones included.
    public var folders: [WorkspaceFolder]
    /// Trashed ones included.
    public var notes: [WorkspaceNote]

    public init(folders: [WorkspaceFolder] = [], notes: [WorkspaceNote] = []) {
        self.folders = folders
        self.notes = notes
    }
}

/// Folders and notes on disk. Implementations do their work off the main thread and one call at a
/// time, in the order of the calls.
public protocol NoteLibrary: Sendable {
    func contents() async throws -> WorkspaceContents

    func createNote(title: String, folderID: String?) async throws -> WorkspaceNote
    func renameNote(id: String, title: String) async throws
    func moveNotes(ids: [String], toFolder folderID: String?) async throws
    /// - Returns: the new order key.
    func reorderNote(id: String, after previousKey: String?, before nextKey: String?) async throws -> String
    func setFavorite(id: String, _ isFavorite: Bool) async throws
    func trashNote(id: String) async throws
    func restoreNote(id: String) async throws
    /// Deletes the entire batch or leaves it unchanged if any note is no longer in the Trash.
    func deletePermanently(ids: [String]) async throws

    func createFolder(name: String, parentID: String?, colorHex: String) async throws -> WorkspaceFolder
    /// - Returns: the new order key.
    func reorderFolder(id: String, after previousKey: String?, before nextKey: String?) async throws -> String
    /// Takes the whole subtree along.
    func trashFolder(id: String) async throws
    func restoreFolder(id: String) async throws

    func openNote(id: String) async throws -> any NoteDocument
}

public struct NotePdfPage: Sendable, Equatable, Hashable {
    public let pdfHash: String
    public let pageIndex: Int

    public init(pdfHash: String, pageIndex: Int) {
        self.pdfHash = pdfHash
        self.pageIndex = pageIndex
    }
}

public struct NotePage: Sendable, Equatable, Identifiable {
    public let id: String
    /// Page points.
    public let size: CGSize
    /// `nil` is plain white paper.
    public let paper: PaperTemplate?
    /// Non-nil when this page renders a PDF page from the note package.
    public let pdf: NotePdfPage?

    public init(id: String, size: CGSize, paper: PaperTemplate? = nil, pdf: NotePdfPage? = nil) {
        self.id = id
        self.size = size
        self.paper = paper
        self.pdf = pdf
    }
}

/// Display page geometry (CropBox + rotation) supplied when importing a PDF as a note.
public struct ImportedPdfPage: Sendable, Equatable {
    public let widthPt: Float
    public let heightPt: Float
    public let rotationDeg: UInt16

    public init(widthPt: Float, heightPt: Float, rotationDeg: UInt16) {
        self.widthPt = widthPt
        self.heightPt = heightPt
        self.rotationDeg = rotationDeg
    }
}

/// A library that can create a normal note from an app-owned temporary PDF copy.
public protocol PdfNoteImporting: NoteLibrary {
    func createPdfNote(
        title: String,
        folderID: String?,
        pdfFileURL: URL,
        pages: [ImportedPdfPage]
    ) async throws -> WorkspaceNote
}

/// A finished stroke as it is stored: enough to draw, erase and save it again unchanged.
public struct StoredStroke: Sendable {
    public let id: StrokeID
    public var layerID: UInt32
    public var brush: BrushConfigC
    public var points: [StrokePoint]
    public var createdAtMs: Int64
    public var shapeFlags: UInt8

    public init(
        id: StrokeID,
        layerID: UInt32,
        brush: BrushConfigC,
        points: [StrokePoint],
        createdAtMs: Int64,
        shapeFlags: UInt8 = 0
    ) {
        self.id = id
        self.layerID = layerID
        self.brush = brush
        self.points = points
        self.createdAtMs = createdAtMs
        self.shapeFlags = shapeFlags
    }
}

/// One open note.
public protocol NoteDocument: Sendable {
    var id: String { get }
    var pages: [NotePage] { get }

    /// In drawing order.
    func strokes(onPage pageID: String) async throws -> [StoredStroke]

    /// Replaces the strokes of the page and writes the note to disk. When it returns, the note
    /// survives a crash; when it throws, either the previous or the new version is on disk, and
    /// `strokes(onPage:)` returns that one.
    func save(_ strokes: [StoredStroke], onPage pageID: String) async throws
}

/// A note whose paper can be changed. Ink and page sizes stay as they are.
public protocol PaperNoteDocument: NoteDocument {
    /// Writes the change to disk.
    ///
    /// - Returns: all pages with the paper they have now.
    func setPaper(
        _ paper: PaperTemplate, scope: PaperTemplateScope, onPage pageID: String
    ) async throws -> [NotePage]

    /// Steps through this editor's saved template transactions, leaving ink unchanged.
    func stepPaper(redo: Bool) async throws -> [NotePage]
}

/// A note whose pages may be backed by PDF files stored inside the note package.
public protocol PdfBackedNoteDocument: NoteDocument {
    /// Returns the verified local file URL of `pdfs/<pdfHash>.pdf` inside this note's package.
    func pdfURL(forHash pdfHash: String) async throws -> URL
}

public enum NoteLibraryError: Error, Sendable, Equatable {
    /// The note is in the vault, and the vault is locked.
    case locked
    /// Written by a newer version of the app. It must not be opened or overwritten.
    case needsNewerApp
    case damaged
    case notFound
    /// Disk full, no access and the like.
    case storage(String)
}
