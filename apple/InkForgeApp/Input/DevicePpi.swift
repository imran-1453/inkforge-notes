import CoreGraphics
import Darwin
import Foundation

/// Resolves physical screen pixel density (PPI) from Apple's `hw.machine` identifier
/// for 1:1 physical centimeter and inch ruler rendering.
public enum DevicePpi: Sendable {
    public static let defaultFallbackPpi: CGFloat = 264.0
    public static let centimetersPerInch: CGFloat = 2.54

    public enum LookupResult: Equatable, Sendable {
        case known(ppi: CGFloat)
        case unknownFallback(ppi: CGFloat, machineId: String)

        public var ppi: CGFloat {
            switch self {
            case .known(let ppi), .unknownFallback(let ppi, _): ppi
            }
        }

        /// `true` when `hw.machine` was not in the verified table and the fallback PPI is used.
        public var isEstimated: Bool {
            switch self {
            case .known: false
            case .unknownFallback: true
            }
        }
    }

    public static func current() -> LookupResult {
        lookup(machineId: currentMachineIdentifier())
    }

    public static func lookup(machineId: String) -> LookupResult {
        if let ppi = verifiedPpiByMachine[machineId] { return .known(ppi: ppi) }
        return .unknownFallback(ppi: defaultFallbackPpi, machineId: machineId)
    }

    public static func pointsPerInch(screenScale: CGFloat, lookup result: LookupResult = current()) -> CGFloat {
        let safeScale = screenScale.isFinite && screenScale > 0 ? screenScale : 2.0
        return result.ppi / safeScale
    }

    public static func pointsPerCentimeter(screenScale: CGFloat, lookup result: LookupResult = current()) -> CGFloat {
        pointsPerInch(screenScale: screenScale, lookup: result) / centimetersPerInch
    }

    public static func currentMachineIdentifier() -> String {
        var size = 0
        sysctlbyname("hw.machine", nil, &size, nil, 0)
        guard size > 0 else { return "unknown" }
        var buffer = [CChar](repeating: 0, count: size)
        guard sysctlbyname("hw.machine", &buffer, &size, nil, 0) == 0 else { return "unknown" }
        let raw = String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        #if targetEnvironment(simulator)
        if raw == "arm64" || raw == "x86_64",
           let simModel = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"],
           !simModel.isEmpty {
            return simModel
        }
        #endif
        return raw.isEmpty ? "unknown" : raw
    }

    /// Verified Apple iPad `hw.machine` -> physical PPI table.
    /// Unverified models are intentionally omitted and fall back with `isEstimated == true`.
    private static let verifiedPpiByMachine: [String: CGFloat] = [
        // iPad Pro 11" (1st/2nd gen) & 12.9" (4th gen)
        "iPad8,1": 264, "iPad8,2": 264, "iPad8,3": 264, "iPad8,4": 264,
        "iPad8,9": 264, "iPad8,10": 264, "iPad8,11": 264, "iPad8,12": 264,
        // iPad mini (5th gen), Air (3rd gen), iPad (8th/9th gen)
        "iPad11,1": 326, "iPad11,2": 326,
        "iPad11,3": 264, "iPad11,4": 264, "iPad11,6": 264, "iPad11,7": 264,
        "iPad12,1": 264, "iPad12,2": 264,
        // iPad Air (4th/5th gen), Pro 11"/12.9" (M1), iPad (10th gen)
        "iPad13,1": 264, "iPad13,2": 264,
        "iPad13,4": 264, "iPad13,5": 264, "iPad13,6": 264, "iPad13,7": 264,
        "iPad13,8": 264, "iPad13,9": 264, "iPad13,10": 264, "iPad13,11": 264,
        "iPad13,16": 264, "iPad13,17": 264, "iPad13,18": 264, "iPad13,19": 264,
        // iPad mini (6th gen), Pro 11"/12.9" (M2), Air 11"/13" (M2)
        "iPad14,1": 326, "iPad14,2": 326,
        "iPad14,3": 264, "iPad14,4": 264, "iPad14,5": 264, "iPad14,6": 264,
        "iPad14,8": 264, "iPad14,9": 264, "iPad14,10": 264, "iPad14,11": 264,
        // iPad Air 11"/13" (M3) & iPad (A16)
        "iPad15,3": 264, "iPad15,4": 264, "iPad15,5": 264, "iPad15,6": 264,
        "iPad15,7": 264, "iPad15,8": 264,
        // iPad mini (7th gen, A17 Pro) & iPad Pro 11"/13" (M4)
        "iPad16,1": 326, "iPad16,2": 326,
        "iPad16,3": 264, "iPad16,4": 264, "iPad16,5": 264, "iPad16,6": 264,
    ]
}
