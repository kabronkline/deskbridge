import Foundation
import UIKit

public enum PointerMode: String, CaseIterable, Identifiable, Sendable {
    case trackpad
    case direct

    public var id: String { rawValue }
    public var label: String {
        switch self {
        case .trackpad: return "Trackpad"
        case .direct: return "Direct Touch"
        }
    }
}

public enum AppRoleMode: String, CaseIterable, Identifiable, Sendable {
    case technician
    case guest

    public var id: String { rawValue }
}

@MainActor
public final class AppSettings: ObservableObject {
    public static var defaultServerURL: String {
        if let raw = Bundle.main.object(forInfoDictionaryKey: "DESKBRIDGE_SERVER_URL") as? String {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            if !trimmed.isEmpty && CodeUtils.isSafeServerURL(trimmed) {
                return trimmed
            }
        }
        return "https://support.kabronkline.com"
    }

    private enum Keys {
        static let serverURL = "db_server_url"
        static let pointerMode = "db_pointer_mode"
        static let defaultQuality = "db_default_quality"
        static let autoStartPiPGuidance = "db_auto_start_pip"
        static let guestLegalAcceptedVersion = "db_guest_legal_version"
        static let lastRoleMode = "db_last_role_mode"
        static let defaultAiMode = "db_tech_default_ai_mode"
        static let startInteractive = "db_tech_start_interactive"
        static let confirmPowerActions = "db_tech_confirm_power"
        static let confirmEndSession = "db_tech_confirm_end"
        static let useSecurityKeyByDefault = "db_tech_use_psk_default"
    }

    @Published public var serverURL: String {
        didSet {
            let trimmed = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            if CodeUtils.isSafeServerURL(trimmed) {
                UserDefaults.standard.set(trimmed.trimmingCharacters(in: CharacterSet(charactersIn: "/")), forKey: Keys.serverURL)
            }
        }
    }

    @Published public var pointerMode: PointerMode {
        didSet { UserDefaults.standard.set(pointerMode.rawValue, forKey: Keys.pointerMode) }
    }

    @Published public var defaultQuality: String {
        didSet {
            UserDefaults.standard.set(defaultQuality, forKey: Keys.defaultQuality)
            BroadcastSharedConfig.sharedDefaults?.set(defaultQuality, forKey: BroadcastSharedConfig.DefaultsKey.qualityPreset)
            DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.qualityChanged)
        }
    }

    @Published public var autoStartPiPGuidance: Bool {
        didSet { UserDefaults.standard.set(autoStartPiPGuidance, forKey: Keys.autoStartPiPGuidance) }
    }

    @Published public var guestLegalAcceptedVersion: String {
        didSet { UserDefaults.standard.set(guestLegalAcceptedVersion, forKey: Keys.guestLegalAcceptedVersion) }
    }

    @Published public var activeRole: AppRoleMode {
        didSet { UserDefaults.standard.set(activeRole.rawValue, forKey: Keys.lastRoleMode) }
    }

    @Published public var defaultAiMode: String {
        didSet { UserDefaults.standard.set(defaultAiMode, forKey: Keys.defaultAiMode) }
    }

    @Published public var startInteractive: Bool {
        didSet { UserDefaults.standard.set(startInteractive, forKey: Keys.startInteractive) }
    }

    @Published public var confirmPowerActions: Bool {
        didSet { UserDefaults.standard.set(confirmPowerActions, forKey: Keys.confirmPowerActions) }
    }

    @Published public var confirmEndSession: Bool {
        didSet { UserDefaults.standard.set(confirmEndSession, forKey: Keys.confirmEndSession) }
    }

    @Published public var useSecurityKeyByDefault: Bool {
        didSet { UserDefaults.standard.set(useSecurityKeyByDefault, forKey: Keys.useSecurityKeyByDefault) }
    }

    public var hasAcceptedCurrentGuestLegal: Bool {
        guestLegalAcceptedVersion == LegalConsent.documentVersion
    }

    public var normalizedServerURL: String {
        let trimmed = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        return CodeUtils.isSafeServerURL(trimmed) ? trimmed : Self.defaultServerURL
    }

    public init() {
        let defaults = UserDefaults.standard
        let savedServer = defaults.string(forKey: Keys.serverURL) ?? Self.defaultServerURL
        self.serverURL = CodeUtils.isSafeServerURL(savedServer) ? savedServer : Self.defaultServerURL

        let defaultPointer: PointerMode = (UIDevice.current.userInterfaceIdiom == .pad) ? .direct : .trackpad
        if let rawPointer = defaults.string(forKey: Keys.pointerMode),
           let parsed = PointerMode(rawValue: rawPointer) {
            self.pointerMode = parsed
        } else {
            self.pointerMode = defaultPointer
        }

        self.defaultQuality = defaults.string(forKey: Keys.defaultQuality) ?? "auto"
        if defaults.object(forKey: Keys.autoStartPiPGuidance) == nil {
            self.autoStartPiPGuidance = true
        } else {
            self.autoStartPiPGuidance = defaults.bool(forKey: Keys.autoStartPiPGuidance)
        }
        self.guestLegalAcceptedVersion = defaults.string(forKey: Keys.guestLegalAcceptedVersion) ?? ""
        if let rawRole = defaults.string(forKey: Keys.lastRoleMode),
           let parsedRole = AppRoleMode(rawValue: rawRole) {
            self.activeRole = parsedRole
        } else {
            self.activeRole = .technician
        }
        self.defaultAiMode = defaults.string(forKey: Keys.defaultAiMode) ?? "approve_writes"
        self.startInteractive = defaults.object(forKey: Keys.startInteractive) == nil ? true : defaults.bool(forKey: Keys.startInteractive)
        self.confirmPowerActions = defaults.object(forKey: Keys.confirmPowerActions) == nil ? true : defaults.bool(forKey: Keys.confirmPowerActions)
        self.confirmEndSession = defaults.object(forKey: Keys.confirmEndSession) == nil ? true : defaults.bool(forKey: Keys.confirmEndSession)
        self.useSecurityKeyByDefault = defaults.object(forKey: Keys.useSecurityKeyByDefault) == nil ? true : defaults.bool(forKey: Keys.useSecurityKeyByDefault)
    }
}
