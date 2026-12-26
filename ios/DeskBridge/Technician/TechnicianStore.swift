import AuthenticationServices
import Foundation
import SwiftUI

@MainActor
public final class TechnicianStore: ObservableObject {
    @Published public var isLoadingAccount = false
    @Published public var isBusy = false
    @Published public var authenticated = false
    @Published public var profile: TechnicianProfile?
    @Published public var billing: TechnicianBillingStatus?
    @Published public var legalStatus: LegalConsentStatus?
    @Published public var sessions: [SessionSummary] = []
    @Published public var historySessions: [SessionSummary] = []
    @Published public var historyNextCursor: Int64?
    @Published public var historyPolicy: SessionHistoryPolicy?
    @Published public var historyQuery = ""
    @Published public var historyLoading = false
    @Published public var devices: [UnattendedDevice] = []
    @Published public var devicesTotalCount = 0
    @Published public var devicesOnlineCount = 0
    @Published public var sessionPsks: [String: String] = [:]

    // AI & MCP
    @Published public var oauthGrants: [OAuthGrantSummary] = []
    @Published public var oauthClients: [OAuthClientSummary] = []
    @Published public var revealedOAuthClient: CreatedOAuthClientResult?
    @Published public var apiTokens: [ApiTokenSummary] = []
    @Published public var revealedApiToken: (String, String)?
    @Published public var mcpHealth: McpHealthResult?
    @Published public var mcpLoading = false

    // Admin
    @Published public var adminOverview: AdminOverviewStats?
    @Published public var adminUsers: [AdminTechnicianRecord] = []
    @Published public var adminSessions: [AdminSessionAuditRecord] = []
    @Published public var adminConsents: [AdminConsentRecord] = []
    @Published public var adminVerifications: [String: AdminConsentVerification] = [:]
    @Published public var adminBilling: [AdminBillingAccount] = []
    @Published public var adminLoading = false

    @Published public var statusMessage: String?
    @Published public var errorMessage: String?
    @Published public var showLegalSheet = false

    @Published public var latestCreatedInvite: CreatedInvite?
    @Published public var activeViewerRequest: ViewerRequest?

    public struct CreatedInvite: Identifiable, Equatable {
        public var id: String { code }
        public let code: String
        public let formattedCode: String
        public let joinURL: String
        public let psk: String?
        public let note: String
    }

    public struct ViewerRequest: Identifiable, Equatable {
        public var id: String { "\(code)-\(psk ?? "")" }
        public let code: String
        public let psk: String?
        public let note: String?
    }

    private let api = DeskBridgeAPI()
    public let storeKit = StoreKitManager()
    private let googleAuth = GoogleAuthService()
    private let settings: AppSettings
    private var pendingAppleNonce: String?

    public var currentToken: String? {
        KeychainStore.getString(for: .technicianToken)
    }

    public init(settings: AppSettings) {
        self.settings = settings
        storeKit.onVerifiedJWS = { [weak self] jws in
            guard let self, let token = self.currentToken, !token.isEmpty else { return false }
            do {
                let updated = try await self.api.verifyAppleTransaction(
                    baseURL: self.settings.normalizedServerURL,
                    token: token,
                    signedTransactionInfo: jws
                )
                self.billing = updated
                return true
            } catch {
                return false
            }
        }
        if let token = currentToken, !token.isEmpty {
            Task { await refreshAccount() }
        }
    }

    public func signInWithGoogle() async {
        await signInWithWebOAuth(provider: .google)
    }

    public func signInWithMicrosoft() async {
        await signInWithWebOAuth(provider: .microsoft)
    }

    public func signInWithWebOAuth(provider: WebAuthProvider) async {
        isBusy = true
        errorMessage = nil
        statusMessage = nil
        defer { isBusy = false }
        do {
            let token = try await googleAuth.signIn(serverURL: settings.normalizedServerURL, provider: provider)
            KeychainStore.setString(token, for: .technicianToken)
            await refreshAccount()
        } catch {
            let ns = error as NSError
            // ASWebAuthenticationSessionError.canceledLogin = 1
            if ns.domain == "com.apple.AuthenticationServices.WebAuthenticationSession" && ns.code == 1 {
                return
            }
            errorMessage = error.localizedDescription
        }
    }

    public func prepareAppleSignInRequest(_ request: ASAuthorizationAppleIDRequest) {
        let rawNonce = AppleAuthService.generateRawNonce()
        pendingAppleNonce = rawNonce
        AppleAuthService.configureRequest(request, rawNonce: rawNonce)
    }

    public func handleAppleSignInCompletion(_ result: Result<ASAuthorization, Error>) async {
        let rawNonce = pendingAppleNonce
        pendingAppleNonce = nil
        isBusy = true
        errorMessage = nil
        statusMessage = nil
        defer { isBusy = false }
        do {
            guard let creds = try AppleAuthService.extractCredentials(from: result, rawNonce: rawNonce) else {
                return
            }
            let resp = try await api.exchangeAppleNativeToken(
                baseURL: settings.normalizedServerURL,
                identityToken: creds.identityToken,
                nonce: creds.rawNonce,
                fullName: creds.fullName
            )
            KeychainStore.setString(resp.token, for: .technicianToken)
            await refreshAccount()
        } catch APIError.serverError(let status, _) where status == 404 || status == 405 {
            errorMessage = "Sign in with Apple is not yet deployed on \(settings.normalizedServerURL) (HTTP \(status)). Deploy the updated Cloudflare Worker with /api/auth/apple."
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func signInWithManualToken(_ rawToken: String) async {
        let clean = rawToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else {
            errorMessage = "Please paste a valid sign-in or Personal Access Token."
            return
        }
        isBusy = true
        errorMessage = nil
        defer { isBusy = false }
        KeychainStore.setString(clean, for: .technicianToken)
        await refreshAccount()
        if !authenticated {
            KeychainStore.remove(.technicianToken)
            errorMessage = "Token was rejected by \(settings.normalizedServerURL)."
        }
    }

    public func handleAuthCallbackURL(_ url: URL) async {
        guard let parsed = CodeUtils.parseAuthCallbackURL(url) else { return }
        guard googleAuth.consumeExpectedStateIfMatching(parsed.state) else {
            errorMessage = "Sign-in callback state did not match."
            return
        }
        KeychainStore.setString(parsed.token, for: .technicianToken)
        await refreshAccount()
    }

    public func signOut() {
        KeychainStore.remove(.technicianToken)
        authenticated = false
        profile = nil
        billing = nil
        legalStatus = nil
        sessions = []
        devices = []
        latestCreatedInvite = nil
        activeViewerRequest = nil
        statusMessage = nil
        errorMessage = nil
    }

    public func refreshAccount() async {
        guard let token = currentToken, !token.isEmpty else {
            authenticated = false
            profile = nil
            return
        }
        isLoadingAccount = true
        defer { isLoadingAccount = false }
        let base = settings.normalizedServerURL
        do {
            let me = try await api.fetchAuthMe(baseURL: base, token: token)
            authenticated = me.authenticated
            profile = me.technician
            billing = me.billing
            legalStatus = me.legal
            if me.authenticated {
                await refreshConsole()
                if me.legal?.accepted == false {
                    showLegalSheet = true
                }
            }
        } catch APIError.unauthorized {
            signOut()
            errorMessage = "Your session expired. Please sign in again."
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func refreshConsole() async {
        guard let token = currentToken, !token.isEmpty else { return }
        do {
            let snap = try await api.fetchConsoleSnapshot(baseURL: settings.normalizedServerURL, token: token)
            sessions = snap.sessions
            historyNextCursor = snap.sessionsNextCursor
            historyPolicy = snap.historyPolicy
            devices = snap.devices
            devicesTotalCount = snap.devicesTotalCount ?? snap.devices.count
            devicesOnlineCount = snap.devicesOnlineCount ?? snap.devices.filter(\.online).count
            if let b = snap.billing { billing = b }
        } catch {
            // Keep existing list on transient refresh error
        }
    }

    public func searchHistory(query: String, append: Bool = false) async {
        guard let token = currentToken, !token.isEmpty else { return }
        let clean = query.trimmingCharacters(in: .whitespacesAndNewlines)
        historyLoading = true
        defer { historyLoading = false }
        do {
            let res = try await api.fetchSessionHistory(
                baseURL: settings.normalizedServerURL,
                token: token,
                cursor: append ? historyNextCursor : nil,
                limit: 25,
                q: clean.isEmpty ? nil : clean
            )
            historyQuery = clean
            historyNextCursor = res.nextCursor
            if append {
                let seen = Set(historySessions.map(\.code))
                historySessions.append(contentsOf: res.sessions.filter { !seen.contains($0.code) })
            } else {
                historySessions = res.sessions
            }
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func exportHistoryCSV() -> URL? {
        let rows = historySessions.isEmpty ? sessions : historySessions
        func esc(_ raw: String) -> String {
            let safe = (raw.hasPrefix("=") || raw.hasPrefix("+") || raw.hasPrefix("-") || raw.hasPrefix("@")) ? "'\(raw)" : raw
            return "\"\(safe.replacingOccurrences(of: "\"", with: "\"\""))\""
        }
        var lines = ["code,status,note,guestHostname,deviceId,unattended,endReason"]
        for s in rows {
            lines.append([
                esc(s.formattedCode),
                esc(s.status),
                esc(s.note ?? ""),
                esc(s.guestHostname ?? ""),
                esc(s.deviceId ?? ""),
                esc(s.unattended == true ? "true" : "false"),
                esc(s.endReason ?? ""),
            ].joined(separator: ","))
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("deskbridge-session-history.csv")
        do {
            try lines.joined(separator: "\n").write(to: url, atomically: true, encoding: .utf8)
            return url
        } catch {
            errorMessage = error.localizedDescription
            return nil
        }
    }

    // MARK: - AI & MCP

    public func refreshMcpData() async {
        guard let token = currentToken, !token.isEmpty else { return }
        mcpLoading = true
        defer { mcpLoading = false }
        let base = settings.normalizedServerURL
        async let grants = try? api.fetchOAuthGrants(baseURL: base, token: token)
        async let clients = try? api.fetchOAuthClients(baseURL: base, token: token)
        async let tokens = try? api.fetchApiTokens(baseURL: base, token: token)
        oauthGrants = await grants ?? oauthGrants
        oauthClients = await clients ?? oauthClients
        apiTokens = await tokens ?? apiTokens
    }

    public func testMcpHealth() async {
        guard let token = currentToken, !token.isEmpty else { return }
        mcpLoading = true
        defer { mcpLoading = false }
        mcpHealth = await api.checkMcpHealth(baseURL: settings.normalizedServerURL, token: token)
    }

    public func createOAuthClient(preset: String, name: String?, redirectUris: [String]?) async {
        guard let token = currentToken, !token.isEmpty else { return }
        do {
            revealedOAuthClient = try await api.createOAuthClient(
                baseURL: settings.normalizedServerURL,
                token: token,
                preset: preset,
                name: name,
                redirectUris: redirectUris
            )
            statusMessage = "OAuth app created. Copy the secret now (shown once)."
            await refreshMcpData()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func deleteOAuthClient(clientId: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        try? await api.deleteOAuthClient(baseURL: settings.normalizedServerURL, token: token, clientId: clientId)
        await refreshMcpData()
    }

    public func revokeOAuthGrant(id: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        try? await api.revokeOAuthGrant(baseURL: settings.normalizedServerURL, token: token, id: id)
        await refreshMcpData()
    }

    public func createApiToken(name: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        do {
            let (meta, raw) = try await api.createApiToken(baseURL: settings.normalizedServerURL, token: token, name: name)
            revealedApiToken = (meta.name, raw)
            statusMessage = "API token created. Copy it now (shown once)."
            await refreshMcpData()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func revokeApiToken(id: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        try? await api.revokeApiToken(baseURL: settings.normalizedServerURL, token: token, id: id)
        await refreshMcpData()
    }

    // MARK: - Billing

    public func refreshBilling() async {
        guard let token = currentToken, !token.isEmpty else { return }
        if let b = try? await api.fetchBillingStatus(baseURL: settings.normalizedServerURL, token: token) {
            billing = b
        }
    }

    public func loadAppleProductIfNeeded() async {
        let productId = billing?.appleProductId ?? StoreKitManager.defaultProductId
        await storeKit.loadProduct(productId: productId)
    }

    public func purchaseApplePro() async {
        guard let token = currentToken, !token.isEmpty else { return }
        let productId = billing?.appleProductId ?? StoreKitManager.defaultProductId
        let appToken = billing?.appleAppAccountToken.flatMap { UUID(uuidString: $0) }
        let baseURL = settings.normalizedServerURL
        await storeKit.purchase(productId: productId, appAccountToken: appToken) { [weak self] jws in
            guard let self else { return }
            let updated = try await self.api.verifyAppleTransaction(
                baseURL: baseURL,
                token: token,
                signedTransactionInfo: jws
            )
            self.billing = updated
        }
    }

    public func restoreApplePurchases() async {
        guard let token = currentToken, !token.isEmpty else { return }
        let productId = billing?.appleProductId ?? StoreKitManager.defaultProductId
        let baseURL = settings.normalizedServerURL
        await storeKit.restorePurchases(productId: productId) { [weak self] jws in
            guard let self else { return }
            let updated = try await self.api.verifyAppleTransaction(
                baseURL: baseURL,
                token: token,
                signedTransactionInfo: jws
            )
            self.billing = updated
        }
    }

    // MARK: - Admin

    public func loadAdminAll(query: String = "") async {
        guard let token = currentToken, !token.isEmpty, billing?.isAdmin == true else { return }
        adminLoading = true
        defer { adminLoading = false }
        let base = settings.normalizedServerURL
        async let ov = try? api.fetchAdminOverview(baseURL: base, token: token)
        async let u = try? api.fetchAdminUsers(baseURL: base, token: token, q: query)
        async let s = try? api.fetchAdminSessions(baseURL: base, token: token, q: query)
        async let c = try? api.fetchAdminConsents(baseURL: base, token: token, q: query)
        async let b = try? api.fetchAdminBilling(baseURL: base, token: token, q: query)
        if let o = await ov { adminOverview = o }
        if let users = await u { adminUsers = users }
        if let sess = await s { adminSessions = sess }
        if let cons = await c { adminConsents = cons }
        if let bill = await b { adminBilling = bill }
    }

    public func verifyAdminConsent(id: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        if let v = try? await api.verifyAdminConsent(baseURL: settings.normalizedServerURL, token: token, id: id) {
            adminVerifications[id] = v
        }
    }

    public func grantPro(email: String, days: Int = 365) async {
        guard let token = currentToken, !token.isEmpty else { return }
        try? await api.adminGrantPro(baseURL: settings.normalizedServerURL, token: token, email: email, days: days)
        await loadAdminAll()
    }

    public func revokePro(email: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        try? await api.adminRevokePro(baseURL: settings.normalizedServerURL, token: token, email: email)
        await loadAdminAll()
    }

    public func signTechnicianLegalConsent() async {
        guard let token = currentToken, let email = profile?.email else { return }
        isBusy = true
        errorMessage = nil
        defer { isBusy = false }
        do {
            let key = KeychainStore.getOrCreateLegalSigningKey()
            let stmt = LegalConsentStatement(
                consentType: "technician_tos", // Exact server-validated consentType
                actorRole: "technician",
                actorEmail: email,
                deviceId: KeychainStore.getOrCreateGuestDeviceId(),
                sessionCode: nil
            )
            let submission = try LegalConsent.signConsentStatement(privateKey: key, statement: stmt)
            let receiptId = try await api.submitSignedConsent(
                baseURL: settings.normalizedServerURL,
                token: token,
                submission: submission
            )
            showLegalSheet = false
            statusMessage = "Legal agreement signed & verified (\(receiptId.prefix(8)))."
            await refreshAccount()
        } catch {
            errorMessage = "Could not record legal consent: \(error.localizedDescription)"
        }
    }

    public func createSession(note: String, useSecurityKey: Bool, openImmediately: Bool = false) async {
        guard let token = currentToken, !token.isEmpty else { return }
        isBusy = true
        errorMessage = nil
        statusMessage = nil
        defer { isBusy = false }
        do {
            let resp = try await api.createSession(
                baseURL: settings.normalizedServerURL,
                token: token,
                note: note
            )
            if let b = resp.billing { billing = b }
            let psk = useSecurityKey ? E2eePeerSession.generateSessionPsk() : nil
            if let psk {
                sessionPsks[resp.session.code] = psk
            }
            let fullJoinURL = psk.map { "\(resp.joinUrl)#k=\($0)" } ?? resp.joinUrl
            let invite = CreatedInvite(
                code: resp.session.code,
                formattedCode: resp.session.formattedCode,
                joinURL: fullJoinURL,
                psk: psk,
                note: note
            )
            latestCreatedInvite = invite
            await refreshConsole()
            if openImmediately {
                activeViewerRequest = ViewerRequest(
                    code: invite.code,
                    psk: invite.psk,
                    note: note.isEmpty ? nil : note
                )
            }
        } catch APIError.legalConsentRequired {
            showLegalSheet = true
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func openExistingSession(_ summary: SessionSummary, psk: String? = nil) {
        let matchingPsk = sessionPsks[summary.code]
            ?? ((latestCreatedInvite?.code == summary.code) ? latestCreatedInvite?.psk : psk)
        activeViewerRequest = ViewerRequest(
            code: summary.code,
            psk: matchingPsk,
            note: summary.note
        )
    }

    public func endSession(code: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        do {
            try await api.endSession(baseURL: settings.normalizedServerURL, token: token, code: code)
            if latestCreatedInvite?.code == code {
                latestCreatedInvite = nil
            }
            await refreshConsole()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func connectToDevice(deviceId: String, passcode: String?) async {
        guard let token = currentToken, !token.isEmpty else { return }
        let cleanId = CodeUtils.normalizeDeviceId(deviceId)
        guard cleanId.count == 9 else {
            errorMessage = "Enter a valid 9-digit Device ID."
            return
        }
        isBusy = true
        errorMessage = nil
        defer { isBusy = false }
        do {
            let resp = try await api.connectDevice(
                baseURL: settings.normalizedServerURL,
                token: token,
                deviceId: cleanId,
                passcode: passcode
            )
            if let b = resp.billing { billing = b }
            let trimmedPass = passcode?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let psk = trimmedPass.isEmpty
                ? nil
                : E2eePeerSession.deriveUnattendedE2eePsk(deviceId: cleanId, passcode: trimmedPass)
            activeViewerRequest = ViewerRequest(
                code: resp.session.code,
                psk: psk,
                note: resp.session.note
            )
            await refreshConsole()
        } catch APIError.legalConsentRequired {
            showLegalSheet = true
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func removeDevice(deviceId: String) async {
        guard let token = currentToken, !token.isEmpty else { return }
        do {
            try await api.removeDevice(baseURL: settings.normalizedServerURL, token: token, deviceId: deviceId)
            await refreshConsole()
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
