import Foundation

/// Shared constants, App Group storage keys, Darwin notifications, and binary IPC wire framing
/// compiled into both the main DeskBridge app and the DeskBridgeBroadcast ReplayKit extension.
public enum BroadcastSharedConfig {
    public static let appGroupID = "group.com.kabronkline.deskbridge"
    public static let broadcastExtensionBundleID = "com.kabronkline.deskbridge.broadcast"

    public static let handshakeMagic: UInt32 = 0x44425231 // "DBR1"
    public static let handshakeTokenLength = 16
    public static let handshakePacketSize = 4 + handshakeTokenLength // 20 bytes

    public static let frameMagic: UInt32 = 0x44424631 // "DBF1"
    public static let frameHeaderSize = 24
    public static let maxFramePayloadBytes = 450 * 1024
    public static let targetFramePayloadBytes = 360 * 1024

    public enum DarwinNotification {
        public static let broadcastStarted = "com.kabronkline.deskbridge.broadcast.started"
        public static let broadcastStopped = "com.kabronkline.deskbridge.broadcast.stopped"
        public static let stopRequest = "com.kabronkline.deskbridge.broadcast.stopRequest"
        public static let qualityChanged = "com.kabronkline.deskbridge.broadcast.qualityChanged"
    }

    public enum DefaultsKey {
        public static let ipcPort = "deskbridge_ipc_port"
        public static let ipcAuthTokenHex = "deskbridge_ipc_auth_token_hex"
        public static let broadcastActive = "deskbridge_broadcast_active"
        public static let qualityPreset = "deskbridge_quality_preset"
        public static let lastError = "deskbridge_broadcast_last_error"
    }

    public static var sharedDefaults: UserDefaults? {
        UserDefaults(suiteName: appGroupID)
    }

    public static func hexString(from data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    public static func data(fromHex hex: String) -> Data? {
        let clean = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        guard clean.count % 2 == 0, !clean.isEmpty else { return nil }
        var out = Data(capacity: clean.count / 2)
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let nextIdx = clean.index(idx, offsetBy: 2)
            guard let byte = UInt8(clean[idx..<nextIdx], radix: 16) else { return nil }
            out.append(byte)
            idx = nextIdx
        }
        return out
    }
}

public struct BroadcastQualitySpec: Equatable, Sendable {
    public let preset: String
    public let maxDim: Int
    public let maxFps: Double
    public let jpegQuality: CGFloat

    public var minFrameInterval: CFTimeInterval {
        1.0 / max(1.0, maxFps)
    }

    public static func from(preset: String) -> BroadcastQualitySpec {
        switch preset.lowercased() {
        case "native":
            return BroadcastQualitySpec(preset: "native", maxDim: 1280, maxFps: 8, jpegQuality: 0.65)
        case "high":
            return BroadcastQualitySpec(preset: "high", maxDim: 1120, maxFps: 6, jpegQuality: 0.58)
        case "balanced":
            return BroadcastQualitySpec(preset: "balanced", maxDim: 960, maxFps: 5, jpegQuality: 0.52)
        case "fast":
            return BroadcastQualitySpec(preset: "fast", maxDim: 720, maxFps: 8, jpegQuality: 0.42)
        default:
            return BroadcastQualitySpec(preset: "auto", maxDim: 960, maxFps: 5, jpegQuality: 0.55)
        }
    }
}

public struct BroadcastFrameHeader: Equatable, Sendable {
    public let width: UInt32
    public let height: UInt32
    public let nativeWidth: UInt32
    public let nativeHeight: UInt32
    public let payloadLength: UInt32

    public init(width: UInt32, height: UInt32, nativeWidth: UInt32, nativeHeight: UInt32, payloadLength: UInt32) {
        self.width = width
        self.height = height
        self.nativeWidth = nativeWidth
        self.nativeHeight = nativeHeight
        self.payloadLength = payloadLength
    }

    public func encode() -> Data {
        var data = Data(capacity: BroadcastSharedConfig.frameHeaderSize)
        data.appendBigEndian(BroadcastSharedConfig.frameMagic)
        data.appendBigEndian(width)
        data.appendBigEndian(height)
        data.appendBigEndian(nativeWidth)
        data.appendBigEndian(nativeHeight)
        data.appendBigEndian(payloadLength)
        return data
    }

    public static func decode(from data: Data) -> BroadcastFrameHeader? {
        guard data.count >= BroadcastSharedConfig.frameHeaderSize else { return nil }
        let magic = data.readBigEndianUInt32(at: 0)
        guard magic == BroadcastSharedConfig.frameMagic else { return nil }
        let width = data.readBigEndianUInt32(at: 4)
        let height = data.readBigEndianUInt32(at: 8)
        let nativeWidth = data.readBigEndianUInt32(at: 12)
        let nativeHeight = data.readBigEndianUInt32(at: 16)
        let payloadLength = data.readBigEndianUInt32(at: 20)
        guard payloadLength > 0, payloadLength <= UInt32(BroadcastSharedConfig.maxFramePayloadBytes) else {
            return nil
        }
        return BroadcastFrameHeader(
            width: width,
            height: height,
            nativeWidth: nativeWidth,
            nativeHeight: nativeHeight,
            payloadLength: payloadLength
        )
    }
}

public enum BroadcastHandshake {
    public static func encode(token: Data) -> Data? {
        guard token.count == BroadcastSharedConfig.handshakeTokenLength else { return nil }
        var data = Data(capacity: BroadcastSharedConfig.handshakePacketSize)
        data.appendBigEndian(BroadcastSharedConfig.handshakeMagic)
        data.append(token)
        return data
    }

    public static func decodeAndValidate(from data: Data, expectedToken: Data) -> Bool {
        guard data.count == BroadcastSharedConfig.handshakePacketSize,
              expectedToken.count == BroadcastSharedConfig.handshakeTokenLength else {
            return false
        }
        guard data.readBigEndianUInt32(at: 0) == BroadcastSharedConfig.handshakeMagic else {
            return false
        }
        let provided = data.subdata(in: 4..<BroadcastSharedConfig.handshakePacketSize)
        return constantTimeEqual(provided, expectedToken)
    }

    private static func constantTimeEqual(_ lhs: Data, _ rhs: Data) -> Bool {
        guard lhs.count == rhs.count else { return false }
        var diff: UInt8 = 0
        for (a, b) in zip(lhs, rhs) {
            diff |= (a ^ b)
        }
        return diff == 0
    }
}

public final class DarwinNotificationHelper {
    public static let shared = DarwinNotificationHelper()

    private let lock = NSLock()
    private var handlers: [String: [UUID: () -> Void]] = [:]

    private init() {}

    public static func post(_ name: String) {
        let cfName = CFNotificationName(name as CFString)
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(),
            cfName,
            nil,
            nil,
            true
        )
    }

    public func addObserver(for name: String, handler: @escaping () -> Void) -> UUID {
        let token = UUID()
        lock.lock()
        let needsRegistration = (handlers[name] == nil)
        var bucket = handlers[name] ?? [:]
        bucket[token] = handler
        handlers[name] = bucket
        lock.unlock()

        if needsRegistration {
            let cfName = name as CFString
            let center = CFNotificationCenterGetDarwinNotifyCenter()
            let observerPtr = Unmanaged.passUnretained(self).toOpaque()
            CFNotificationCenterAddObserver(
                center,
                observerPtr,
                { _, observer, notificationName, _, _ in
                    guard let observer, let notificationName else { return }
                    let helper = Unmanaged<DarwinNotificationHelper>.fromOpaque(observer).takeUnretainedValue()
                    let key = notificationName.rawValue as String
                    helper.dispatch(key)
                },
                cfName,
                nil,
                .deliverImmediately
            )
        }
        return token
    }

    public func removeObserver(for name: String, token: UUID) {
        lock.lock()
        handlers[name]?[token] = nil
        let isEmpty = (handlers[name]?.isEmpty == true)
        if isEmpty {
            handlers[name] = nil
        }
        lock.unlock()

        if isEmpty {
            let cfName = CFNotificationName(name as CFString)
            let observerPtr = Unmanaged.passUnretained(self).toOpaque()
            CFNotificationCenterRemoveObserver(
                CFNotificationCenterGetDarwinNotifyCenter(),
                observerPtr,
                cfName,
                nil
            )
        }
    }

    private func dispatch(_ name: String) {
        lock.lock()
        let callbacks = handlers[name].map { Array($0.values) } ?? []
        lock.unlock()
        for cb in callbacks {
            cb()
        }
    }
}

private extension Data {
    mutating func appendBigEndian(_ value: UInt32) {
        var be = value.bigEndian
        Swift.withUnsafeBytes(of: &be) { append(contentsOf: $0) }
    }

    func readBigEndianUInt32(at offset: Int) -> UInt32 {
        let start = index(startIndex, offsetBy: offset)
        let b0 = UInt32(self[start]) << 24
        let b1 = UInt32(self[index(after: start)]) << 16
        let b2 = UInt32(self[index(start, offsetBy: 2)]) << 8
        let b3 = UInt32(self[index(start, offsetBy: 3)])
        return b0 | b1 | b2 | b3
    }
}
