import CoreGraphics
import Foundation
import Observation
import PDFKit
import SwiftUI

public enum PdfImportStage: Sendable, Equatable {
    case copying
    case reading(currentPage: Int, totalPages: Int)
    case optimizing
    case saving

    public var statusText: String {
        switch self {
        case .copying:
            "Copying PDF…"
        case .reading(let current, let total) where total > 0:
            "Reading page \(current) of \(total)…"
        case .reading:
            "Reading PDF…"
        case .optimizing:
            "Optimizing embedded images…"
        case .saving:
            "Creating note…"
        }
    }

    public var fractionCompleted: Double? {
        switch self {
        case .copying:
            0.1
        case .reading(let current, let total) where total > 0:
            0.15 + 0.35 * (Double(current) / Double(total))
        case .reading:
            0.2
        case .optimizing:
            0.7
        case .saving:
            0.9
        }
    }
}

public enum PdfImportError: Error, LocalizedError, Sendable, Equatable {
    case cancelled
    case unreadableFile
    case fileTooLarge
    case emptyPdf
    case tooManyPages
    case invalidPageSize
    case cannotUnlockForImport
    case storageFailed(String)

    public var errorDescription: String? {
        switch self {
        case .cancelled:
            "Import cancelled."
        case .unreadableFile:
            "This file could not be read as a PDF."
        case .fileTooLarge:
            "This PDF is larger than the 512 MB limit."
        case .emptyPdf:
            "This PDF has no pages."
        case .tooManyPages:
            "This PDF has too many pages to import."
        case .invalidPageSize:
            "This PDF contains a page with an unsupported size."
        case .cannotUnlockForImport:
            "This protected PDF could not be unlocked for import."
        case .storageFailed(let detail):
            "Could not import the PDF. \(detail)"
        }
    }
}

/// Prepared local temporary copy and validated page sizes ready for the Rust cold-path bridge.
public struct PreparedPdfImport: Sendable, Equatable {
    public let title: String
    public let tempFileURL: URL
    public let pages: [ImportedPdfPage]
    public let shrunkImageCount: Int
}

/// Off-main-thread PDF import pipeline: security-scoped copy, optional one-time password unlock,
/// CropBox + rotation page inspection, `PdfImageShrinker`, and Rust note creation with full
/// cleanup on cancellation or failure.
public enum PdfImportPipeline {
    public static let maxImportBytes: Int64 = 512 * 1024 * 1024
    public static let maxPages = 10_000
    public static let minPagePt: CGFloat = 1.0
    public static let maxPagePt: CGFloat = 14_400.0
    private static let copyChunkBytes = 64 * 1024

    public static func defaultTitle(for url: URL) -> String {
        let base = url.deletingPathExtension().lastPathComponent
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return base.isEmpty ? "Imported PDF" : base
    }

    /// Runs the entire import off the main thread, calling `requestPassword` if the PDF is locked.
    /// Cancellation can revoke the temporary input until Rust publishes the note.
    /// Once published, the note belongs to the user and completion always wins.
    public static func importPdf(
        from sourceURL: URL,
        folderID: String?,
        library: any PdfNoteImporting,
        budget: PdfMemoryBudget = PdfMemoryBudget(),
        shrinkConfig: PdfImageShrinkConfig = PdfImageShrinkConfig(),
        onStage: @escaping @Sendable (PdfImportStage) -> Void = { _ in },
        requestPassword: @escaping @Sendable (_ fileName: String, _ errorMessage: String?) async -> String?
    ) async throws -> WorkspaceNote {
        let tempDir = FileManager.default.temporaryDirectory
            .appending(path: "inkforge-pdf-import-\(UUID().uuidString)", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let prepared = try await prepare(
            sourceURL: sourceURL,
            in: tempDir,
            budget: budget,
            shrinkConfig: shrinkConfig,
            onStage: onStage,
            requestPassword: requestPassword
        )
        try Task.checkCancellation()
        onStage(.saving)

        do {
            return try await withTaskCancellationHandler {
                try Task.checkCancellation()
                return try await library.createPdfNote(
                    title: prepared.title,
                    folderID: folderID,
                    pdfFileURL: prepared.tempFileURL,
                    pages: prepared.pages
                )
            } onCancel: {
                // Rust polls the lifetime of this unique app-owned copy while streaming.
                // Never perform file I/O on the cancelling UI thread.
                DispatchQueue.global(qos: .userInitiated).async {
                    try? FileManager.default.removeItem(at: prepared.tempFileURL)
                }
            }
        } catch {
            if Task.isCancelled || error is CancellationError { throw PdfImportError.cancelled }
            throw mapLibraryError(error)
        }
    }

    /// Prepares a readable, image-shrunk local PDF copy inside `tempDir` and extracts page sizes.
    public static func prepare(
        sourceURL: URL,
        in tempDir: URL,
        budget: PdfMemoryBudget = PdfMemoryBudget(),
        shrinkConfig: PdfImageShrinkConfig = PdfImageShrinkConfig(),
        onStage: @escaping @Sendable (PdfImportStage) -> Void = { _ in },
        requestPassword: @escaping @Sendable (_ fileName: String, _ errorMessage: String?) async -> String?
    ) async throws -> PreparedPdfImport {
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        let title = defaultTitle(for: sourceURL)
        let fileName = sourceURL.lastPathComponent.isEmpty ? "Document.pdf" : sourceURL.lastPathComponent

        onStage(.copying)
        let stagedCopy = tempDir.appending(path: "source.pdf")
        // This nonisolated async operation runs on the generic executor. Keep its
        // cancellation context through every synchronous streaming and parsing loop.
        try Task.checkCancellation()
        try copySecurityScopedFile(from: sourceURL, to: stagedCopy)
        try Task.checkCancellation()

        onStage(.reading(currentPage: 0, totalPages: 0))
        guard let isLocked = try? ApplePdfKitAdapter(url: stagedCopy, budget: budget).isLocked else {
            throw PdfImportError.unreadableFile
        }
        let workingURL: URL
        if isLocked {
            workingURL = try await unlockOneTimeCopy(
                lockedURL: stagedCopy,
                tempDir: tempDir,
                fileName: fileName,
                budget: budget,
                requestPassword: requestPassword
            )
            try? FileManager.default.removeItem(at: stagedCopy)
        } else {
            workingURL = stagedCopy
        }
        try Task.checkCancellation()
        let pages = try readPageSpecs(at: workingURL, budget: budget, onStage: onStage)
        try Task.checkCancellation()

        onStage(.optimizing)
        let shrunkURL = tempDir.appending(path: "shrunk.pdf")
        let report = PdfImageShrinker(config: shrinkConfig, budget: budget)
            .shrink(inputURL: workingURL, outputURL: shrunkURL)
        try Task.checkCancellation()
        let usePatch = shouldUsePatch(report)
        try? FileManager.default.removeItem(at: usePatch ? workingURL : shrunkURL)
        return PreparedPdfImport(
            title: title,
            tempFileURL: usePatch ? shrunkURL : workingURL,
            pages: pages,
            shrunkImageCount: usePatch ? report.shrunkImageCount : 0
        )
    }

    // Incremental updates append bytes but reduce raster decode cost.
    static func shouldUsePatch(_ report: PdfShrinkReport) -> Bool {
        report.didPatch && report.shrunkImageCount > 0 && report.refusalReason == nil
            && (1...Int(maxImportBytes)).contains(report.outputBytes)
    }

    private static func copySecurityScopedFile(from sourceURL: URL, to destinationURL: URL) throws {
        let didScope = sourceURL.startAccessingSecurityScopedResource()
        defer { if didScope { sourceURL.stopAccessingSecurityScopedResource() } }

        let values = try? sourceURL.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        if values?.isRegularFile == false {
            throw PdfImportError.unreadableFile
        }
        if let size = values?.fileSize, Int64(size) > maxImportBytes {
            throw PdfImportError.fileTooLarge
        }

        let reader: FileHandle
        do {
            reader = try FileHandle(forReadingFrom: sourceURL)
        } catch {
            throw PdfImportError.unreadableFile
        }
        defer { try? reader.close() }

        guard FileManager.default.createFile(atPath: destinationURL.path(percentEncoded: false), contents: nil) else {
            throw PdfImportError.storageFailed("Could not create a temporary copy.")
        }
        let writer = try FileHandle(forWritingTo: destinationURL)
        defer { try? writer.close() }

        var total: Int64 = 0
        while true {
            try Task.checkCancellation()
            let chunk: Data?
            do {
                chunk = try reader.read(upToCount: copyChunkBytes)
            } catch {
                throw PdfImportError.unreadableFile
            }
            guard let chunk, !chunk.isEmpty else { break }
            total += Int64(chunk.count)
            if total > maxImportBytes {
                throw PdfImportError.fileTooLarge
            }
            try writer.write(contentsOf: chunk)
        }
        if total == 0 {
            throw PdfImportError.unreadableFile
        }
    }

    private static func unlockOneTimeCopy(
        lockedURL: URL,
        tempDir: URL,
        fileName: String,
        budget: PdfMemoryBudget,
        requestPassword: @escaping @Sendable (_ fileName: String, _ errorMessage: String?) async -> String?
    ) async throws -> URL {
        let unlockedURL = tempDir.appending(path: "unlocked.pdf")
        var errorMessage: String?

        while true {
            try Task.checkCancellation()
            guard let password = await requestPassword(fileName, errorMessage) else {
                throw PdfImportError.cancelled
            }
            try Task.checkCancellation()
            let outcome = writeUnlockedCopy(from: lockedURL, to: unlockedURL, password: password, budget: budget)
            try Task.checkCancellation()
            switch outcome {
            case .unlocked:
                return unlockedURL
            case .wrongPassword:
                errorMessage = "Incorrect password. Please try again."
            case .failed:
                try? FileManager.default.removeItem(at: unlockedURL)
                throw PdfImportError.cannotUnlockForImport
            }
        }
    }

    private enum UnlockOutcome: Sendable {
        case unlocked
        case wrongPassword
        case failed
    }

    private static func writeUnlockedCopy(
        from lockedURL: URL,
        to unlockedURL: URL,
        password: String,
        budget: PdfMemoryBudget
    ) -> UnlockOutcome {
        guard let document = PDFDocument(url: lockedURL) else { return .failed }
        if document.isLocked {
            guard document.unlock(withPassword: password), !document.isLocked else {
                return .wrongPassword
            }
        }
        try? FileManager.default.removeItem(at: unlockedURL)
        // PDFKit keeps the encryption when it writes the document itself, even without options.
        // The same page objects in a new document keep their links and the outline.
        let plain = PDFDocument()
        for index in 0..<document.pageCount {
            guard !Task.isCancelled, let page = document.page(at: index) else { return .failed }
            plain.insert(page, at: index)
        }
        plain.outlineRoot = document.outlineRoot
        guard withExtendedLifetime(document, { plain.write(to: unlockedURL) }) else {
            return .failed
        }
        guard let verified = try? ApplePdfKitAdapter(url: unlockedURL, budget: budget),
              !verified.isLocked, verified.pageCount > 0
        else {
            try? FileManager.default.removeItem(at: unlockedURL)
            return .failed
        }
        return .unlocked
    }

    private static func readPageSpecs(
        at url: URL,
        budget: PdfMemoryBudget,
        onStage: @Sendable (PdfImportStage) -> Void
    ) throws -> [ImportedPdfPage] {
        let adapter: ApplePdfKitAdapter
        do {
            adapter = try ApplePdfKitAdapter(url: url, budget: budget)
        } catch {
            throw PdfImportError.unreadableFile
        }
        let count = adapter.pageCount
        guard count > 0 else { throw PdfImportError.emptyPdf }
        guard count <= maxPages else { throw PdfImportError.tooManyPages }

        var specs: [ImportedPdfPage] = []
        specs.reserveCapacity(count)
        for idx in 0..<count {
            try Task.checkCancellation()
            if idx == 0 || (idx + 1) % 10 == 0 || idx + 1 == count {
                onStage(.reading(currentPage: idx + 1, totalPages: count))
            }
            let geometry: PdfPageGeometry
            do {
                geometry = try adapter.geometry(at: idx)
            } catch {
                throw PdfImportError.unreadableFile
            }
            let size = geometry.displaySizePt
            guard size.width.isFinite, size.height.isFinite,
                  size.width >= minPagePt, size.width <= maxPagePt,
                  size.height >= minPagePt, size.height <= maxPagePt
            else {
                throw PdfImportError.invalidPageSize
            }
            specs.append(ImportedPdfPage(
                widthPt: Float(size.width),
                heightPt: Float(size.height),
                rotationDeg: UInt16(geometry.rotationDeg)
            ))
        }
        return specs
    }

    private static func mapLibraryError(_ error: any Error) -> PdfImportError {
        switch error as? NoteLibraryError {
        case .storage(let detail)?:
            .storageFailed(detail)
        case .damaged?:
            .unreadableFile
        case .locked?:
            .storageFailed("Unlock the vault first.")
        case .needsNewerApp?:
            .storageFailed("A newer version of the app is needed.")
        case .notFound?:
            .storageFailed("The destination folder no longer exists.")
        case nil:
            .storageFailed(error.localizedDescription)
        }
    }
}

/// Coordinates PDF import UI state (progress sheet, one-time password prompt, cancellation, and
/// error reporting) for one workspace window.
@MainActor
@Observable
public final class PdfImportCoordinator {
    public struct PasswordPrompt: Identifiable {
        public let id = UUID()
        public let fileName: String
        public var errorMessage: String?
        public var isUnlocking = false
    }

    public private(set) var isImporting = false
    public private(set) var fileName: String = ""
    public private(set) var stage: PdfImportStage = .copying
    public private(set) var passwordPrompt: PasswordPrompt?

    @ObservationIgnored private var importTask: Task<Void, Never>?
    @ObservationIgnored private var passwordContinuation: CheckedContinuation<String?, Never>?

    public init() {}

    public func startImport(
        from url: URL,
        folderID: String?,
        library: any PdfNoteImporting,
        onComplete: @escaping @MainActor (WorkspaceNote) -> Void,
        onFailure: @escaping @MainActor (String) -> Void
    ) {
        guard !isImporting else { return }
        isImporting = true
        fileName = url.lastPathComponent.isEmpty ? "Document.pdf" : url.lastPathComponent
        stage = .copying
        passwordPrompt = nil

        importTask = Task { [weak self] in
            guard let self else { return }
            do {
                let note = try await PdfImportPipeline.importPdf(
                    from: url,
                    folderID: folderID,
                    library: library,
                    onStage: { [weak self] newStage in
                        Task { @MainActor [weak self] in
                            self?.stage = newStage
                        }
                    },
                    requestPassword: { [weak self] name, error in
                        await self?.promptForPassword(fileName: name, errorMessage: error)
                    }
                )
                self.finish()
                onComplete(note)
            } catch PdfImportError.cancelled, is CancellationError {
                self.finish()
            } catch {
                self.finish()
                onFailure(error.localizedDescription)
            }
        }
    }

    public func submitPassword(_ password: String) {
        passwordPrompt?.isUnlocking = true
        let continuation = passwordContinuation
        passwordContinuation = nil
        continuation?.resume(returning: password)
    }

    public func cancel() {
        let continuation = passwordContinuation
        passwordContinuation = nil
        continuation?.resume(returning: nil)
        importTask?.cancel()
    }

    private func promptForPassword(fileName: String, errorMessage: String?) async -> String? {
        passwordPrompt = PasswordPrompt(fileName: fileName, errorMessage: errorMessage)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if Task.isCancelled {
                    continuation.resume(returning: nil)
                } else {
                    passwordContinuation = continuation
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                let continuation = self?.passwordContinuation
                self?.passwordContinuation = nil
                continuation?.resume(returning: nil)
            }
        }
    }

    private func finish() {
        passwordPrompt = nil
        isImporting = false
        importTask = nil
    }
}

/// Compact progress sheet shown while copying, shrinking, and saving an imported PDF note.
public struct PdfImportProgressSheet: View {
    public let fileName: String
    public let stage: PdfImportStage
    public let onCancel: () -> Void

    public init(fileName: String, stage: PdfImportStage, onCancel: @escaping () -> Void) {
        self.fileName = fileName
        self.stage = stage
        self.onCancel = onCancel
    }

    public var body: some View {
        NavigationStack {
            VStack(spacing: 16) {
                Image(systemName: "doc.richtext")
                    .font(.largeTitle)
                    .foregroundStyle(InkTheme.textSecondary)
                    .accessibilityHidden(true)

                Text(fileName)
                    .font(.headline)
                    .foregroundStyle(InkTheme.textPrimary)
                    .lineLimit(2)
                    .multilineTextAlignment(.center)

                if let fraction = stage.fractionCompleted {
                    ProgressView(value: fraction)
                        .progressViewStyle(.linear)
                        .frame(maxWidth: 280)
                } else {
                    ProgressView()
                }

                Text(stage.statusText)
                    .font(.subheadline)
                    .foregroundStyle(InkTheme.textSecondary)
                    .monospacedDigit()
                    .accessibilityIdentifier("pdfImport.status")

                Button(role: .cancel, action: onCancel) {
                    Text("Cancel")
                        .font(.body.weight(.medium))
                        .padding(.horizontal, 20)
                        .inkMinimumTapTarget()
                }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("pdfImport.cancel")
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(InkTheme.surfaceGrouped.ignoresSafeArea())
            .navigationTitle("Importing PDF")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.height(260)])
        .interactiveDismissDisabled(true)
    }
}
