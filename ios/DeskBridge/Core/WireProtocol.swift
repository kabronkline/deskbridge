import Foundation

// MARK: - Core Protocol Models (exact parity with packages/protocol/src/index.ts & desktop/src/protocol.rs)

public struct SessionPermissions: Codable, Equatable, Sendable {
    public var viewScreen: Bool
    public var remoteControl: Bool
    public var fileTransfer: Bool
    public var clipboard: Bool
    public var audio: Bool
    public var annotations: Bool
    public var remoteTerminal: Bool

    public init(
        viewScreen: Bool = true,
        remoteControl: Bool = true,
        fileTransfer: Bool = true,
        clipboard: Bool = true,
        audio: Bool = true,
        annotations: Bool = true,
        remoteTerminal: Bool = true
    ) {
        self.viewScreen = viewScreen
        self.remoteControl = remoteControl
        self.fileTransfer = fileTransfer
        self.clipboard = clipboard
        self.audio = audio
        self.annotations = annotations
        self.remoteTerminal = remoteTerminal
    }

    public static let `default` = SessionPermissions()

    public static let iosDefault = SessionPermissions(
        viewScreen: true,
        remoteControl: true, // Used for Guided Pointers / In-App Web Co-Browsing
        fileTransfer: true,
        clipboard: true,
        audio: true,
        annotations: true,
        remoteTerminal: false
    )
}

public struct TechnicianProfile: Codable, Equatable, Sendable {
    public let email: String
    public let name: String
    public let picture: String?

    public init(email: String, name: String, picture: String? = nil) {
        self.email = email
        self.name = name
        self.picture = picture
    }
}

public struct OsPermissionsGranted: Codable, Equatable, Sendable {
    public let screenRecording: Bool
    public let accessibility: Bool

    public init(screenRecording: Bool, accessibility: Bool) {
        self.screenRecording = screenRecording
        self.accessibility = accessibility
    }
}

public struct DisplayInfo: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let sourceId: String
    public let name: String
    public let width: Int
    public let height: Int
    public let x: Int
    public let y: Int
    public let scaleFactor: Double
    public let isPrimary: Bool
    public let hdr: Bool?

    public init(
        id: String,
        sourceId: String,
        name: String,
        width: Int,
        height: Int,
        x: Int = 0,
        y: Int = 0,
        scaleFactor: Double = 1.0,
        isPrimary: Bool = true,
        hdr: Bool? = nil
    ) {
        self.id = id
        self.sourceId = sourceId
        self.name = name
        self.width = width
        self.height = height
        self.x = x
        self.y = y
        self.scaleFactor = scaleFactor
        self.isPrimary = isPrimary
        self.hdr = hdr
    }
}

public struct GuestInfo: Codable, Equatable, Sendable {
    public let hostname: String
    public let platform: String
    public let osVersion: String
    public let arch: String
    public let username: String
    public let appVersion: String
    public let deviceId: String?
    public let displays: [DisplayInfo]
    public let capabilities: [String]?
    public let shells: [String]?
    public var isElevated: Bool?
    public let canElevate: Bool?
    public var isSystem: Bool?
    public var serviceState: String?
    public var activeDesktop: String?
    public var uacPromptActive: Bool?
    public var uacSecureDesktopEnabled: Bool?
    public var canInteractWithUac: Bool?
    public let activeConsoleUser: String?
    public let permissionsGranted: OsPermissionsGranted?

    public init(
        hostname: String,
        platform: String,
        osVersion: String,
        arch: String,
        username: String,
        appVersion: String,
        deviceId: String? = nil,
        displays: [DisplayInfo],
        capabilities: [String]? = nil,
        shells: [String]? = nil,
        isElevated: Bool? = nil,
        canElevate: Bool? = nil,
        isSystem: Bool? = nil,
        serviceState: String? = nil,
        activeDesktop: String? = nil,
        uacPromptActive: Bool? = nil,
        uacSecureDesktopEnabled: Bool? = nil,
        canInteractWithUac: Bool? = nil,
        activeConsoleUser: String? = nil,
        permissionsGranted: OsPermissionsGranted? = nil
    ) {
        self.hostname = hostname
        self.platform = platform
        self.osVersion = osVersion
        self.arch = arch
        self.username = username
        self.appVersion = appVersion
        self.deviceId = deviceId
        self.displays = displays
        self.capabilities = capabilities
        self.shells = shells
        self.isElevated = isElevated
        self.canElevate = canElevate
        self.isSystem = isSystem
        self.serviceState = serviceState
        self.activeDesktop = activeDesktop
        self.uacPromptActive = uacPromptActive
        self.uacSecureDesktopEnabled = uacSecureDesktopEnabled
        self.canInteractWithUac = canInteractWithUac
        self.activeConsoleUser = activeConsoleUser
        self.permissionsGranted = permissionsGranted
    }

    public var isIOSGuidedGuest: Bool {
        capabilities?.contains("ios_guided_support") == true
            || osVersion.lowercased().hasPrefix("ios")
            || osVersion.lowercased().hasPrefix("ipados")
    }

    public var isWindowsGuest: Bool {
        platform.lowercased().hasPrefix("win")
    }
}

public struct CursorBitmap: Codable, Equatable, Sendable {
    public let mime: String
    public let data: String // standard Base64
    public let width: Int
    public let height: Int
    public let hotX: Int
    public let hotY: Int
    public let hash: String
}

public struct RelayTile: Codable, Equatable, Sendable {
    public let x: Int
    public let y: Int
    public let w: Int
    public let h: Int
    public let mime: String
    public let data: String // standard Base64

    public init(x: Int, y: Int, w: Int, h: Int, mime: String, data: String) {
        self.x = x
        self.y = y
        self.w = w
        self.h = h
        self.mime = mime
        self.data = data
    }
}

public struct SessionInfo: Codable, Equatable, Sendable {
    public let code: String
    public let formattedCode: String
    public let status: String
    public let createdAt: Int64
    public let expiresAt: Int64
    public let technician: TechnicianProfile
    public let technicianConnected: Bool
    public let guestConnected: Bool
    public let guestInfo: GuestInfo?
    public let permissions: SessionPermissions
    public let note: String?
}

public struct ChatMessage: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let sender: String // "technician" | "guest" | "system"
    public let senderName: String
    public let text: String
    public let timestamp: Int64

    public init(id: String = UUID().uuidString, sender: String, senderName: String, text: String, timestamp: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) {
        self.id = id
        self.sender = sender
        self.senderName = senderName
        self.text = text
        self.timestamp = timestamp
    }
}

public struct AnnotationPoint: Codable, Equatable, Sendable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

public struct AnnotationStroke: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let tool: String // "pen" | "highlighter" | "arrow" | "rect"
    public let color: String
    public let width: Double
    public let points: [AnnotationPoint]
    public let displayId: String?

    public init(id: String = UUID().uuidString, tool: String, color: String, width: Double, points: [AnnotationPoint], displayId: String? = nil) {
        self.id = id
        self.tool = tool
        self.color = color
        self.width = width
        self.points = points
        self.displayId = displayId
    }
}

public struct ModifiersState: Codable, Equatable, Sendable {
    public var ctrl: Bool
    public var alt: Bool
    public var shift: Bool
    public var meta: Bool

    public init(ctrl: Bool = false, alt: Bool = false, shift: Bool = false, meta: Bool = false) {
        self.ctrl = ctrl
        self.alt = alt
        self.shift = shift
        self.meta = meta
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ctrl = try c.decodeIfPresent(Bool.self, forKey: .ctrl) ?? false
        self.alt = try c.decodeIfPresent(Bool.self, forKey: .alt) ?? false
        self.shift = try c.decodeIfPresent(Bool.self, forKey: .shift) ?? false
        self.meta = try c.decodeIfPresent(Bool.self, forKey: .meta) ?? false
    }
}

public enum IceUrls: Codable, Equatable, Sendable {
    case single(String)
    case many([String])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let str = try? container.decode(String.self) {
            self = .single(str)
        } else {
            self = .many(try container.decode([String].self))
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .single(let s): try container.encode(s)
        case .many(let m): try container.encode(m)
        }
    }
}

public struct IceServerConfig: Codable, Equatable, Sendable {
    public let urls: IceUrls
    public let username: String?
    public let credential: String?
}

public struct IceCandidatePayload: Codable, Equatable, Sendable {
    public let candidate: String
    public let sdpMid: String?
    public let sdpMLineIndex: Int?
}

public struct FileEntry: Codable, Equatable, Identifiable, Sendable {
    public var id: String { path }
    public let name: String
    public let path: String
    public let isDirectory: Bool
    public let size: Int64
    public let modifiedAt: Int64

    public init(name: String, path: String, isDirectory: Bool, size: Int64, modifiedAt: Int64) {
        self.name = name
        self.path = path
        self.isDirectory = isDirectory
        self.size = size
        self.modifiedAt = modifiedAt
    }
}

public struct ShortcutEntry: Codable, Equatable, Identifiable, Sendable {
    public var id: String { path }
    public let label: String
    public let path: String

    public init(label: String, path: String) {
        self.label = label
        self.path = path
    }
}

public struct DirListResult: Codable, Equatable, Sendable {
    public let path: String
    public let parentPath: String?
    public let shortcuts: [ShortcutEntry]
    public let entries: [FileEntry]
    public let error: String?

    public init(path: String, parentPath: String?, shortcuts: [ShortcutEntry], entries: [FileEntry], error: String? = nil) {
        self.path = path
        self.parentPath = parentPath
        self.shortcuts = shortcuts
        self.entries = entries
        self.error = error
    }
}

public struct DiskTelemetry: Codable, Equatable, Identifiable, Sendable {
    public var id: String { mount }
    public let mount: String
    public let totalBytes: UInt64
    public let freeBytes: UInt64

    public init(mount: String, totalBytes: UInt64, freeBytes: UInt64) {
        self.mount = mount
        self.totalBytes = totalBytes
        self.freeBytes = freeBytes
    }
}

public struct NetTelemetry: Codable, Equatable, Identifiable, Sendable {
    public var id: String { "\(name)-\(address)" }
    public let name: String
    public let address: String
    public let family: String

    public init(name: String, address: String, family: String) {
        self.name = name
        self.address = address
        self.family = family
    }
}

public struct ProcessTelemetry: Codable, Equatable, Identifiable, Sendable {
    public var id: Int { pid }
    public let pid: Int
    public let name: String
    public let cpu: String?
    public let memory: String?
    public let parentPid: Int?
    public let exePath: String?

    public init(pid: Int, name: String, cpu: String? = nil, memory: String? = nil, parentPid: Int? = nil, exePath: String? = nil) {
        self.pid = pid
        self.name = name
        self.cpu = cpu
        self.memory = memory
        self.parentPid = parentPid
        self.exePath = exePath
    }
}

public struct SystemTelemetry: Codable, Equatable, Sendable {
    public let hostname: String
    public let platform: String
    public let osRelease: String
    public let arch: String
    public let uptimeSeconds: UInt64
    public let cpuModel: String
    public let cpuCores: Int
    public let cpuLoadPercent: Int
    public let memoryTotalBytes: UInt64
    public let memoryUsedBytes: UInt64
    public let disks: [DiskTelemetry]
    public let networkInterfaces: [NetTelemetry]
    public let processes: [ProcessTelemetry]
    public let timestamp: Int64

    public init(
        hostname: String,
        platform: String,
        osRelease: String,
        arch: String,
        uptimeSeconds: UInt64,
        cpuModel: String,
        cpuCores: Int,
        cpuLoadPercent: Int,
        memoryTotalBytes: UInt64,
        memoryUsedBytes: UInt64,
        disks: [DiskTelemetry],
        networkInterfaces: [NetTelemetry],
        processes: [ProcessTelemetry],
        timestamp: Int64
    ) {
        self.hostname = hostname
        self.platform = platform
        self.osRelease = osRelease
        self.arch = arch
        self.uptimeSeconds = uptimeSeconds
        self.cpuModel = cpuModel
        self.cpuCores = cpuCores
        self.cpuLoadPercent = cpuLoadPercent
        self.memoryTotalBytes = memoryTotalBytes
        self.memoryUsedBytes = memoryUsedBytes
        self.disks = disks
        self.networkInterfaces = networkInterfaces
        self.processes = processes
        self.timestamp = timestamp
    }
}

public struct TerminalOutput: Codable, Equatable, Sendable {
    public let stdout: String
    public let stderr: String
    public let exitCode: Int
    public let cwd: String
    public let shell: String?
    public let timedOut: Bool?

    public init(stdout: String, stderr: String, exitCode: Int, cwd: String, shell: String? = nil, timedOut: Bool? = nil) {
        self.stdout = stdout
        self.stderr = stderr
        self.exitCode = exitCode
        self.cwd = cwd
        self.shell = shell
        self.timedOut = timedOut
    }
}

// MARK: - REST API Summary Models

public struct SessionSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { code }
    public let code: String
    public let formattedCode: String
    public let ownerEmail: String?
    public let note: String?
    public let createdAt: Int64?
    public let activeAt: Int64?
    public let endedAt: Int64?
    public let endReason: String?
    public let expiresAt: Int64?
    public let status: String
    public let guestHostname: String?
    public let deviceId: String?
    public let unattended: Bool?
}

public struct UnattendedDevice: Codable, Equatable, Identifiable, Sendable {
    public var id: String { deviceId }
    public let deviceId: String
    public let name: String
    public let platform: String
    public let osVersion: String
    public let hostname: String
    public let online: Bool
    public let lastSeen: Int64?
    public let ownerEmail: String?
}

// MARK: - Dynamic JSON Helper

public enum AnyCodable: Codable, Equatable, Sendable {
    case null
    case bool(Bool)
    case int(Int)
    case double(Double)
    case string(String)
    case array([AnyCodable])
    case object([String: AnyCodable])

    public init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() {
            self = .null
        } else if let b = try? c.decode(Bool.self) {
            self = .bool(b)
        } else if let i = try? c.decode(Int.self) {
            self = .int(i)
        } else if let d = try? c.decode(Double.self) {
            self = .double(d)
        } else if let s = try? c.decode(String.self) {
            self = .string(s)
        } else if let a = try? c.decode([AnyCodable].self) {
            self = .array(a)
        } else if let o = try? c.decode([String: AnyCodable].self) {
            self = .object(o)
        } else {
            self = .null
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let b): try c.encode(b)
        case .int(let i): try c.encode(i)
        case .double(let d): try c.encode(d)
        case .string(let s): try c.encode(s)
        case .array(let a): try c.encode(a)
        case .object(let o): try c.encode(o)
        }
    }

    public var stringValue: String? {
        if case .string(let s) = self { return s }
        return nil
    }

    public var intValue: Int? {
        switch self {
        case .int(let i): return i
        case .double(let d): return Int(d)
        default: return nil
        }
    }

    public var doubleValue: Double? {
        switch self {
        case .double(let d): return d
        case .int(let i): return Double(i)
        default: return nil
        }
    }

    public var boolValue: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    public var objectValue: [String: AnyCodable]? {
        if case .object(let o) = self { return o }
        return nil
    }

    public var arrayValue: [AnyCodable]? {
        if case .array(let a) = self { return a }
        return nil
    }

    public subscript(_ key: String) -> AnyCodable? {
        if case .object(let o) = self { return o[key] }
        return nil
    }

    public func jsonString() -> String {
        let enc = JSONEncoder()
        guard let d = try? enc.encode(self), let s = String(data: d, encoding: .utf8) else {
            return "{}"
        }
        return s
    }

    public static func fromEncodable<T: Encodable>(_ value: T) -> AnyCodable {
        guard let data = try? JSONEncoder().encode(value),
              let decoded = try? JSONDecoder().decode(AnyCodable.self, from: data) else {
            return .null
        }
        return decoded
    }
}

public struct CloudflareAccountSummary: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
}

public struct TechnicianTurnStatus: Codable, Equatable, Sendable {
    public let configured: Bool
    public let source: String
    public let cloudflareAccountId: String?
    public let cloudflareAccountName: String?
    public let turnKeyId: String?
    public let turnKeyName: String?
    public let oauthAvailable: Bool
    public let scopedTokenTemplateUrl: String
    public let oauthAuthorizeUrl: String?
    public let updatedAt: Int64?
    public let lastVerifiedAt: Int64?
    public let lastError: String?
}

public struct RelayCreditPack: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let hours: Int
    public let seconds: Int
    public let priceUsdCents: Int
    public let priceLabel: String
    public let badge: String?
    public let stripePriceId: String?
    public let appleProductId: String
    public let msStoreProductId: String?
}

public struct RelayCreditLotSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { lotId }
    public let lotId: String
    public let packId: String
    public let packName: String
    public let provider: String
    public let orderId: String?
    public let invoiceUrl: String?
    public let environment: String?
    public let totalSeconds: Int
    public let remainingSeconds: Int
    public let reservedSeconds: Int
    public let availableSeconds: Int
    public let amountCents: Int
    public let currency: String
    public let purchasedAt: Int64
    public let expiresAt: Int64
    public let revokedAt: Int64?
    public let note: String?
}

public struct RelayConstraints: Codable, Equatable, Sendable {
    public let maxBitrateBps: Int
    public let fairUseBytesPerMinute: Int
    public let leaseSeconds: Int
}

public struct PaymentProvidersInfo: Codable, Equatable, Sendable {
    public let stripe: Bool
    public let stripeManagedPayments: Bool?
    public let appleIap: Bool
    public let msStoreIap: Bool?
}

public struct TechnicianRelayStatus: Codable, Equatable, Sendable {
    public let isOwner: Bool
    public let preferredMode: String
    public let effectiveMode: String
    public let ready: Bool
    public let directP2pFree: Bool?
    public let creditSecondsRemaining: Int
    public let creditSecondsTotal: Int
    public let nextExpiringAt: Int64?
    public let activeLots: [RelayCreditLotSummary]
    public let recentLots: [RelayCreditLotSummary]?
    public let ownerRelayConfigured: Bool
    public let ownerRelaySource: String
    public let ownerRelayKeyId: String?
    public let relayConstraints: RelayConstraints?
    public let paymentProviders: PaymentProvidersInfo?
    public let creditPacks: [RelayCreditPack]
    public let turnStatus: TechnicianTurnStatus
}

public struct OwnerTechnicianSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { email }
    public let email: String
    public let name: String
    public let isOwner: Bool?
    public let preferredMode: String
    public let effectiveMode: String
    public let turnLinked: Bool
    public let creditSecondsRemaining: Int
    public let creditSecondsGranted: Int?
    public let creditSecondsUsed: Int
    public let loginCount: Int?
    public let lastSeenAt: Int64?
    public let lastIp: String?
    public let latestConsentVersion: String?
}

public struct OwnerExternalIdGuard: Codable, Equatable, Sendable {
    public let allowed: Bool
    public let monthYm: String
    public let currentMau: Int
    public let maxMau: Int
    public let paused: Bool
    public let pausedUntilMonth: String?
    public let pausedReason: String?
    public let pausedAt: Int64?
}

public struct OwnerCreditLotRecord: Codable, Equatable, Identifiable, Sendable {
    public var id: String { lotId }
    public let email: String
    public let lotId: String
    public let packId: String
    public let packName: String
    public let provider: String
    public let totalSeconds: Int
    public let remainingSeconds: Int
    public let availableSeconds: Int
    public let amountCents: Int?
    public let purchasedAt: Int64
    public let expiresAt: Int64
    public let revokedAt: Int64?
    public let note: String?
}

public struct OwnerOverviewStats: Codable, Equatable, Sendable {
    public let ownerEmails: [String]
    public let sessionsTotal: Int
    public let sessionsActive: Int
    public let devicesTotal: Int
    public let devicesOnline: Int
    public let technicianCount: Int
    public let ownerRelayConfigured: Bool
    public let ownerRelaySource: String
    public let ownerRelayKeyId: String?
    public let totalPurchasedCents: Int
    public let totalCreditSecondsGranted: Int
    public let totalCreditSecondsUsed: Int
    public let totalCreditSecondsRemaining: Int
    public let externalIdGuard: OwnerExternalIdGuard?
    public let technicians: [OwnerTechnicianSummary]
    public let recentLots: [OwnerCreditLotRecord]
}

public struct SessionHistoryPolicy: Codable, Equatable, Sendable {
    public let retentionDays: Int?
    public let maxEndedSessions: Int?
    public let metadataOnly: Bool?
}

public struct DesktopStateSnapshot: Codable, Equatable, Sendable {
    public let activeDesktop: String
    public let uacPromptActive: Bool
    public let canInteractWithUac: Bool
    public let isSystem: Bool
    public let isElevated: Bool
    public let serviceState: String
    public let activeConsoleUser: String?
}

public struct OAuthGrantSummary: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let clientName: String
    public let scope: String
    public let createdAt: Int64?
    public let lastUsedAt: Int64?
}

public struct OAuthClientSummary: Codable, Equatable, Identifiable, Sendable {
    public var id: String { clientId }
    public let clientId: String
    public let clientName: String
    public let redirectUris: [String]?
    public let tokenEndpointAuthMethod: String?
    public let createdAt: Int64?
}

public struct OAuthClientEndpoints: Codable, Equatable, Sendable {
    public let mcpUrl: String
    public let authorizationUrl: String
    public let tokenUrl: String
    public let scope: String
}

public struct CreatedOAuthClientResult: Codable, Equatable, Sendable {
    public let client: OAuthClientSummary
    public let clientSecret: String
    public let endpoints: OAuthClientEndpoints
}

public struct ApiTokenSummary: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let name: String
    public let tokenPrefix: String
    public let createdAt: Int64?
    public let lastUsedAt: Int64?
}

public struct McpHealthResult: Equatable, Sendable {
    public let ok: Bool
    public let toolCount: Int?
    public let message: String

    public init(ok: Bool, toolCount: Int?, message: String) {
        self.ok = ok
        self.toolCount = toolCount
        self.message = message
    }
}

public struct LegalConsentStatus: Codable, Equatable, Sendable {
    public let currentVersion: String
    public let documentHash: String
    public let accepted: Bool
}

public struct E2eeHelloMessage: Codable, Equatable, Sendable {
    public let version: Int
    public let suite: String?
    public let role: String
    public let publicKey: String // Base64URL 133-byte uncompressed P-521 point
    public let pqPublicKey: String? // Base64URL 1568-byte ML-KEM-1024 encapsulation key (Guest)
    public let pqCiphertext: String? // Base64URL 1568-byte ML-KEM-1024 ciphertext (Technician)
    public let pqTargetEpoch: Int64?
    public let pqTargetPublicKey: String?
    public let nonce: String     // Base64URL 16 bytes
    public let hasPsk: Bool
    public let epoch: Int64

    public init(
        version: Int = 2,
        suite: String? = E2eePeerSession.suiteId,
        role: String,
        publicKey: String,
        pqPublicKey: String? = nil,
        pqCiphertext: String? = nil,
        pqTargetEpoch: Int64? = nil,
        pqTargetPublicKey: String? = nil,
        nonce: String,
        hasPsk: Bool,
        epoch: Int64
    ) {
        self.version = version
        self.suite = suite
        self.role = role
        self.publicKey = publicKey
        self.pqPublicKey = pqPublicKey
        self.pqCiphertext = pqCiphertext
        self.pqTargetEpoch = pqTargetEpoch
        self.pqTargetPublicKey = pqTargetPublicKey
        self.nonce = nonce
        self.hasPsk = hasPsk
        self.epoch = epoch
    }
}

public struct E2eeFrameMessage: Codable, Equatable, Sendable {
    public let epoch: Int64
    public let peerEpoch: Int64
    public let seq: Int64
    public let ct: String // Base64URL AES-256-GCM ciphertext || 16-byte tag

    public init(epoch: Int64, peerEpoch: Int64, seq: Int64, ct: String) {
        self.epoch = epoch
        self.peerEpoch = peerEpoch
        self.seq = seq
        self.ct = ct
    }
}

// MARK: - WireMessage Enum (tagged by "type")

public enum WireMessage: Codable, Equatable, Sendable {
    // E2EE & Lifecycle
    case e2eeHello(E2eeHelloMessage)
    case e2eeFrame(E2eeFrameMessage)
    case e2eeReady(role: String, ts: Int64)
    case lifecycleStatus(status: String)

    // Session lifecycle
    case sessionState(session: SessionInfo)
    case peerJoined(role: String, guestInfo: GuestInfo?, technician: TechnicianProfile?)
    case peerLeft(role: String, reason: String?)
    case guestHello(guestInfo: GuestInfo)
    case consentRequest(technician: TechnicianProfile, requested: SessionPermissions)
    case consentResponse(accepted: Bool, permissions: SessionPermissions, reason: String?)
    case permissionsUpdate(permissions: SessionPermissions)
    case sessionPause(paused: Bool)
    case inputLock(locked: Bool)
    case recordingState(recording: Bool)
    case sessionEnd(reason: String?)
    case ping(ts: Int64)
    case pong(ts: Int64)
    case error(code: String, message: String)

    // Transport signaling
    case rtcConfig(iceServers: [IceServerConfig])
    case rtcOffer(sdp: String)
    case rtcAnswer(sdp: String)
    case rtcIce(candidate: IceCandidatePayload)
    case transportMode(mode: String)
    case relayMode(active: Bool, transport: String)
    case relayStatus(
        active: Bool,
        policy: String,
        usedSeconds: Int?,
        remainingSeconds: Int?,
        paused: Bool?,
        exhausted: Bool?,
        message: String?
    )

    // Display & relay frames
    case displayList(displays: [DisplayInfo], activeDisplayId: String)
    case displaySelect(displayId: String)
    case relayQuality(preset: String, maxFps: Int?, scale: Double?, jpegQuality: Int?)
    case relayViewport(x: Double, y: Double, w: Double, h: Double, zoom: Double)
    case relayFrame(
        displayId: String,
        width: Int,
        height: Int,
        nativeWidth: Int?,
        nativeHeight: Int?,
        hdr: Bool?,
        mime: String,
        data: String,
        tiles: [RelayTile]?,
        seq: Int64,
        ts: Int64
    )

    // Input control
    case mouseMove(x: Double, y: Double, displayId: String?)
    case mouseDown(x: Double, y: Double, button: String, clicks: Int?, displayId: String?)
    case mouseUp(x: Double, y: Double, button: String, displayId: String?)
    case mouseWheel(x: Double, y: Double, deltaX: Double, deltaY: Double, displayId: String?)
    case cursorShape(visible: Bool, kind: String, bitmap: CursorBitmap?)
    case cursorMode(native: Bool)
    case keyDown(code: String, key: String, modifiers: ModifiersState)
    case keyUp(code: String, key: String, modifiers: ModifiersState)
    case keyType(text: String)
    case keyCombo(modifiers: [String], code: String)
    case specialAction(action: String)
    case actionNotice(action: String, ok: Bool, message: String)

    // Chat
    case chatMessage(message: ChatMessage)
    case chatHistory(messages: [ChatMessage])

    // Clipboard
    case clipboardSync(text: String)
    case clipboardRequest

    // Filesystem & transfer
    case fsListReq(requestId: String, path: String?)
    case fsListRes(requestId: String, result: DirListResult)
    case fsMkdirReq(requestId: String, path: String)
    case fsMkdirRes(requestId: String, ok: Bool, error: String?)
    case fileDownloadReq(transferId: String, remotePath: String, offset: Int64?, maxBytes: Int64?)
    case fileOffer(
        transferId: String,
        direction: String,
        fileName: String,
        totalSize: Int64,
        fullSize: Int64?,
        offset: Int64?,
        targetDir: String?,
        totalChunks: Int64
    )
    case fileChunk(transferId: String, index: Int64, data: String)
    case fileComplete(transferId: String, savedPath: String?, error: String?)
    case fileCancel(transferId: String, reason: String?)

    // Annotations & laser
    case annotateStroke(stroke: AnnotationStroke)
    case annotateLaser(x: Double, y: Double, active: Bool, displayId: String?)
    case annotateClear

    // Diagnostics & process manager
    case sysinfoReq(requestId: String)
    case sysinfoRes(requestId: String, telemetry: SystemTelemetry)
    case processKillReq(requestId: String, pid: Int)
    case processKillRes(requestId: String, pid: Int, ok: Bool, error: String?)

    // Terminal
    case termExec(requestId: String, command: String, cwd: String?, shell: String?, timeoutSec: Int?, runAs: String? = nil)
    case termOutput(requestId: String, output: TerminalOutput)

    // Background jobs, windows, UAC, registry, file manage, drag
    case termJobStart(requestId: String, command: String, cwd: String?, shell: String?, timeoutSec: Int?, runAs: String?)
    case termJobPoll(requestId: String, jobId: String, stdoutOffset: Int?, stderrOffset: Int?, maxBytes: Int?)
    case termJobCancel(requestId: String, jobId: String)
    case termJobStatus(requestId: String, job: AnyCodable)

    case windowsListReq(requestId: String)
    case windowsListRes(requestId: String, displayId: String?, windows: AnyCodable)

    case desktopState(snapshot: DesktopStateSnapshot)
    case uacStatusReq(requestId: String, includeScreenshot: Bool?)
    case uacStatusRes(requestId: String, status: AnyCodable)
    case uacRespondReq(requestId: String, action: String, username: String?, password: String?, allowKeyboardFallback: Bool?)
    case uacRespondRes(requestId: String, result: AnyCodable)

    case regReadReq(requestId: String, payload: [String: AnyCodable])
    case regReadRes(requestId: String, result: AnyCodable)
    case regSearchReq(requestId: String, payload: [String: AnyCodable])
    case regSearchRes(requestId: String, result: AnyCodable)
    case regWriteReq(requestId: String, payload: [String: AnyCodable])
    case regWriteRes(requestId: String, result: AnyCodable)
    case regDeleteReq(requestId: String, payload: [String: AnyCodable])
    case regDeleteRes(requestId: String, result: AnyCodable)

    case windowManageReq(requestId: String, payload: [String: AnyCodable])
    case windowManageRes(requestId: String, result: AnyCodable)
    case fileManageReq(requestId: String, payload: [String: AnyCodable])
    case fileManageRes(requestId: String, result: AnyCodable)
    case mouseDrag(fromX: Double, fromY: Double, toX: Double, toY: Double, button: String?, steps: Int?, displayId: String?)

    // Plaintext MCP RPC bridge (SessionRoom <-> Technician viewer)
    case mcpRpcReq(requestId: String, tool: String, args: AnyCodable, timeoutMs: Int?, approvalTimeoutMs: Int?)
    case mcpRpcState(requestId: String, state: String, queueLength: Int?, aiMode: String?)
    case mcpRpcCancel(requestId: String, reason: String?)
    case mcpRpcRes(requestId: String, ok: Bool, result: AnyCodable?, error: String?, code: String?)

    case unknown(String)

    private enum CodingKeys: String, CodingKey {
        case type
        // E2EE
        case version, suite, role, publicKey, pqPublicKey, pqCiphertext, pqTargetEpoch, pqTargetPublicKey, nonce, hasPsk, epoch, peerEpoch, seq, ct, ts
        // Session
        case status, session, guestInfo, technician, reason, requested, accepted, permissions, paused, locked, recording, code, message
        // Transport
        case iceServers, sdp, candidate, mode, transport, policy, usedSeconds, remainingSeconds, exhausted
        // Display / relay
        case displays, activeDisplayId, displayId, preset, maxFps, scale, jpegQuality, x, y, w, h, zoom
        case width, height, nativeWidth, nativeHeight, hdr, mime, data, tiles
        // Input
        case button, clicks, deltaX, deltaY, visible, kind, bitmap, native, key, modifiers, text, action, ok
        // Chat
        case messages
        // Files
        case requestId, path, parentPath, shortcuts, entries, error
        case transferId, remotePath, offset, maxBytes, direction, fileName, totalSize, fullSize, targetDir, totalChunks, index, savedPath
        // Annotations
        case stroke, active
        // Telemetry & terminal
        case telemetry, pid, command, cwd, shell, timeoutSec, stdout, stderr, exitCode, timedOut, runAs
        // Jobs / windows / UAC / MCP
        case jobId, stdoutOffset, stderrOffset, job, windows
        case activeDesktop, uacPromptActive, canInteractWithUac, isSystem, isElevated, serviceState, activeConsoleUser
        case includeScreenshot, username, password, allowKeyboardFallback, result
        case fromX, fromY, toX, toY, steps
        case tool, args, timeoutMs, approvalTimeoutMs, state, queueLength, aiMode
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let type = try c.decode(String.self, forKey: .type)
        switch type {
        case "e2ee_hello":
            self = .e2eeHello(try E2eeHelloMessage(from: decoder))
        case "e2ee_frame":
            self = .e2eeFrame(try E2eeFrameMessage(from: decoder))
        case "e2ee_ready":
            self = .e2eeReady(
                role: try c.decode(String.self, forKey: .role),
                ts: try c.decodeIfPresent(Int64.self, forKey: .ts) ?? 0
            )
        case "lifecycle_status":
            self = .lifecycleStatus(status: try c.decode(String.self, forKey: .status))
        case "session_state":
            self = .sessionState(session: try c.decode(SessionInfo.self, forKey: .session))
        case "peer_joined":
            self = .peerJoined(
                role: try c.decode(String.self, forKey: .role),
                guestInfo: try c.decodeIfPresent(GuestInfo.self, forKey: .guestInfo),
                technician: try c.decodeIfPresent(TechnicianProfile.self, forKey: .technician)
            )
        case "peer_left":
            self = .peerLeft(
                role: try c.decode(String.self, forKey: .role),
                reason: try c.decodeIfPresent(String.self, forKey: .reason)
            )
        case "guest_hello":
            self = .guestHello(guestInfo: try c.decode(GuestInfo.self, forKey: .guestInfo))
        case "consent_request":
            self = .consentRequest(
                technician: try c.decode(TechnicianProfile.self, forKey: .technician),
                requested: try c.decode(SessionPermissions.self, forKey: .requested)
            )
        case "consent_response":
            self = .consentResponse(
                accepted: try c.decode(Bool.self, forKey: .accepted),
                permissions: try c.decode(SessionPermissions.self, forKey: .permissions),
                reason: try c.decodeIfPresent(String.self, forKey: .reason)
            )
        case "permissions_update":
            self = .permissionsUpdate(permissions: try c.decode(SessionPermissions.self, forKey: .permissions))
        case "session_pause":
            self = .sessionPause(paused: try c.decode(Bool.self, forKey: .paused))
        case "input_lock":
            self = .inputLock(locked: try c.decode(Bool.self, forKey: .locked))
        case "recording_state":
            self = .recordingState(recording: try c.decode(Bool.self, forKey: .recording))
        case "session_end":
            self = .sessionEnd(reason: try c.decodeIfPresent(String.self, forKey: .reason))
        case "ping":
            self = .ping(ts: try c.decodeIfPresent(Int64.self, forKey: .ts) ?? 0)
        case "pong":
            self = .pong(ts: try c.decodeIfPresent(Int64.self, forKey: .ts) ?? 0)
        case "error":
            self = .error(
                code: try c.decodeIfPresent(String.self, forKey: .code) ?? "UNKNOWN",
                message: try c.decodeIfPresent(String.self, forKey: .message) ?? "Unknown error"
            )
        case "rtc_config":
            self = .rtcConfig(iceServers: try c.decodeIfPresent([IceServerConfig].self, forKey: .iceServers) ?? [])
        case "rtc_offer":
            self = .rtcOffer(sdp: try c.decode(String.self, forKey: .sdp))
        case "rtc_answer":
            self = .rtcAnswer(sdp: try c.decode(String.self, forKey: .sdp))
        case "rtc_ice":
            self = .rtcIce(candidate: try c.decode(IceCandidatePayload.self, forKey: .candidate))
        case "transport_mode":
            self = .transportMode(mode: try c.decode(String.self, forKey: .mode))
        case "relay_mode":
            self = .relayMode(
                active: try c.decodeIfPresent(Bool.self, forKey: .active) ?? false,
                transport: try c.decodeIfPresent(String.self, forKey: .transport) ?? "ws"
            )
        case "relay_status":
            self = .relayStatus(
                active: try c.decodeIfPresent(Bool.self, forKey: .active) ?? false,
                policy: try c.decodeIfPresent(String.self, forKey: .policy) ?? "owner_metered",
                usedSeconds: try c.decodeIfPresent(Int.self, forKey: .usedSeconds),
                remainingSeconds: try c.decodeIfPresent(Int.self, forKey: .remainingSeconds),
                paused: try c.decodeIfPresent(Bool.self, forKey: .paused),
                exhausted: try c.decodeIfPresent(Bool.self, forKey: .exhausted),
                message: try c.decodeIfPresent(String.self, forKey: .message)
            )
        case "display_list":
            self = .displayList(
                displays: try c.decodeIfPresent([DisplayInfo].self, forKey: .displays) ?? [],
                activeDisplayId: try c.decodeIfPresent(String.self, forKey: .activeDisplayId) ?? ""
            )
        case "display_select":
            self = .displaySelect(displayId: try c.decode(String.self, forKey: .displayId))
        case "relay_quality":
            self = .relayQuality(
                preset: try c.decode(String.self, forKey: .preset),
                maxFps: try c.decodeIfPresent(Int.self, forKey: .maxFps),
                scale: try c.decodeIfPresent(Double.self, forKey: .scale),
                jpegQuality: try c.decodeIfPresent(Int.self, forKey: .jpegQuality)
            )
        case "relay_viewport":
            self = .relayViewport(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                w: try c.decode(Double.self, forKey: .w),
                h: try c.decode(Double.self, forKey: .h),
                zoom: try c.decode(Double.self, forKey: .zoom)
            )
        case "relay_frame":
            self = .relayFrame(
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId) ?? "",
                width: try c.decode(Int.self, forKey: .width),
                height: try c.decode(Int.self, forKey: .height),
                nativeWidth: try c.decodeIfPresent(Int.self, forKey: .nativeWidth),
                nativeHeight: try c.decodeIfPresent(Int.self, forKey: .nativeHeight),
                hdr: try c.decodeIfPresent(Bool.self, forKey: .hdr),
                mime: try c.decode(String.self, forKey: .mime),
                data: try c.decodeIfPresent(String.self, forKey: .data) ?? "",
                tiles: try c.decodeIfPresent([RelayTile].self, forKey: .tiles),
                seq: try c.decodeIfPresent(Int64.self, forKey: .seq) ?? 0,
                ts: try c.decodeIfPresent(Int64.self, forKey: .ts) ?? 0
            )
        case "mouse_move":
            self = .mouseMove(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId)
            )
        case "mouse_down":
            self = .mouseDown(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                button: try c.decode(String.self, forKey: .button),
                clicks: try c.decodeIfPresent(Int.self, forKey: .clicks),
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId)
            )
        case "mouse_up":
            self = .mouseUp(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                button: try c.decode(String.self, forKey: .button),
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId)
            )
        case "mouse_wheel":
            self = .mouseWheel(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                deltaX: try c.decode(Double.self, forKey: .deltaX),
                deltaY: try c.decode(Double.self, forKey: .deltaY),
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId)
            )
        case "cursor_shape":
            self = .cursorShape(
                visible: try c.decodeIfPresent(Bool.self, forKey: .visible) ?? true,
                kind: try c.decodeIfPresent(String.self, forKey: .kind) ?? "default",
                bitmap: try c.decodeIfPresent(CursorBitmap.self, forKey: .bitmap)
            )
        case "cursor_mode":
            self = .cursorMode(native: try c.decodeIfPresent(Bool.self, forKey: .native) ?? false)
        case "key_down":
            self = .keyDown(
                code: try c.decode(String.self, forKey: .code),
                key: try c.decode(String.self, forKey: .key),
                modifiers: try c.decodeIfPresent(ModifiersState.self, forKey: .modifiers) ?? ModifiersState()
            )
        case "key_up":
            self = .keyUp(
                code: try c.decode(String.self, forKey: .code),
                key: try c.decode(String.self, forKey: .key),
                modifiers: try c.decodeIfPresent(ModifiersState.self, forKey: .modifiers) ?? ModifiersState()
            )
        case "key_type":
            self = .keyType(text: try c.decode(String.self, forKey: .text))
        case "key_combo":
            self = .keyCombo(
                modifiers: try c.decodeIfPresent([String].self, forKey: .modifiers) ?? [],
                code: try c.decode(String.self, forKey: .code)
            )
        case "special_action":
            self = .specialAction(action: try c.decode(String.self, forKey: .action))
        case "action_notice":
            self = .actionNotice(
                action: try c.decodeIfPresent(String.self, forKey: .action) ?? "",
                ok: try c.decodeIfPresent(Bool.self, forKey: .ok) ?? false,
                message: try c.decodeIfPresent(String.self, forKey: .message) ?? ""
            )
        case "chat_message":
            self = .chatMessage(message: try c.decode(ChatMessage.self, forKey: .message))
        case "chat_history":
            self = .chatHistory(messages: try c.decodeIfPresent([ChatMessage].self, forKey: .messages) ?? [])
        case "clipboard_sync":
            self = .clipboardSync(text: try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "clipboard_request":
            self = .clipboardRequest
        case "fs_list_req":
            self = .fsListReq(
                requestId: try c.decode(String.self, forKey: .requestId),
                path: try c.decodeIfPresent(String.self, forKey: .path)
            )
        case "fs_list_res":
            let requestId = try c.decode(String.self, forKey: .requestId)
            let result = DirListResult(
                path: try c.decodeIfPresent(String.self, forKey: .path) ?? "",
                parentPath: try c.decodeIfPresent(String.self, forKey: .parentPath),
                shortcuts: try c.decodeIfPresent([ShortcutEntry].self, forKey: .shortcuts) ?? [],
                entries: try c.decodeIfPresent([FileEntry].self, forKey: .entries) ?? [],
                error: try c.decodeIfPresent(String.self, forKey: .error)
            )
            self = .fsListRes(requestId: requestId, result: result)
        case "fs_mkdir_req":
            self = .fsMkdirReq(
                requestId: try c.decode(String.self, forKey: .requestId),
                path: try c.decode(String.self, forKey: .path)
            )
        case "fs_mkdir_res":
            self = .fsMkdirRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                ok: try c.decodeIfPresent(Bool.self, forKey: .ok) ?? false,
                error: try c.decodeIfPresent(String.self, forKey: .error)
            )
        case "file_download_req":
            self = .fileDownloadReq(
                transferId: try c.decode(String.self, forKey: .transferId),
                remotePath: try c.decode(String.self, forKey: .remotePath),
                offset: try c.decodeIfPresent(Int64.self, forKey: .offset),
                maxBytes: try c.decodeIfPresent(Int64.self, forKey: .maxBytes)
            )
        case "file_offer":
            self = .fileOffer(
                transferId: try c.decode(String.self, forKey: .transferId),
                direction: try c.decode(String.self, forKey: .direction),
                fileName: try c.decode(String.self, forKey: .fileName),
                totalSize: try c.decodeIfPresent(Int64.self, forKey: .totalSize) ?? 0,
                fullSize: try c.decodeIfPresent(Int64.self, forKey: .fullSize),
                offset: try c.decodeIfPresent(Int64.self, forKey: .offset),
                targetDir: try c.decodeIfPresent(String.self, forKey: .targetDir),
                totalChunks: try c.decodeIfPresent(Int64.self, forKey: .totalChunks) ?? 1
            )
        case "file_chunk":
            self = .fileChunk(
                transferId: try c.decode(String.self, forKey: .transferId),
                index: try c.decode(Int64.self, forKey: .index),
                data: try c.decode(String.self, forKey: .data)
            )
        case "file_complete":
            self = .fileComplete(
                transferId: try c.decode(String.self, forKey: .transferId),
                savedPath: try c.decodeIfPresent(String.self, forKey: .savedPath),
                error: try c.decodeIfPresent(String.self, forKey: .error)
            )
        case "file_cancel":
            self = .fileCancel(
                transferId: try c.decode(String.self, forKey: .transferId),
                reason: try c.decodeIfPresent(String.self, forKey: .reason)
            )
        case "annotate_stroke":
            self = .annotateStroke(stroke: try c.decode(AnnotationStroke.self, forKey: .stroke))
        case "annotate_laser":
            self = .annotateLaser(
                x: try c.decode(Double.self, forKey: .x),
                y: try c.decode(Double.self, forKey: .y),
                active: try c.decodeIfPresent(Bool.self, forKey: .active) ?? false,
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId)
            )
        case "annotate_clear":
            self = .annotateClear
        case "sysinfo_req":
            self = .sysinfoReq(requestId: try c.decode(String.self, forKey: .requestId))
        case "sysinfo_res":
            self = .sysinfoRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                telemetry: try c.decode(SystemTelemetry.self, forKey: .telemetry)
            )
        case "process_kill_req":
            self = .processKillReq(
                requestId: try c.decode(String.self, forKey: .requestId),
                pid: try c.decode(Int.self, forKey: .pid)
            )
        case "process_kill_res":
            self = .processKillRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                pid: try c.decode(Int.self, forKey: .pid),
                ok: try c.decodeIfPresent(Bool.self, forKey: .ok) ?? false,
                error: try c.decodeIfPresent(String.self, forKey: .error)
            )
        case "term_exec":
            self = .termExec(
                requestId: try c.decode(String.self, forKey: .requestId),
                command: try c.decode(String.self, forKey: .command),
                cwd: try c.decodeIfPresent(String.self, forKey: .cwd),
                shell: try c.decodeIfPresent(String.self, forKey: .shell),
                timeoutSec: try c.decodeIfPresent(Int.self, forKey: .timeoutSec),
                runAs: try c.decodeIfPresent(String.self, forKey: .runAs)
            )
        case "term_output":
            let requestId = try c.decode(String.self, forKey: .requestId)
            let output = TerminalOutput(
                stdout: try c.decodeIfPresent(String.self, forKey: .stdout) ?? "",
                stderr: try c.decodeIfPresent(String.self, forKey: .stderr) ?? "",
                exitCode: try c.decodeIfPresent(Int.self, forKey: .exitCode) ?? 0,
                cwd: try c.decodeIfPresent(String.self, forKey: .cwd) ?? "",
                shell: try c.decodeIfPresent(String.self, forKey: .shell),
                timedOut: try c.decodeIfPresent(Bool.self, forKey: .timedOut)
            )
            self = .termOutput(requestId: requestId, output: output)
        case "term_job_status":
            self = .termJobStatus(
                requestId: try c.decode(String.self, forKey: .requestId),
                job: try c.decodeIfPresent(AnyCodable.self, forKey: .job) ?? .null
            )
        case "windows_list_res":
            self = .windowsListRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                displayId: try c.decodeIfPresent(String.self, forKey: .displayId),
                windows: try c.decodeIfPresent(AnyCodable.self, forKey: .windows) ?? .array([])
            )
        case "desktop_state":
            let snap = DesktopStateSnapshot(
                activeDesktop: try c.decodeIfPresent(String.self, forKey: .activeDesktop) ?? "Default",
                uacPromptActive: try c.decodeIfPresent(Bool.self, forKey: .uacPromptActive) ?? false,
                canInteractWithUac: try c.decodeIfPresent(Bool.self, forKey: .canInteractWithUac) ?? false,
                isSystem: try c.decodeIfPresent(Bool.self, forKey: .isSystem) ?? false,
                isElevated: try c.decodeIfPresent(Bool.self, forKey: .isElevated) ?? false,
                serviceState: try c.decodeIfPresent(String.self, forKey: .serviceState) ?? "unknown",
                activeConsoleUser: try c.decodeIfPresent(String.self, forKey: .activeConsoleUser)
            )
            self = .desktopState(snapshot: snap)
        case "uac_status_res":
            self = .uacStatusRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                status: try c.decodeIfPresent(AnyCodable.self, forKey: .status) ?? .null
            )
        case "uac_respond_res":
            self = .uacRespondRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result) ?? .null
            )
        case "reg_read_res":
            self = .regReadRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result) ?? .null
            )
        case "reg_search_res":
            self = .regSearchRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result) ?? .null
            )
        case "reg_write_res":
            self = .regWriteRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result) ?? .null
            )
        case "reg_delete_res":
            self = .regDeleteRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result) ?? .null
            )
        case "window_manage_res":
            let anyObj = (try? AnyCodable(from: decoder)) ?? .null
            let reqId = try c.decode(String.self, forKey: .requestId)
            self = .windowManageRes(requestId: reqId, result: anyObj)
        case "file_manage_res":
            let anyObj = (try? AnyCodable(from: decoder)) ?? .null
            let reqId = try c.decode(String.self, forKey: .requestId)
            self = .fileManageRes(requestId: reqId, result: anyObj)
        case "mcp_rpc_req":
            self = .mcpRpcReq(
                requestId: try c.decode(String.self, forKey: .requestId),
                tool: try c.decode(String.self, forKey: .tool),
                args: try c.decodeIfPresent(AnyCodable.self, forKey: .args) ?? .object([:]),
                timeoutMs: try c.decodeIfPresent(Int.self, forKey: .timeoutMs),
                approvalTimeoutMs: try c.decodeIfPresent(Int.self, forKey: .approvalTimeoutMs)
            )
        case "mcp_rpc_cancel":
            self = .mcpRpcCancel(
                requestId: try c.decode(String.self, forKey: .requestId),
                reason: try c.decodeIfPresent(String.self, forKey: .reason)
            )
        case "mcp_rpc_state":
            self = .mcpRpcState(
                requestId: try c.decode(String.self, forKey: .requestId),
                state: try c.decode(String.self, forKey: .state),
                queueLength: try c.decodeIfPresent(Int.self, forKey: .queueLength),
                aiMode: try c.decodeIfPresent(String.self, forKey: .aiMode)
            )
        case "mcp_rpc_res":
            self = .mcpRpcRes(
                requestId: try c.decode(String.self, forKey: .requestId),
                ok: try c.decodeIfPresent(Bool.self, forKey: .ok) ?? false,
                result: try c.decodeIfPresent(AnyCodable.self, forKey: .result),
                error: try c.decodeIfPresent(String.self, forKey: .error),
                code: try c.decodeIfPresent(String.self, forKey: .code)
            )
        default:
            self = .unknown(type)
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .e2eeHello(let h):
            try c.encode("e2ee_hello", forKey: .type)
            try c.encode(h.version, forKey: .version)
            try c.encodeIfPresent(h.suite, forKey: .suite)
            try c.encode(h.role, forKey: .role)
            try c.encode(h.publicKey, forKey: .publicKey)
            try c.encodeIfPresent(h.pqPublicKey, forKey: .pqPublicKey)
            try c.encodeIfPresent(h.pqCiphertext, forKey: .pqCiphertext)
            try c.encodeIfPresent(h.pqTargetEpoch, forKey: .pqTargetEpoch)
            try c.encodeIfPresent(h.pqTargetPublicKey, forKey: .pqTargetPublicKey)
            try c.encode(h.nonce, forKey: .nonce)
            try c.encode(h.hasPsk, forKey: .hasPsk)
            try c.encode(h.epoch, forKey: .epoch)
        case .e2eeFrame(let f):
            try c.encode("e2ee_frame", forKey: .type)
            try c.encode(f.epoch, forKey: .epoch)
            try c.encode(f.peerEpoch, forKey: .peerEpoch)
            try c.encode(f.seq, forKey: .seq)
            try c.encode(f.ct, forKey: .ct)
        case .e2eeReady(let role, let ts):
            try c.encode("e2ee_ready", forKey: .type)
            try c.encode(role, forKey: .role)
            try c.encode(ts, forKey: .ts)
        case .lifecycleStatus(let status):
            try c.encode("lifecycle_status", forKey: .type)
            try c.encode(status, forKey: .status)
        case .sessionState(let session):
            try c.encode("session_state", forKey: .type)
            try c.encode(session, forKey: .session)
        case .peerJoined(let role, let guestInfo, let technician):
            try c.encode("peer_joined", forKey: .type)
            try c.encode(role, forKey: .role)
            try c.encodeIfPresent(guestInfo, forKey: .guestInfo)
            try c.encodeIfPresent(technician, forKey: .technician)
        case .peerLeft(let role, let reason):
            try c.encode("peer_left", forKey: .type)
            try c.encode(role, forKey: .role)
            try c.encodeIfPresent(reason, forKey: .reason)
        case .guestHello(let guestInfo):
            try c.encode("guest_hello", forKey: .type)
            try c.encode(guestInfo, forKey: .guestInfo)
        case .consentRequest(let technician, let requested):
            try c.encode("consent_request", forKey: .type)
            try c.encode(technician, forKey: .technician)
            try c.encode(requested, forKey: .requested)
        case .consentResponse(let accepted, let permissions, let reason):
            try c.encode("consent_response", forKey: .type)
            try c.encode(accepted, forKey: .accepted)
            try c.encode(permissions, forKey: .permissions)
            try c.encodeIfPresent(reason, forKey: .reason)
        case .permissionsUpdate(let permissions):
            try c.encode("permissions_update", forKey: .type)
            try c.encode(permissions, forKey: .permissions)
        case .sessionPause(let paused):
            try c.encode("session_pause", forKey: .type)
            try c.encode(paused, forKey: .paused)
        case .inputLock(let locked):
            try c.encode("input_lock", forKey: .type)
            try c.encode(locked, forKey: .locked)
        case .recordingState(let recording):
            try c.encode("recording_state", forKey: .type)
            try c.encode(recording, forKey: .recording)
        case .sessionEnd(let reason):
            try c.encode("session_end", forKey: .type)
            try c.encodeIfPresent(reason, forKey: .reason)
        case .ping(let ts):
            try c.encode("ping", forKey: .type)
            try c.encode(ts, forKey: .ts)
        case .pong(let ts):
            try c.encode("pong", forKey: .type)
            try c.encode(ts, forKey: .ts)
        case .error(let code, let message):
            try c.encode("error", forKey: .type)
            try c.encode(code, forKey: .code)
            try c.encode(message, forKey: .message)
        case .rtcConfig(let iceServers):
            try c.encode("rtc_config", forKey: .type)
            try c.encode(iceServers, forKey: .iceServers)
        case .rtcOffer(let sdp):
            try c.encode("rtc_offer", forKey: .type)
            try c.encode(sdp, forKey: .sdp)
        case .rtcAnswer(let sdp):
            try c.encode("rtc_answer", forKey: .type)
            try c.encode(sdp, forKey: .sdp)
        case .rtcIce(let candidate):
            try c.encode("rtc_ice", forKey: .type)
            try c.encode(candidate, forKey: .candidate)
        case .transportMode(let mode):
            try c.encode("transport_mode", forKey: .type)
            try c.encode(mode, forKey: .mode)
        case .relayMode(let active, let transport):
            try c.encode("relay_mode", forKey: .type)
            try c.encode(active, forKey: .active)
            try c.encode(transport, forKey: .transport)
        case .relayStatus(let active, let policy, let usedSeconds, let remainingSeconds, let paused, let exhausted, let message):
            try c.encode("relay_status", forKey: .type)
            try c.encode(active, forKey: .active)
            try c.encode(policy, forKey: .policy)
            try c.encodeIfPresent(usedSeconds, forKey: .usedSeconds)
            try c.encodeIfPresent(remainingSeconds, forKey: .remainingSeconds)
            try c.encodeIfPresent(paused, forKey: .paused)
            try c.encodeIfPresent(exhausted, forKey: .exhausted)
            try c.encodeIfPresent(message, forKey: .message)
        case .displayList(let displays, let activeDisplayId):
            try c.encode("display_list", forKey: .type)
            try c.encode(displays, forKey: .displays)
            try c.encode(activeDisplayId, forKey: .activeDisplayId)
        case .displaySelect(let displayId):
            try c.encode("display_select", forKey: .type)
            try c.encode(displayId, forKey: .displayId)
        case .relayQuality(let preset, let maxFps, let scale, let jpegQuality):
            try c.encode("relay_quality", forKey: .type)
            try c.encode(preset, forKey: .preset)
            try c.encodeIfPresent(maxFps, forKey: .maxFps)
            try c.encodeIfPresent(scale, forKey: .scale)
            try c.encodeIfPresent(jpegQuality, forKey: .jpegQuality)
        case .relayViewport(let x, let y, let w, let h, let zoom):
            try c.encode("relay_viewport", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(w, forKey: .w)
            try c.encode(h, forKey: .h)
            try c.encode(zoom, forKey: .zoom)
        case .relayFrame(let displayId, let width, let height, let nativeWidth, let nativeHeight, let hdr, let mime, let data, let tiles, let seq, let ts):
            try c.encode("relay_frame", forKey: .type)
            try c.encode(displayId, forKey: .displayId)
            try c.encode(width, forKey: .width)
            try c.encode(height, forKey: .height)
            try c.encodeIfPresent(nativeWidth, forKey: .nativeWidth)
            try c.encodeIfPresent(nativeHeight, forKey: .nativeHeight)
            try c.encodeIfPresent(hdr, forKey: .hdr)
            try c.encode(mime, forKey: .mime)
            try c.encode(data, forKey: .data)
            try c.encodeIfPresent(tiles, forKey: .tiles)
            try c.encode(seq, forKey: .seq)
            try c.encode(ts, forKey: .ts)
        case .mouseMove(let x, let y, let displayId):
            try c.encode("mouse_move", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .mouseDown(let x, let y, let button, let clicks, let displayId):
            try c.encode("mouse_down", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(button, forKey: .button)
            try c.encodeIfPresent(clicks, forKey: .clicks)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .mouseUp(let x, let y, let button, let displayId):
            try c.encode("mouse_up", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(button, forKey: .button)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .mouseWheel(let x, let y, let deltaX, let deltaY, let displayId):
            try c.encode("mouse_wheel", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(deltaX, forKey: .deltaX)
            try c.encode(deltaY, forKey: .deltaY)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .cursorShape(let visible, let kind, let bitmap):
            try c.encode("cursor_shape", forKey: .type)
            try c.encode(visible, forKey: .visible)
            try c.encode(kind, forKey: .kind)
            try c.encodeIfPresent(bitmap, forKey: .bitmap)
        case .cursorMode(let native):
            try c.encode("cursor_mode", forKey: .type)
            try c.encode(native, forKey: .native)
        case .keyDown(let code, let key, let modifiers):
            try c.encode("key_down", forKey: .type)
            try c.encode(code, forKey: .code)
            try c.encode(key, forKey: .key)
            try c.encode(modifiers, forKey: .modifiers)
        case .keyUp(let code, let key, let modifiers):
            try c.encode("key_up", forKey: .type)
            try c.encode(code, forKey: .code)
            try c.encode(key, forKey: .key)
            try c.encode(modifiers, forKey: .modifiers)
        case .keyType(let text):
            try c.encode("key_type", forKey: .type)
            try c.encode(text, forKey: .text)
        case .keyCombo(let modifiers, let code):
            try c.encode("key_combo", forKey: .type)
            try c.encode(modifiers, forKey: .modifiers)
            try c.encode(code, forKey: .code)
        case .specialAction(let action):
            try c.encode("special_action", forKey: .type)
            try c.encode(action, forKey: .action)
        case .actionNotice(let action, let ok, let message):
            try c.encode("action_notice", forKey: .type)
            try c.encode(action, forKey: .action)
            try c.encode(ok, forKey: .ok)
            try c.encode(message, forKey: .message)
        case .chatMessage(let message):
            try c.encode("chat_message", forKey: .type)
            try c.encode(message, forKey: .message)
        case .chatHistory(let messages):
            try c.encode("chat_history", forKey: .type)
            try c.encode(messages, forKey: .messages)
        case .clipboardSync(let text):
            try c.encode("clipboard_sync", forKey: .type)
            try c.encode(text, forKey: .text)
        case .clipboardRequest:
            try c.encode("clipboard_request", forKey: .type)
        case .fsListReq(let requestId, let path):
            try c.encode("fs_list_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encodeIfPresent(path, forKey: .path)
        case .fsListRes(let requestId, let result):
            try c.encode("fs_list_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result.path, forKey: .path)
            try c.encode(result.parentPath, forKey: .parentPath)
            try c.encode(result.shortcuts, forKey: .shortcuts)
            try c.encode(result.entries, forKey: .entries)
            try c.encodeIfPresent(result.error, forKey: .error)
        case .fsMkdirReq(let requestId, let path):
            try c.encode("fs_mkdir_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(path, forKey: .path)
        case .fsMkdirRes(let requestId, let ok, let error):
            try c.encode("fs_mkdir_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(ok, forKey: .ok)
            try c.encodeIfPresent(error, forKey: .error)
        case .fileDownloadReq(let transferId, let remotePath, let offset, let maxBytes):
            try c.encode("file_download_req", forKey: .type)
            try c.encode(transferId, forKey: .transferId)
            try c.encode(remotePath, forKey: .remotePath)
            try c.encodeIfPresent(offset, forKey: .offset)
            try c.encodeIfPresent(maxBytes, forKey: .maxBytes)
        case .fileOffer(let transferId, let direction, let fileName, let totalSize, let fullSize, let offset, let targetDir, let totalChunks):
            try c.encode("file_offer", forKey: .type)
            try c.encode(transferId, forKey: .transferId)
            try c.encode(direction, forKey: .direction)
            try c.encode(fileName, forKey: .fileName)
            try c.encode(totalSize, forKey: .totalSize)
            try c.encodeIfPresent(fullSize, forKey: .fullSize)
            try c.encodeIfPresent(offset, forKey: .offset)
            try c.encodeIfPresent(targetDir, forKey: .targetDir)
            try c.encode(totalChunks, forKey: .totalChunks)
        case .fileChunk(let transferId, let index, let data):
            try c.encode("file_chunk", forKey: .type)
            try c.encode(transferId, forKey: .transferId)
            try c.encode(index, forKey: .index)
            try c.encode(data, forKey: .data)
        case .fileComplete(let transferId, let savedPath, let error):
            try c.encode("file_complete", forKey: .type)
            try c.encode(transferId, forKey: .transferId)
            try c.encodeIfPresent(savedPath, forKey: .savedPath)
            try c.encodeIfPresent(error, forKey: .error)
        case .fileCancel(let transferId, let reason):
            try c.encode("file_cancel", forKey: .type)
            try c.encode(transferId, forKey: .transferId)
            try c.encodeIfPresent(reason, forKey: .reason)
        case .annotateStroke(let stroke):
            try c.encode("annotate_stroke", forKey: .type)
            try c.encode(stroke, forKey: .stroke)
        case .annotateLaser(let x, let y, let active, let displayId):
            try c.encode("annotate_laser", forKey: .type)
            try c.encode(x, forKey: .x)
            try c.encode(y, forKey: .y)
            try c.encode(active, forKey: .active)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .annotateClear:
            try c.encode("annotate_clear", forKey: .type)
        case .sysinfoReq(let requestId):
            try c.encode("sysinfo_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
        case .sysinfoRes(let requestId, let telemetry):
            try c.encode("sysinfo_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(telemetry, forKey: .telemetry)
        case .processKillReq(let requestId, let pid):
            try c.encode("process_kill_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(pid, forKey: .pid)
        case .processKillRes(let requestId, let pid, let ok, let error):
            try c.encode("process_kill_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(pid, forKey: .pid)
            try c.encode(ok, forKey: .ok)
            try c.encodeIfPresent(error, forKey: .error)
        case .termExec(let requestId, let command, let cwd, let shell, let timeoutSec, let runAs):
            try c.encode("term_exec", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(command, forKey: .command)
            try c.encodeIfPresent(cwd, forKey: .cwd)
            try c.encodeIfPresent(shell, forKey: .shell)
            try c.encodeIfPresent(timeoutSec, forKey: .timeoutSec)
            try c.encodeIfPresent(runAs, forKey: .runAs)
        case .termOutput(let requestId, let output):
            try c.encode("term_output", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(output.stdout, forKey: .stdout)
            try c.encode(output.stderr, forKey: .stderr)
            try c.encode(output.exitCode, forKey: .exitCode)
            try c.encode(output.cwd, forKey: .cwd)
            try c.encodeIfPresent(output.shell, forKey: .shell)
            try c.encodeIfPresent(output.timedOut, forKey: .timedOut)
        case .termJobStart(let requestId, let command, let cwd, let shell, let timeoutSec, let runAs):
            try c.encode("term_job_start", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(command, forKey: .command)
            try c.encodeIfPresent(cwd, forKey: .cwd)
            try c.encodeIfPresent(shell, forKey: .shell)
            try c.encodeIfPresent(timeoutSec, forKey: .timeoutSec)
            try c.encodeIfPresent(runAs, forKey: .runAs)
        case .termJobPoll(let requestId, let jobId, let stdoutOffset, let stderrOffset, let maxBytes):
            try c.encode("term_job_poll", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(jobId, forKey: .jobId)
            try c.encodeIfPresent(stdoutOffset, forKey: .stdoutOffset)
            try c.encodeIfPresent(stderrOffset, forKey: .stderrOffset)
            try c.encodeIfPresent(maxBytes, forKey: .maxBytes)
        case .termJobCancel(let requestId, let jobId):
            try c.encode("term_job_cancel", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(jobId, forKey: .jobId)
        case .termJobStatus(let requestId, let job):
            try c.encode("term_job_status", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(job, forKey: .job)
        case .windowsListReq(let requestId):
            try c.encode("windows_list_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
        case .windowsListRes(let requestId, let displayId, let windows):
            try c.encode("windows_list_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encodeIfPresent(displayId, forKey: .displayId)
            try c.encode(windows, forKey: .windows)
        case .desktopState(let snap):
            try c.encode("desktop_state", forKey: .type)
            try c.encode(snap.activeDesktop, forKey: .activeDesktop)
            try c.encode(snap.uacPromptActive, forKey: .uacPromptActive)
            try c.encode(snap.canInteractWithUac, forKey: .canInteractWithUac)
            try c.encode(snap.isSystem, forKey: .isSystem)
            try c.encode(snap.isElevated, forKey: .isElevated)
            try c.encode(snap.serviceState, forKey: .serviceState)
            try c.encodeIfPresent(snap.activeConsoleUser, forKey: .activeConsoleUser)
        case .uacStatusReq(let requestId, let includeScreenshot):
            try c.encode("uac_status_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encodeIfPresent(includeScreenshot, forKey: .includeScreenshot)
        case .uacStatusRes(let requestId, let status):
            try c.encode("uac_status_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(status, forKey: .status)
        case .uacRespondReq(let requestId, let action, let username, let password, let allowKeyboardFallback):
            try c.encode("uac_respond_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(action, forKey: .action)
            try c.encodeIfPresent(username, forKey: .username)
            try c.encodeIfPresent(password, forKey: .password)
            try c.encodeIfPresent(allowKeyboardFallback, forKey: .allowKeyboardFallback)
        case .uacRespondRes(let requestId, let result):
            try c.encode("uac_respond_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result, forKey: .result)
        case .regReadReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("reg_read_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .regReadRes(let requestId, let result):
            try c.encode("reg_read_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result, forKey: .result)
        case .regSearchReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("reg_search_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .regSearchRes(let requestId, let result):
            try c.encode("reg_search_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result, forKey: .result)
        case .regWriteReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("reg_write_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .regWriteRes(let requestId, let result):
            try c.encode("reg_write_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result, forKey: .result)
        case .regDeleteReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("reg_delete_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .regDeleteRes(let requestId, let result):
            try c.encode("reg_delete_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(result, forKey: .result)
        case .windowManageReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("window_manage_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .windowManageRes(let requestId, let result):
            if case .object(var dict) = result {
                dict["type"] = .string("window_manage_res")
                dict["requestId"] = .string(requestId)
                try dict.encode(to: encoder)
            } else {
                try c.encode("window_manage_res", forKey: .type)
                try c.encode(requestId, forKey: .requestId)
            }
        case .fileManageReq(let requestId, let payload):
            var flat = payload
            flat["type"] = .string("file_manage_req")
            flat["requestId"] = .string(requestId)
            try flat.encode(to: encoder)
        case .fileManageRes(let requestId, let result):
            if case .object(var dict) = result {
                dict["type"] = .string("file_manage_res")
                dict["requestId"] = .string(requestId)
                try dict.encode(to: encoder)
            } else {
                try c.encode("file_manage_res", forKey: .type)
                try c.encode(requestId, forKey: .requestId)
            }
        case .mouseDrag(let fromX, let fromY, let toX, let toY, let button, let steps, let displayId):
            try c.encode("mouse_drag", forKey: .type)
            try c.encode(fromX, forKey: .fromX)
            try c.encode(fromY, forKey: .fromY)
            try c.encode(toX, forKey: .toX)
            try c.encode(toY, forKey: .toY)
            try c.encodeIfPresent(button, forKey: .button)
            try c.encodeIfPresent(steps, forKey: .steps)
            try c.encodeIfPresent(displayId, forKey: .displayId)
        case .mcpRpcReq(let requestId, let tool, let args, let timeoutMs, let approvalTimeoutMs):
            try c.encode("mcp_rpc_req", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(tool, forKey: .tool)
            try c.encode(args, forKey: .args)
            try c.encodeIfPresent(timeoutMs, forKey: .timeoutMs)
            try c.encodeIfPresent(approvalTimeoutMs, forKey: .approvalTimeoutMs)
        case .mcpRpcState(let requestId, let state, let queueLength, let aiMode):
            try c.encode("mcp_rpc_state", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(state, forKey: .state)
            try c.encodeIfPresent(queueLength, forKey: .queueLength)
            try c.encodeIfPresent(aiMode, forKey: .aiMode)
        case .mcpRpcCancel(let requestId, let reason):
            try c.encode("mcp_rpc_cancel", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encodeIfPresent(reason, forKey: .reason)
        case .mcpRpcRes(let requestId, let ok, let result, let error, let code):
            try c.encode("mcp_rpc_res", forKey: .type)
            try c.encode(requestId, forKey: .requestId)
            try c.encode(ok, forKey: .ok)
            try c.encodeIfPresent(result, forKey: .result)
            try c.encodeIfPresent(error, forKey: .error)
            try c.encodeIfPresent(code, forKey: .code)
        case .unknown(let rawType):
            try c.encode(rawType, forKey: .type)
        }
    }
}
