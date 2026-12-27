import Foundation
import InkCoreFFI
import Metal
import simd
import XCTest
@testable import InkForgeApp

final class TripleBufferRingTests: XCTestCase {
    // MARK: - Helpers

    private func makeFountainBrush() -> BrushConfigC {
        var brush = BrushConfigC()
        brush.brush_kind = 0 // Fountain (pure vector / ribbon path)
        brush.width_source = 1 // Force
        brush.nib_rule = 0 // None
        brush.rotation_mode = 0 // Fixed
        brush.base_width = 3.0
        brush.min_width_mul = 0.4
        brush.max_width_mul = 1.8
        brush.nib_angle_rad = Float.pi / 2.0
        brush.nib_thin = 0.6
        brush.streamline = 0.1
        brush.opacity = 1.0
        brush.rgba_packed = 0xFF00_0000 // Canonical LE premultiplied opaque black
        brush.stamp_spacing = 0.15
        brush.flags = 0
        brush.reserved = 0
        return brush
    }

    private func makeSample(x: Float, y: Float, timestampSec: Double, phase: UInt8) -> RawTouchSample {
        var sample = RawTouchSample()
        sample.x = x
        sample.y = y
        sample.force = 0.55
        sample.altitude = 1.15
        sample.azimuth = 0.25
        sample.roll_angle = 0.1
        sample.timestamp_sec = timestampSec
        sample.estimation_update_index = 0
        sample.phase = phase
        sample.input_kind = 0 // Stylus
        sample.flags = 0
        sample.zoom_scale = 1.0
        return sample
    }

    private func makeFourSampleCurve() -> [RawTouchSample] {
        [
            makeSample(x: 10.0, y: 20.0, timestampSec: 1.000, phase: 0), // Began
            makeSample(x: 22.0, y: 31.0, timestampSec: 1.004, phase: 1), // Moved
            makeSample(x: 36.0, y: 25.0, timestampSec: 1.008, phase: 1), // Moved
            makeSample(x: 50.0, y: 44.0, timestampSec: 1.012, phase: 1)  // Moved
        ]
    }

    private func writePattern(
        into pointer: UnsafeMutablePointer<UInt64>,
        count: Int,
        frame: Int,
        slot: Int
    ) -> [UInt64] {
        precondition(count >= 2)
        var pattern = [UInt64](repeating: 0, count: count)
        var checksum: UInt64 = 0x9E37_79B9_7F4A_7C15
        let payloadCount = count - 1
        for i in 0..<payloadCount {
            let value = (UInt64(frame) &* 0x1000_0001_0000_0001)
                ^ (UInt64(slot) &<< 48)
                ^ UInt64(i)
            pattern[i] = value
            pointer[i] = value
            checksum ^= value.rotatedLeft(by: (i % 63) + 1)
        }
        pattern[payloadCount] = checksum
        pointer[payloadCount] = checksum
        return pattern
    }

    private func verifyPattern(
        at pointer: UnsafePointer<UInt64>,
        expected: [UInt64],
        frame: Int,
        slot: Int
    ) {
        let payloadCount = expected.count - 1
        var checksum: UInt64 = 0x9E37_79B9_7F4A_7C15
        for i in 0..<payloadCount {
            let observed = pointer[i]
            if observed != expected[i] {
                XCTFail("Cross-slot corruption detected at frame \(frame), slot \(slot), index \(i)")
                return
            }
            checksum ^= observed.rotatedLeft(by: (i % 63) + 1)
        }
        XCTAssertEqual(
            pointer[payloadCount],
            checksum,
            "Checksum mismatch detected at frame \(frame), slot \(slot)"
        )
    }

    // MARK: - 1. FrameUniforms & C-ABI Layout

    func testFrameUniformsLayoutAndAlignment() throws {
        XCTAssertEqual(MemoryLayout<FrameUniforms>.size, 80)
        XCTAssertEqual(MemoryLayout<FrameUniforms>.alignment, 16)
        XCTAssertEqual(MemoryLayout<FrameUniforms>.stride, 80)
        XCTAssertEqual(FrameUniforms.alignedBufferStride, 256)

        XCTAssertEqual(MemoryLayout<FrameUniforms>.offset(of: \.viewProjection), 0x00)
        XCTAssertEqual(MemoryLayout<FrameUniforms>.offset(of: \.viewportSizePx), 0x40)
        XCTAssertEqual(MemoryLayout<FrameUniforms>.offset(of: \.zoomScale), 0x48)
        XCTAssertEqual(MemoryLayout<FrameUniforms>.offset(of: \.timeSec), 0x4C)

        // Confirm matching Rust C-ABI struct layouts imported via InkCoreFFI.
        XCTAssertEqual(MemoryLayout<RawTouchSample>.size, 48)
        XCTAssertEqual(MemoryLayout<RawTouchSample>.alignment, 8)
        XCTAssertEqual(MemoryLayout<InkVertex>.size, 56)
        XCTAssertEqual(MemoryLayout<InkVertex>.alignment, 4)
        XCTAssertEqual(MemoryLayout<InkRibbonVertex>.size, 24)
        XCTAssertEqual(MemoryLayout<InkRibbonVertex>.alignment, 4)
        XCTAssertEqual(MemoryLayout<StampInstance>.size, 32)
        XCTAssertEqual(MemoryLayout<StampInstance>.alignment, 4)
        XCTAssertEqual(MemoryLayout<StrokePatchHeader>.size, 48)
        XCTAssertEqual(MemoryLayout<StrokePatchHeader>.alignment, 8)
        XCTAssertEqual(MemoryLayout<BrushConfigC>.size, 48)
        XCTAssertEqual(MemoryLayout<BrushConfigC>.alignment, 4)

        if let device = MTLCreateSystemDefaultDevice() {
            let uniformRing = try TripleBufferRing<FrameUniforms>.makeUniformRing(device: device)
            XCTAssertEqual(TripleBufferRing<FrameUniforms>.slotCount, 3)
            for slot in 0..<TripleBufferRing<FrameUniforms>.slotCount {
                let buffer = uniformRing.buffer(forSlot: slot)
                XCTAssertEqual(buffer.storageMode, .shared)
                XCTAssertGreaterThanOrEqual(buffer.length, FrameUniforms.alignedBufferStride)
            }
        }
    }

    // MARK: - 2. 10,000-Frame Ring Isolation

    func testTripleBufferNoRaceUnderContinuousWrites() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }

        let elementCount = 16
        let ring = try TripleBufferRing<UInt64>(
            device: device,
            initialCapacity: elementCount,
            label: "test.continuous.writes"
        )

        XCTAssertEqual(TripleBufferRing<UInt64>.slotCount, 3)
        XCTAssertEqual(ring.capacityPerSlot, elementCount)
        for slot in 0..<3 {
            XCTAssertEqual(ring.buffer(forSlot: slot).storageMode, .shared)
        }

        var expectedBySlot: [[UInt64]?] = [nil, nil, nil]

        for frame in 0..<10_000 {
            let slot = ring.advanceSlot()
            let ptr = ring.activeRawPointer()

            // Before overwriting this slot, confirm prior writes to the other 2 slots did not corrupt it.
            if let previous = expectedBySlot[slot] {
                verifyPattern(at: ptr, expected: previous, frame: frame, slot: slot)
            }

            expectedBySlot[slot] = writePattern(
                into: ptr,
                count: elementCount,
                frame: frame,
                slot: slot
            )

            // Confirm zero-copy view via MTLBuffer.contents() observes identical bytes immediately.
            let bufferPtr = ring.buffer(forSlot: slot).contents().assumingMemoryBound(to: UInt64.self)
            if let expected = expectedBySlot[slot] {
                verifyPattern(at: bufferPtr, expected: expected, frame: frame, slot: slot)
            }
        }

        for slot in 0..<3 {
            guard let expected = expectedBySlot[slot] else {
                XCTFail("Expected slot \(slot) to have been written during 10,000-frame run")
                continue
            }
            let bufferPtr = ring.buffer(forSlot: slot).contents().assumingMemoryBound(to: UInt64.self)
            verifyPattern(at: bufferPtr, expected: expected, frame: 10_000, slot: slot)
        }
    }

    // MARK: - 3. Deferred Buffer Growth & Retirement

    func testDynamicBufferGrowthDefersDeallocation() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }

        // `MTLBuffer.contents()` autoreleases its receiver, so every step that touches the buffer
        // needs its own pool. Otherwise the test's outer pool keeps the buffer alive.
        let ring = try autoreleasepool {
            try TripleBufferRing<InkRibbonVertex>(
                device: device,
                initialCapacity: 64,
                label: "test.deferred.growth"
            )
        }
        let slot = ring.activeSlotIndex
        weak var weakOriginalBuffer: AnyObject?

        try autoreleasepool {
            let originalBuffer = ring.activeBuffer
            weakOriginalBuffer = originalBuffer as AnyObject
            XCTAssertEqual(ring.capacityPerSlot, 64)
            XCTAssertEqual(ring.retiredBufferCount(forSlot: slot), 0)

            try ring.growActiveSlot(minimumCapacity: 500)

            XCTAssertGreaterThanOrEqual(ring.capacityPerSlot, 500)
            XCTAssertEqual(ring.buffer(forSlot: slot).storageMode, .shared)
            XCTAssertFalse((ring.activeBuffer as AnyObject) === (originalBuffer as AnyObject))
            XCTAssertEqual(ring.capacity(forSlot: (slot + 1) % 3), 64)
            XCTAssertEqual(ring.capacity(forSlot: (slot + 2) % 3), 64)
        }

        // Retired buffer MUST remain strongly retained until GPU completion releases the slot.
        XCTAssertEqual(ring.retiredBufferCount(forSlot: slot), 1)
        autoreleasepool {
            XCTAssertNotNil(
                weakOriginalBuffer,
                "Retired MTLBuffer must stay alive before releaseRetiredBuffers(forSlot:)"
            )
        }

        autoreleasepool {
            ring.releaseRetiredBuffers(forSlot: slot)
        }

        XCTAssertEqual(ring.retiredBufferCount(forSlot: slot), 0)
        XCTAssertNil(
            weakOriginalBuffer,
            "Retired MTLBuffer must be released after releaseRetiredBuffers(forSlot:)"
        )

        XCTAssertThrowsError(try ring.growActiveSlot(minimumCapacity: 0)) { error in
            XCTAssertEqual(error as? MetalRingError, .invalidCapacity)
        }
        XCTAssertThrowsError(try ring.growActiveSlot(minimumCapacity: ring.maxCapacity + 1)) { error in
            XCTAssertEqual(error as? MetalRingError, .capacityLimitExceeded)
        }
    }

    // MARK: - 4. Semaphore Timeout Deadlock Prevention

    func testSemaphoreTimeoutPreventsMainThreadDeadlock() {
        let synchronizer = FrameSynchronizer(maxInFlightFrames: 3, timeoutMs: 16)

        XCTAssertTrue(synchronizer.acquireSlot())
        XCTAssertTrue(synchronizer.acquireSlot())
        XCTAssertTrue(synchronizer.acquireSlot())
        XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 3)

        let startNs = DispatchTime.now().uptimeNanoseconds
        let fourthAcquired = synchronizer.acquireSlot()
        let elapsedMs = Double(DispatchTime.now().uptimeNanoseconds - startNs) / 1_000_000.0

        XCTAssertFalse(fourthAcquired, "4th acquireSlot() must time out instead of deadlocking")
        XCTAssertGreaterThanOrEqual(
            elapsedMs,
            10.0,
            "Expected timeout wait close to 16 ms, got \(elapsedMs) ms"
        )
        XCTAssertLessThan(
            elapsedMs,
            350.0,
            "Semaphore timeout exceeded Watchdog safety ceiling (350 ms): \(elapsedMs) ms"
        )

        synchronizer.abandonSlot()
        synchronizer.abandonSlot()
        synchronizer.abandonSlot()
        XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 0)

        // Extra abandonSlot() must be safely ignored by the over-signal guard.
        synchronizer.abandonSlot()
        XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 0)

        // Subsequent acquisition must succeed immediately after permits are released.
        XCTAssertTrue(synchronizer.acquireSlot())
        synchronizer.abandonSlot()
        XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 0)

        // Verify RAII FrameSlotLease abandons automatically on early exit.
        let leasedResult: Int? = synchronizer.withAcquiredSlot { _ in
            XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 1)
            return 42
        }
        XCTAssertEqual(leasedResult, 42)
        XCTAssertEqual(synchronizer.telemetrySnapshot().inFlightCount, 0)
    }

    // MARK: - 5. Background Execution Guard

    func testBackgroundFlagBlocksFrameAcquisition() {
        let synchronizer = FrameSynchronizer(maxInFlightFrames: 3, timeoutMs: 16)
        XCTAssertFalse(synchronizer.isBackgrounded)

        synchronizer.enterBackground(waitForCommandBuffers: false)
        XCTAssertTrue(synchronizer.isBackgrounded)

        let startNs = DispatchTime.now().uptimeNanoseconds
        let acquired = synchronizer.acquireSlot()
        let elapsedMs = Double(DispatchTime.now().uptimeNanoseconds - startNs) / 1_000_000.0

        XCTAssertFalse(acquired, "acquireSlot() must return false while backgrounded")
        XCTAssertLessThan(
            elapsedMs,
            10.0,
            "Background check must short-circuit immediately without waiting for timeoutMs"
        )
        XCTAssertNil(synchronizer.acquireSlotLease())

        synchronizer.enterForeground()
        XCTAssertFalse(synchronizer.isBackgrounded)
        XCTAssertTrue(synchronizer.acquireSlot())
        synchronizer.abandonSlot()
    }

    // MARK: - 6. Zero-Copy Rust C-ABI -> MTLBuffer Integration

    func testZeroCopyRustCAbiWritesDirectlyIntoMTLBuffer() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }

        let engine = try InkEngineHandle(maxVertexCapacity: 4_096, maxStampCapacity: 512)
        XCTAssertEqual(InkEngineHandle.abiVersion, 1)
        XCTAssertEqual(InkEngineHandle.abiVersion, ink_core_abi_version())

        // StrokeNotActive (-6) MUST NOT grow or retire the MTLBuffer.
        let noStrokeRing = try TripleBufferRing<InkRibbonVertex>(
            device: device,
            initialCapacity: 2,
            label: "test.no.active.stroke"
        )
        do {
            _ = try engine.tessellateRibbonInto(ring: noStrokeRing, maxGrowthRetries: 4)
            XCTFail("Expected MetalRingError.ffiError(.strokeNotActive)")
        } catch let error as MetalRingError {
            XCTAssertEqual(error, .ffiError(.strokeNotActive))
        }
        XCTAssertEqual(noStrokeRing.capacityPerSlot, 2)
        XCTAssertEqual(noStrokeRing.retiredBufferCount(forSlot: noStrokeRing.activeSlotIndex), 0)

        // Start a real stroke and push 4 valid 240 Hz samples.
        let brush = makeFountainBrush()
        let strokeIdLo: UInt64 = 0x1122_3344_5566_7788
        let strokeIdHi: UInt64 = 0x8877_6655_4433_2211
        try engine.beginStroke(
            strokeIdLo: strokeIdLo,
            strokeIdHi: strokeIdHi,
            layerId: 0,
            brush: brush
        )
        try engine.pushSamples(makeFourSampleCurve())

        // Start with tiny capacity = 2 to force real Rust BufferTooSmall (-2) -> growActiveSlot -> retry.
        let ribbonRing = try TripleBufferRing<InkRibbonVertex>(
            device: device,
            initialCapacity: 2,
            label: "test.zerocopy.ribbon"
        )
        let activeSlot = ribbonRing.activeSlotIndex
        let result = try engine.tessellateRibbonInto(ring: ribbonRing, maxGrowthRetries: 8)

        XCTAssertTrue(result.didGrowBuffer, "Expected capacity=2 ring to trigger BufferTooSmall growth")
        XCTAssertEqual(result.firstOffset, 0)
        XCTAssertGreaterThan(result.elementCount, 2)
        XCTAssertEqual(result.patch.stroke_id_lo, strokeIdLo)
        XCTAssertEqual(result.patch.stroke_id_hi, strokeIdHi)
        XCTAssertEqual(Int(result.patch.vertex_count), result.elementCount)
        XCTAssertGreaterThanOrEqual(ribbonRing.capacityPerSlot, result.elementCount)
        XCTAssertGreaterThan(ribbonRing.retiredBufferCount(forSlot: activeSlot), 0)

        // Confirm valid finite vertices were written directly into the shared MTLBuffer.
        let vertexPtr = ribbonRing.activeBuffer.contents().assumingMemoryBound(to: InkRibbonVertex.self)
        var minX = Float.greatestFiniteMagnitude
        var maxX = -Float.greatestFiniteMagnitude
        for index in result.firstOffset..<(result.firstOffset + result.elementCount) {
            let vertex = vertexPtr[index]
            XCTAssertTrue(
                vertex.pos.0.isFinite && vertex.pos.1.isFinite,
                "Vertex \(index) position must be finite"
            )
            XCTAssertTrue(vertex.edge_dist.isFinite, "Vertex \(index) edge_dist must be finite")
            minX = min(minX, vertex.pos.0)
            maxX = max(maxX, vertex.pos.0)
        }
        XCTAssertGreaterThan(maxX, minX, "Tessellated ribbon vertices must span horizontal extent")

        ribbonRing.releaseRetiredBuffers(forSlot: activeSlot)
        XCTAssertEqual(ribbonRing.retiredBufferCount(forSlot: activeSlot), 0)

        try engine.cancelStroke()
        engine.close()
        XCTAssertTrue(engine.isClosed)
        engine.close() // Second close must be a safe no-op.
        XCTAssertEqual(engine.lastError, .invalidHandle)
    }

    func testStrokeTooLargeToDrawIsFinishedAndKeepsItsPoints() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }

        // A hair-thin dotted line this long needs far more dots than the engine has room for.
        var brush = makeFountainBrush()
        brush.brush_kind = 7 // Dashed or dotted pen
        brush.flags = 1 << 5 // LINE_PATTERN = Dotted
        brush.width_source = 0
        brush.base_width = 0.2
        let samples = (0..<4_000).map { index in
            let t = Float(index) * 0.05
            return makeSample(
                x: 160.0 + 130.0 * sin(t * 1.03),
                y: 80.0 + 70.0 * cos(t * 0.71),
                timestampSec: 1.0 + Double(index) / 240.0,
                phase: 1
            )
        }

        let engine = try InkEngineHandle()
        let ring = try TripleBufferRing<InkVertex>(
            device: device,
            initialCapacity: TripleBufferRing<InkVertex>.fullVertexCapacity,
            label: "test.too.large"
        )
        try engine.beginStroke(strokeIdLo: 7, strokeIdHi: 9, brush: brush)
        try engine.pushSamples(samples)
        let result = try engine.endStrokeInto(ring: ring)

        XCTAssertTrue(result.isTooLargeToDraw)
        XCTAssertEqual(result.vertexCount, 0)
        XCTAssertEqual(result.gestureKind, .normalStroke)
        XCTAssertEqual(result.patch.stroke_id_lo, 7)
        XCTAssertEqual(result.patch.stroke_id_hi, 9)
        XCTAssertGreaterThan(result.patch.dirty_max.0, result.patch.dirty_min.0)
        XCTAssertFalse(result.didGrowBuffer, "A larger buffer does not help")

        var points = [StrokePoint](repeating: StrokePoint(), count: samples.count)
        var written: UInt = 0
        let status = try engine.withRawHandle { handle in
            InkStatus(
                ffiRaw: ink_stroke_export_points(handle, &points, UInt(samples.count), &written)
            )
        }
        XCTAssertEqual(status, .ok)
        XCTAssertGreaterThan(written, 1_000)

        // The stroke is over: lifting the pen again is an error and the next stroke can begin.
        XCTAssertThrowsError(try engine.endStrokeInto(ring: ring)) { error in
            XCTAssertEqual(error as? MetalRingError, .ffiError(.strokeNotActive))
        }
        try engine.beginStroke(strokeIdLo: 8, strokeIdHi: 9, brush: brush)
    }

    // MARK: - 7. MetalDeviceContext & MemorylessMSAATarget

    func testMemorylessMSAATargetAndDeviceContext() throws {
        guard let device = MTLCreateSystemDefaultDevice() else {
            throw XCTSkip("No Metal GPU device available on host")
        }

        let context = try MetalDeviceContext(device: device)
        XCTAssertTrue((context.commandQueue.device as AnyObject) === (device as AnyObject))
        XCTAssertEqual(context.cachedPipelineCount, 0)
        XCTAssertNil(context.pipelineState(forKey: "missing.pipeline"))

        if context.defaultLibrary == nil {
            XCTAssertThrowsError(try context.requireDefaultLibrary()) { error in
                XCTAssertEqual(error as? MetalContextError, .defaultLibraryUnavailable)
            }
        }

        // Verify pipeline cache store, fetch, builder short-circuit, removal, and clear using a minimal inline MSL library.
        let mslSource = """
        #include <metal_stdlib>
        using namespace metal;
        struct T014TestVertOut {
            float4 position [[position]];
        };
        vertex T014TestVertOut t014_test_vert(uint vid [[vertex_id]]) {
            T014TestVertOut out;
            out.position = float4(0.0, 0.0, 0.0, 1.0);
            return out;
        }
        fragment float4 t014_test_frag() {
            return float4(1.0);
        }
        """
        let testLibrary = try device.makeLibrary(source: mslSource, options: nil)
        let pipelineDescriptor = MTLRenderPipelineDescriptor()
        pipelineDescriptor.vertexFunction = testLibrary.makeFunction(name: "t014_test_vert")
        pipelineDescriptor.fragmentFunction = testLibrary.makeFunction(name: "t014_test_frag")
        pipelineDescriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        let pipelineState = try device.makeRenderPipelineState(descriptor: pipelineDescriptor)

        context.storePipelineState(pipelineState, forKey: "t014.primary")
        XCTAssertEqual(context.cachedPipelineCount, 1)
        XCTAssertTrue(
            (context.pipelineState(forKey: "t014.primary") as AnyObject?) === (pipelineState as AnyObject)
        )

        var builderCalled = false
        let cached = try context.pipelineState(forKey: "t014.primary") {
            builderCalled = true
            return pipelineState
        }
        XCTAssertFalse(builderCalled)
        XCTAssertTrue((cached as AnyObject) === (pipelineState as AnyObject))

        context.removePipelineState(forKey: "t014.primary")
        XCTAssertNil(context.pipelineState(forKey: "t014.primary"))
        XCTAssertEqual(context.cachedPipelineCount, 0)

        context.storePipelineState(pipelineState, forKey: "t014.clear")
        context.clearPipelineCache()
        XCTAssertEqual(context.cachedPipelineCount, 0)

        // Verify zero-allocation inline telemetry ring recording and reset.
        context.recordFfiCallNanoseconds(4.0)
        context.recordCpuEncodeMicroseconds(140.0)
        context.recordGpuDurationMilliseconds(2.5)
        let snapshot = context.telemetrySnapshot()
        XCTAssertEqual(snapshot.ffiSampleCount, 1)
        XCTAssertEqual(snapshot.lastFfiCallNs, 4.0)
        XCTAssertEqual(snapshot.cpuEncodeSampleCount, 1)
        XCTAssertEqual(snapshot.lastCpuEncodeUs, 140.0)
        XCTAssertEqual(snapshot.gpuSampleCount, 1)
        XCTAssertEqual(snapshot.lastGpuDurationMs, 2.5)
        context.resetTelemetry()
        XCTAssertEqual(context.telemetrySnapshot().ffiSampleCount, 0)

        // Verify MemorylessMSAATarget render-pass setup, zero-VRAM memoryless path, reuse, and invalidate.
        let resolveDescriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm,
            width: 256,
            height: 256,
            mipmapped: false
        )
        resolveDescriptor.usage = .renderTarget
        resolveDescriptor.storageMode = .private
        guard let resolveTexture = device.makeTexture(descriptor: resolveDescriptor) else {
            throw XCTSkip("Failed to create resolve MTLTexture on host")
        }

        let msaaTarget = MemorylessMSAATarget(context: context, preferMemoryless: true)
        XCTAssertFalse(msaaTarget.hasCachedTexture)
        XCTAssertEqual(msaaTarget.allocationCount, 0)

        let pass = MTLRenderPassDescriptor()
        try msaaTarget.configureRenderPass(pass, resolveTexture: resolveTexture)

        guard let attachment = pass.colorAttachments[0] else {
            XCTFail("Expected colorAttachments[0] to be populated")
            return
        }
        XCTAssertEqual(attachment.loadAction, .clear)

        if msaaTarget.effectiveSampleCount > 1 {
            XCTAssertEqual(attachment.storeAction, .multisampleResolve)
            XCTAssertTrue((attachment.resolveTexture as AnyObject?) === (resolveTexture as AnyObject))
            XCTAssertEqual(attachment.texture?.textureType, .type2DMultisample)
            XCTAssertEqual(attachment.texture?.sampleCount, msaaTarget.effectiveSampleCount)
            XCTAssertTrue(msaaTarget.hasCachedTexture)

            if msaaTarget.isUsingMemoryless {
                XCTAssertEqual(msaaTarget.currentStorageMode, .memoryless)
                XCTAssertEqual(msaaTarget.estimatedVRAMBytes, 0)
            } else {
                XCTAssertEqual(msaaTarget.currentStorageMode, .private)
                XCTAssertGreaterThan(msaaTarget.estimatedVRAMBytes, 0)
            }

            let firstAllocCount = msaaTarget.allocationCount
            let firstTexture = msaaTarget.currentTexture
            XCTAssertEqual(firstAllocCount, 1)

            // Steady-state call with identical dimensions MUST reuse the cached texture.
            let secondPass = MTLRenderPassDescriptor()
            try msaaTarget.configureRenderPass(secondPass, resolveTexture: resolveTexture)
            XCTAssertEqual(msaaTarget.allocationCount, firstAllocCount)
            XCTAssertTrue(
                (msaaTarget.currentTexture as AnyObject?) === (firstTexture as AnyObject?)
            )

            msaaTarget.invalidate()
            XCTAssertFalse(msaaTarget.hasCachedTexture)
            XCTAssertNil(msaaTarget.currentTexture)
            XCTAssertNil(msaaTarget.currentConfiguration)
            XCTAssertEqual(msaaTarget.estimatedVRAMBytes, 0)
        } else {
            XCTAssertEqual(attachment.storeAction, .store)
            XCTAssertNil(attachment.resolveTexture)
            XCTAssertEqual(msaaTarget.estimatedVRAMBytes, 0)
        }

        XCTAssertEqual(MemorylessMSAATarget.bytesPerPixel(for: .bgra8Unorm), 4)
        XCTAssertThrowsError(
            try msaaTarget.ensureTexture(for: MSAATargetConfiguration(width: 0, height: 256))
        ) { error in
            XCTAssertEqual(error as? MSAATargetError, .invalidDimensions(width: 0, height: 256))
        }
    }
}

private extension UInt64 {
    @inline(__always)
    func rotatedLeft(by count: Int) -> UInt64 {
        let shift = UInt64(count & 63)
        if shift == 0 {
            return self
        }
        return (self &<< shift) | (self &>> (64 - shift))
    }
}
