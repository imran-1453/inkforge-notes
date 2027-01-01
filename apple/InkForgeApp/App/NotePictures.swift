import CoreGraphics
import Foundation
import ImageIO
import os
import SwiftUI
import UniformTypeIdentifiers

private let pictureLog = Logger(subsystem: "com.inkforge.notes", category: "NotePictures")

extension EnvironmentValues {
    @Entry var notePictureEnvironment: AppEnvironment? = nil
}

struct NotePictureKey: Hashable, Sendable {
    let noteID: String
    let updatedAtMs: Int64

    init?(_ note: WorkspaceNote) {
        guard !note.isLocked, note.trashedAtMs == nil else { return nil }
        noteID = note.id
        updatedAtMs = note.updatedAtMs
    }

    var filename: String {
        let safeID = noteID.utf8.map { String(format: "%02x", $0) }.joined()
        return "\(safeID)_\(updatedAtMs).png"
    }
}

struct NotePicturePage: Sendable {
    let page: NotePage
    let strokes: [StoredStroke]
    let pdfURL: URL?

    init(page: NotePage, strokes: [StoredStroke], pdfURL: URL? = nil) {
        self.page = page
        self.strokes = strokes
        self.pdfURL = pdfURL
    }

    /// Release the temporary library with the document once the first page has been read.
    static func read(noteID: String, in folder: URL) async throws -> Self {
        try Task.checkCancellation()
        let library: any NoteLibrary = try RustNoteLibrary(folder: folder, forPictures: true)
        let document = try await library.openNote(id: noteID)
        guard let page = document.pages.first else { throw NoteLibraryError.damaged }
        try Task.checkCancellation()
        let strokes = try await document.strokes(onPage: page.id)
        let pdfURL: URL?
        if let pdf = page.pdf, let pdfDoc = document as? any PdfBackedNoteDocument {
            pdfURL = try? await pdfDoc.pdfURL(forHash: pdf.pdfHash)
        } else {
            pdfURL = nil
        }
        return Self(page: page, strokes: strokes, pdfURL: pdfURL)
    }
}

struct NotePictureRenderer: Sendable {
    let context: MetalDeviceContext
    let renderer: StrokeRenderer
    let budget: any BitmapBudget

    func render(_ content: NotePicturePage) async throws -> CGImage {
        let page = content.page
        let shapes: [PaperShape]
        if page.pdf == nil, let paper = page.paper {
            shapes = try await RustPaperTemplateSource().shapes(for: paper.fitted(to: page.size))
        } else {
            shapes = []
        }
        try Task.checkCancellation()
        let ink = PageInkStore(device: context.device)
        ink.show(await ink.makePicture(of: content.strokes))
        try Task.checkCancellation()

        let maxStripWidth = CGFloat(budget.maxSingleBitmapBytes / (4 * SnapshotTarget.stripRows))
        let scale = min(512 / max(page.size.width, page.size.height), maxStripWidth / page.size.width)
        let snapshot = try SnapshotTarget(renderer: renderer, budget: budget).page(
            size: page.size, scale: scale.nextDown, ink: ink, background: .transparent
        )
        let image = snapshot.image
        let pixels = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        let layout = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let canvas = CGContext(data: nil, width: image.width, height: image.height,
                                      bitsPerComponent: 8, bytesPerRow: image.width * 4,
                                      space: space, bitmapInfo: layout)
        else { throw CanvasRenderError.allocationFailed }
        canvas.setFillColor(gray: 1, alpha: 1)
        canvas.fill(pixels)
        if let pdf = page.pdf, let pdfURL = content.pdfURL,
           let adapter = try? ApplePdfKitAdapter(url: pdfURL),
           let pdfImage = try? adapter.renderTile(
               pageIndex: pdf.pageIndex,
               cropRectPt: CGRect(origin: .zero, size: page.size),
               scale: snapshot.scale,
               smartDarkInvert: false
           ) {
            canvas.draw(pdfImage, in: pixels)
        } else {
            canvas.saveGState()
            canvas.translateBy(x: 0, y: pixels.height)
            canvas.scaleBy(x: snapshot.scale, y: -snapshot.scale)
            PaperDrawing.draw(shapes, in: canvas, clippedTo: CGRect(origin: .zero, size: page.size))
            canvas.restoreGState()
        }
        canvas.draw(image, in: pixels)
        // Guard the cache after compositing the transparent GPU readback onto the
        // original template. A black template is allowed to produce a black card.
        if page.paper.map({ $0.backgroundRgba >> 8 != 0 }) ?? true, let data = canvas.data,
           BlackFrameGuard.isBitmapAllBlack(
               UnsafeRawBufferPointer(start: data, count: canvas.bytesPerRow * image.height),
               width: image.width, height: image.height, bytesPerRow: canvas.bytesPerRow
           ) {
            throw CanvasRenderError.gpuFailure
        }
        guard let result = canvas.makeImage() else { throw CanvasRenderError.allocationFailed }
        return result
    }
}

actor NotePictures {
    private struct Job {
        let task: Task<Void, Never>
        var requests: [UUID: CheckedContinuation<CGImage?, Never>]
    }

    private let directory: URL
    private let budget: any BitmapBudget
    private let render: @Sendable (NotePicturePage) async throws -> CGImage
    private let picturesRemoved: @MainActor @Sendable () -> Void
    private let fileManager = FileManager.default
    private let memory = NSCache<NSString, CGImage>()
    private var allowed: [String: NotePictureKey] = [:]
    private var revision: UInt64 = 0
    private var jobs: [NotePictureKey: Job] = [:]
    private var tail: Task<Void, Never>?

    init(
        directory: URL, budget: any BitmapBudget = SystemBitmapBudget(),
        render: @escaping @Sendable (NotePicturePage) async throws -> CGImage,
        picturesRemoved: @escaping @MainActor @Sendable () -> Void = {}
    ) {
        self.directory = directory
        self.budget = budget
        self.render = render
        self.picturesRemoved = picturesRemoved
        memory.totalCostLimit = 12 * 1024 * 1024
    }

    /// The full library listing, including notes outside the current folder and in the trash.
    func reconcile(_ notes: [WorkspaceNote], revision: UInt64) {
        guard revision > self.revision else { return }
        self.revision = revision
        let keys = notes.compactMap(NotePictureKey.init)
        let next = Dictionary(keys.map { ($0.noteID, $0) }, uniquingKeysWith: { first, _ in first })
        let removed = allowed.keys.contains { next[$0] == nil }
        for key in allowed.values where next[key.noteID] != key {
            memory.removeObject(forKey: key.filename as NSString)
            jobs[key]?.task.cancel()
            finish(key, image: nil)
        }
        allowed = next
        let filenames = Set(keys.map(\.filename))
        for file in files() where !filenames.contains(file.lastPathComponent) { remove(file) }
        if removed { Task { await picturesRemoved() } }
    }

    func image(
        for request: NotePictureKey?, load: @escaping @Sendable () async throws -> NotePicturePage?
    ) async -> CGImage? {
        // The card can show an optimistic date during a library action.
        guard let request, let key = allowed[request.noteID], !Task.isCancelled else { return nil }
        if let cached = memory.object(forKey: key.filename as NSString) { return cached }
        let requestID = UUID()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if jobs[key] != nil {
                    jobs[key]?.requests[requestID] = continuation
                    return
                }
                let previous = tail
                let task = Task(priority: .utility) {
                    await previous?.value
                    guard !Task.isCancelled else { return }
                    let result = await build(key, load: load)
                    if !Task.isCancelled { finish(key, image: result) }
                }
                jobs[key] = Job(task: task, requests: [requestID: continuation])
                tail = task
            }
        } onCancel: {
            Task { await self.cancel(requestID, for: key) }
        }
    }

    private func cancel(_ id: UUID, for key: NotePictureKey) {
        jobs[key]?.requests.removeValue(forKey: id)?.resume(returning: nil)
        if let job = jobs[key], job.requests.isEmpty {
            job.task.cancel()
            jobs.removeValue(forKey: key)
        }
    }

    private func finish(_ key: NotePictureKey, image: CGImage?) {
        guard let job = jobs.removeValue(forKey: key) else { return }
        if let image {
            memory.setObject(image, forKey: key.filename as NSString, cost: image.bytesPerRow * image.height)
        }
        for request in job.requests.values { request.resume(returning: image) }
    }

    private func build(
        _ key: NotePictureKey, load: @Sendable () async throws -> NotePicturePage?
    ) async -> CGImage? {
        let url = directory.appending(path: key.filename)
        if fileManager.fileExists(atPath: url.path(percentEncoded: false)) {
            guard let image = decode(url) else {
                pictureLog.error("Could not read a cached note picture")
                remove(url)
                return nil
            }
            return image
        }
        do {
            guard let page = try await load() else { return nil }
            try Task.checkCancellation()
            let image = try await render(page)
            try Task.checkCancellation()
            guard allowed[key.noteID] == key else { return nil }
            try write(image, to: url)
            let others = files().filter { $0.lastPathComponent != key.filename }
            for excess in others.sorted(by: { date($0) > date($1) }).dropFirst(63) { remove(excess) }
            return image
        } catch is CancellationError {
            return nil
        } catch {
            pictureLog.error("Could not make a note picture: \(String(describing: error), privacy: .private)")
            return nil
        }
    }

    private func decode(_ url: URL) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [String: Any],
              let width = properties[kCGImagePropertyPixelWidth as String] as? Int,
              let height = properties[kCGImagePropertyPixelHeight as String] as? Int,
              (1...512).contains(width), (1...512).contains(height),
              width * height * 4 <= budget.maxSingleBitmapBytes
        else { return nil }
        return CGImageSourceCreateImageAtIndex(
            source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary
        )
    }

    private func write(_ image: CGImage, to url: URL) throws {
        try fileManager.createDirectory(at: directory, withIntermediateDirectories: true)
        guard let data = CFDataCreateMutable(nil, 0),
              let destination = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)
        else { throw CanvasRenderError.allocationFailed }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else { throw CanvasRenderError.allocationFailed }
        try (data as Data).write(to: url, options: .atomic)
    }

    private func files() -> [URL] {
        do {
            return try fileManager.contentsOfDirectory(
                at: directory, includingPropertiesForKeys: [.contentModificationDateKey]
            ).filter { $0.pathExtension == "png" }
        } catch where !fileManager.fileExists(atPath: directory.path(percentEncoded: false)) {
            return []
        } catch {
            pictureLog.error("Could not list cached note pictures: \(String(describing: error), privacy: .private)")
            return []
        }
    }

    private func date(_ url: URL) -> Date {
        (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
    }

    private func remove(_ url: URL) {
        do {
            try fileManager.removeItem(at: url)
        } catch {
            pictureLog.error("Could not remove a cached note picture: \(String(describing: error), privacy: .private)")
        }
    }
}
