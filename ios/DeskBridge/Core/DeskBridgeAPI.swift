import Foundation

public struct AuthProvidersInfo: Codable, Sendable, Equatable {
    public let google: Bool?
    public let microsoft: Bool?
    public let apple: Bool?
    public let appleNative: Bool?
}

public struct AuthMeResponse: Codable, Sendable {
    public let authenticated: Bool
    public let technician: TechnicianProfile?
    public let turnStatus: TechnicianTurnStatus?
    public let relayStatus: TechnicianRelayStatus?
    public let legal: LegalConsentStatus?
    public let authProviders: AuthProvidersInfo?
}

public struct AppleNativeAuthResponse: Codable, Sendable {
    public let ok: Bool
    public let token: String
    public let technician: TechnicianProfile
}

public struct ConsoleSnapshotResponse: Codable, Sendable {
    public let sessions: [SessionSummary]
    public let sessionsNextCursor: Int64?
    public let sessionsHasMore: Bool?
    public let devices: [UnattendedDevice]
    public let devicesTotalCount: Int?
    public let devicesOnlineCount: Int?
    public let turnStatus: TechnicianTurnStatus?
    public let relayStatus: TechnicianRelayStatus?
    public let historyPolicy: SessionHistoryPolicy?
}

public struct RelayStatusResponse: Codable, Sendable {
    public let ok: Bool?
    public let created: Bool?
    public let lot: RelayCreditLotSummary?
    public let relayStatus: TechnicianRelayStatus?
}

public struct IceServersResponse: Codable, Sendable {
    public let iceServers: [IceServerConfig]
    public let mode: String?
    public let turnEscalationRequired: Bool?
    public let creditSecondsRemaining: Int?
}

public struct CreateSessionResponse: Codable, Sendable {
    public let session: SessionInfo
    public let joinUrl: String
    public let codeEntryUrl: String?
    public let protocolUrl: String?
}

public struct ConnectDeviceResponse: Codable, Sendable {
    public let session: SessionInfo
}

public struct TurnStatusResponse: Codable, Sendable {
    public let turnStatus: TechnicianTurnStatus?
    public let pendingAccounts: [CloudflareAccountSummary]?
    public let iceServerCount: Int?
    public let needsAccountSelection: Bool?
    public let accounts: [CloudflareAccountSummary]?
    public let error: String?
}

public struct PublicSessionCheck: Codable, Sendable {
    public let exists: Bool
    public let code: String?
    public let formattedCode: String?
    public let status: String?
    public let technicianName: String?
    public let technicianPicture: String?
    public let technicianConnected: Bool?
    public let guestConnected: Bool?
    public let expiresAt: Int64?
    public let error: String?
}

public struct SessionHistoryResponse: Codable, Sendable {
    public let sessions: [SessionSummary]
    public let nextCursor: Int64?
    public let hasMore: Bool?
}

private struct ConsentReceiptResponse: Codable {
    struct ConsentIDBody: Codable {
        let id: String
    }
    let ok: Bool
    let consent: ConsentIDBody?
}

private struct ServerErrorBody: Codable {
    let error: String?
    let code: String?
    let legalVersion: String?
    let turnStatus: TechnicianTurnStatus?
    let relayStatus: TechnicianRelayStatus?
}

public enum APIError: Error, LocalizedError, Equatable {
    case invalidURL
    case unauthorized
    case legalConsentRequired(message: String, version: String?)
    case turnRequired(message: String, turnStatus: TechnicianTurnStatus?, relayStatus: TechnicianRelayStatus?)
    case serverError(status: Int, message: String)
    case invalidResponse

    public var errorDescription: String? {
        switch self {
        case .invalidURL:
            return "Invalid DeskBridge server URL."
        case .unauthorized:
            return "Your Technician sign-in expired. Please sign in again."
        case .legalConsentRequired(let message, _):
            return message
        case .turnRequired(let message, _, _):
            return message
        case .serverError(let status, let message):
            return message.isEmpty ? "Server returned HTTP \(status)." : message
        case .invalidResponse:
            return "Unexpected response from DeskBridge server."
        }
    }
}

public final class DeskBridgeAPI: Sendable {
    private let session: URLSession
    private let decoder = JSONDecoder()
    private let encoder = JSONEncoder()

    public init(session: URLSession? = nil) {
        if let session {
            self.session = session
        } else {
            let config = URLSessionConfiguration.default
            config.timeoutIntervalForRequest = 15
            config.timeoutIntervalForResource = 30
            self.session = URLSession(configuration: config)
        }
    }

    private func makeRequest(
        baseURL: String,
        path: String,
        method: String = "GET",
        token: String? = nil,
        body: Data? = nil,
        queryItems: [URLQueryItem]? = nil
    ) throws -> URLRequest {
        let cleanBase = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard var comps = URLComponents(string: "\(cleanBase)\(path)") else {
            throw APIError.invalidURL
        }
        if let queryItems, !queryItems.isEmpty {
            comps.queryItems = queryItems
        }
        guard let url = comps.url else { throw APIError.invalidURL }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("DeskBridge-iOS/\(LegalConsent.appVersionString())", forHTTPHeaderField: "User-Agent")
        if let token = token?.trimmingCharacters(in: .whitespacesAndNewlines), !token.isEmpty {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    private func perform<T: Decodable>(_ request: URLRequest, as type: T.Type) async throws -> T {
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw APIError.invalidResponse
        }
        if (200...299).contains(http.statusCode) {
            return try decoder.decode(T.self, from: data)
        }
        throw parseHTTPError(status: http.statusCode, data: data)
    }

    private func parseHTTPError(status: Int, data: Data) -> APIError {
        let body = try? decoder.decode(ServerErrorBody.self, from: data)
        let msg = body?.error ?? String(data: data, encoding: .utf8) ?? ""
        if status == 401 {
            return .unauthorized
        }
        if status == 451 || body?.code == "LEGAL_CONSENT_REQUIRED" {
            return .legalConsentRequired(
                message: msg.isEmpty ? "Legal agreement consent is required before continuing." : msg,
                version: body?.legalVersion
            )
        }
        if status == 412 || body?.code == "RELAY_REQUIRED" || body?.code == "TURN_REQUIRED" {
            return .turnRequired(
                message: msg.isEmpty ? "Configure a relay option in Relay & Account before starting sessions." : msg,
                turnStatus: body?.turnStatus ?? body?.relayStatus?.turnStatus,
                relayStatus: body?.relayStatus
            )
        }
        return .serverError(status: status, message: msg)
    }

    public func fetchAuthMe(baseURL: String, token: String) async throws -> AuthMeResponse {
        let req = try makeRequest(baseURL: baseURL, path: "/api/auth/me", token: token)
        return try await perform(req, as: AuthMeResponse.self)
    }

    public func fetchConsoleSnapshot(
        baseURL: String,
        token: String,
        sessionsLimit: Int = 25,
        devicesLimit: Int = 50
    ) async throws -> ConsoleSnapshotResponse {
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/console",
            token: token,
            queryItems: [
                URLQueryItem(name: "sessionsLimit", value: String(sessionsLimit)),
                URLQueryItem(name: "devicesLimit", value: String(devicesLimit)),
            ]
        )
        return try await perform(req, as: ConsoleSnapshotResponse.self)
    }

    public func createSession(baseURL: String, token: String, note: String) async throws -> CreateSessionResponse {
        let payload = try encoder.encode(["note": note.trimmingCharacters(in: .whitespacesAndNewlines)])
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/sessions",
            method: "POST",
            token: token,
            body: payload
        )
        return try await perform(req, as: CreateSessionResponse.self)
    }

    public func checkPublicSession(baseURL: String, code: String) async throws -> PublicSessionCheck {
        let clean = CodeUtils.normalizeSessionCode(code)
        let req = try makeRequest(baseURL: baseURL, path: "/api/sessions/\(clean)")
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else {
            throw APIError.invalidResponse
        }
        if let decoded = try? decoder.decode(PublicSessionCheck.self, from: data) {
            return decoded
        }
        if http.statusCode == 404 {
            return PublicSessionCheck(
                exists: false, code: clean, formattedCode: CodeUtils.formatSessionCode(clean),
                status: nil, technicianName: nil, technicianPicture: nil,
                technicianConnected: nil, guestConnected: nil, expiresAt: nil,
                error: "Session not found or expired."
            )
        }
        throw parseHTTPError(status: http.statusCode, data: data)
    }

    public func endSession(baseURL: String, token: String, code: String) async throws {
        let clean = CodeUtils.normalizeSessionCode(code)
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/sessions/\(clean)/end",
            method: "POST",
            token: token
        )
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        if !(200...299).contains(http.statusCode) {
            throw parseHTTPError(status: http.statusCode, data: data)
        }
    }

    public func fetchSessionHistory(
        baseURL: String,
        token: String,
        cursor: Int64? = nil,
        limit: Int = 25,
        q: String? = nil
    ) async throws -> SessionHistoryResponse {
        var items = [URLQueryItem(name: "limit", value: String(limit))]
        if let cursor { items.append(URLQueryItem(name: "cursor", value: String(cursor))) }
        if let q, !q.isEmpty { items.append(URLQueryItem(name: "q", value: q)) }
        let req = try makeRequest(baseURL: baseURL, path: "/api/sessions/history", token: token, queryItems: items)
        return try await perform(req, as: SessionHistoryResponse.self)
    }

    public func connectDevice(
        baseURL: String,
        token: String,
        deviceId: String,
        passcode: String?
    ) async throws -> ConnectDeviceResponse {
        let cleanId = CodeUtils.normalizeDeviceId(deviceId)
        let trimmedPass = passcode?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let bodyDict: [String: String]
        if !trimmedPass.isEmpty {
            let authSecret = E2eePeerSession.deriveUnattendedAuthSecret(deviceId: cleanId, passcode: trimmedPass)
            bodyDict = ["passcode": authSecret]
        } else {
            bodyDict = [:]
        }
        let body = try encoder.encode(bodyDict)
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/devices/\(cleanId)/connect",
            method: "POST",
            token: token,
            body: body
        )
        return try await perform(req, as: ConnectDeviceResponse.self)
    }

    public func removeDevice(baseURL: String, token: String, deviceId: String) async throws {
        let cleanId = CodeUtils.normalizeDeviceId(deviceId)
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/devices/\(cleanId)",
            method: "DELETE",
            token: token
        )
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        if !(200...299).contains(http.statusCode) {
            throw parseHTTPError(status: http.statusCode, data: data)
        }
    }

    public func exchangeAppleNativeToken(
        baseURL: String,
        identityToken: String,
        nonce: String,
        fullName: String?
    ) async throws -> AppleNativeAuthResponse {
        struct AppleAuthPayload: Encodable {
            let identityToken: String
            let nonce: String
            let fullName: String?
        }
        let body = try encoder.encode(
            AppleAuthPayload(identityToken: identityToken, nonce: nonce, fullName: fullName)
        )
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/auth/apple",
            method: "POST",
            body: body
        )
        return try await perform(req, as: AppleNativeAuthResponse.self)
    }

    public func submitSignedConsent(
        baseURL: String,
        token: String?,
        submission: SignedConsentSubmission
    ) async throws -> String {
        let body = try encoder.encode(submission)
        let req = try makeRequest(
            baseURL: baseURL,
            path: "/api/legal/consent",
            method: "POST",
            token: token,
            body: body
        )
        let resp = try await perform(req, as: ConsentReceiptResponse.self)
        guard resp.ok else {
            throw APIError.serverError(status: 400, message: "Server rejected legal consent receipt.")
        }
        return resp.consent?.id ?? "recorded"
    }

    // MARK: - API Tokens, OAuth Apps & Grants

    public func fetchApiTokens(baseURL: String, token: String) async throws -> [ApiTokenSummary] {
        struct Res: Codable { let tokens: [ApiTokenSummary]? }
        let req = try makeRequest(baseURL: baseURL, path: "/api/tokens", token: token, queryItems: [URLQueryItem(name: "limit", value: "50")])
        return try await perform(req, as: Res.self).tokens ?? []
    }

    public func createApiToken(baseURL: String, token: String, name: String) async throws -> (ApiTokenSummary, String) {
        struct Res: Codable { let token: ApiTokenSummary; let rawToken: String }
        let body = try encoder.encode(["name": name.isEmpty ? "iOS CLI" : name])
        let req = try makeRequest(baseURL: baseURL, path: "/api/tokens", method: "POST", token: token, body: body)
        let r = try await perform(req, as: Res.self)
        return (r.token, r.rawToken)
    }

    public func revokeApiToken(baseURL: String, token: String, id: String) async throws {
        let req = try makeRequest(baseURL: baseURL, path: "/api/tokens/\(id)", method: "DELETE", token: token)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func fetchOAuthGrants(baseURL: String, token: String) async throws -> [OAuthGrantSummary] {
        struct Res: Codable { let grants: [OAuthGrantSummary]? }
        let req = try makeRequest(baseURL: baseURL, path: "/api/oauth/grants", token: token, queryItems: [URLQueryItem(name: "limit", value: "50")])
        return try await perform(req, as: Res.self).grants ?? []
    }

    public func revokeOAuthGrant(baseURL: String, token: String, id: String) async throws {
        let req = try makeRequest(baseURL: baseURL, path: "/api/oauth/grants/\(id)", method: "DELETE", token: token)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func fetchOAuthClients(baseURL: String, token: String) async throws -> [OAuthClientSummary] {
        struct Res: Codable { let clients: [OAuthClientSummary]? }
        let req = try makeRequest(baseURL: baseURL, path: "/api/oauth/clients", token: token)
        return try await perform(req, as: Res.self).clients ?? []
    }

    public func createOAuthClient(
        baseURL: String,
        token: String,
        preset: String,
        name: String?,
        redirectUris: [String]?
    ) async throws -> CreatedOAuthClientResult {
        struct Payload: Encodable {
            let preset: String
            let name: String?
            let redirectUris: [String]?
        }
        let body = try encoder.encode(Payload(preset: preset, name: name, redirectUris: redirectUris))
        let req = try makeRequest(baseURL: baseURL, path: "/api/oauth/clients", method: "POST", token: token, body: body)
        return try await perform(req, as: CreatedOAuthClientResult.self)
    }

    public func deleteOAuthClient(baseURL: String, token: String, clientId: String) async throws {
        let req = try makeRequest(baseURL: baseURL, path: "/api/oauth/clients/\(clientId)", method: "DELETE", token: token)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func checkMcpHealth(baseURL: String, token: String) async -> McpHealthResult {
        do {
            let prmReq = try makeRequest(baseURL: baseURL, path: "/.well-known/oauth-protected-resource")
            let asmReq = try makeRequest(baseURL: baseURL, path: "/.well-known/oauth-authorization-server")
            async let prmResp = session.data(for: prmReq)
            async let asmResp = session.data(for: asmReq)
            let ((_, r1), (_, r2)) = try await (prmResp, asmResp)
            guard let h1 = r1 as? HTTPURLResponse, (200...299).contains(h1.statusCode),
                  let h2 = r2 as? HTTPURLResponse, (200...299).contains(h2.statusCode) else {
                return McpHealthResult(ok: false, toolCount: nil, message: "OAuth discovery failed.")
            }
            let rpcBody = try JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": 1, "method": "tools/list"])
            let mcpReq = try makeRequest(baseURL: baseURL, path: "/mcp", method: "POST", token: token, body: rpcBody)
            let (mData, mResp) = try await session.data(for: mcpReq)
            guard let hm = mResp as? HTTPURLResponse, (200...299).contains(hm.statusCode) else {
                return McpHealthResult(ok: false, toolCount: nil, message: "MCP endpoint returned HTTP \((mResp as? HTTPURLResponse)?.statusCode ?? 0)")
            }
            let jsonObj = try? JSONSerialization.jsonObject(with: mData) as? [String: Any]
            let tools = ((jsonObj?["result"] as? [String: Any])?["tools"] as? [Any])?.count
            return McpHealthResult(
                ok: true,
                toolCount: tools,
                message: "Online · OAuth 2.1 + PKCE verified" + (tools.map { " · \($0) tools ready" } ?? "")
            )
        } catch {
            return McpHealthResult(ok: false, toolCount: nil, message: error.localizedDescription)
        }
    }

    // MARK: - BYO Cloudflare TURN Onboarding

    public func cloudflareOAuthStartURL(baseURL: String, token: String) -> URL? {
        let cleanBase = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard var comps = URLComponents(string: "\(cleanBase)/api/turn/cloudflare/oauth/start") else {
            return nil
        }
        comps.queryItems = [
            URLQueryItem(name: "return_to", value: "desktop"),
            URLQueryItem(name: "token", value: token.trimmingCharacters(in: .whitespacesAndNewlines)),
        ]
        return comps.url
    }

    public func fetchTurnStatus(baseURL: String, token: String) async throws -> TurnStatusResponse {
        let req = try makeRequest(baseURL: baseURL, path: "/api/turn/cloudflare/status", token: token)
        return try await perform(req, as: TurnStatusResponse.self)
    }

    public func provisionTurnWithToken(
        baseURL: String,
        token: String,
        apiToken: String,
        accountId: String? = nil
    ) async throws -> TurnStatusResponse {
        struct Body: Encodable {
            let apiToken: String
            let accountId: String?
        }
        let body = try encoder.encode(Body(
            apiToken: apiToken.trimmingCharacters(in: .whitespacesAndNewlines),
            accountId: accountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? accountId?.trimmingCharacters(in: .whitespacesAndNewlines) : nil
        ))
        let req = try makeRequest(baseURL: baseURL, path: "/api/turn/cloudflare/provision-token", method: "POST", token: token, body: body)
        return try await perform(req, as: TurnStatusResponse.self)
    }

    public func saveManualTurnKey(
        baseURL: String,
        token: String,
        turnKeyId: String,
        turnApiToken: String
    ) async throws -> TurnStatusResponse {
        struct Body: Encodable {
            let turnKeyId: String
            let turnApiToken: String
        }
        let body = try encoder.encode(Body(
            turnKeyId: turnKeyId.trimmingCharacters(in: .whitespacesAndNewlines),
            turnApiToken: turnApiToken.trimmingCharacters(in: .whitespacesAndNewlines)
        ))
        let req = try makeRequest(baseURL: baseURL, path: "/api/turn/cloudflare/manual", method: "POST", token: token, body: body)
        return try await perform(req, as: TurnStatusResponse.self)
    }

    public func testTurnKey(baseURL: String, token: String) async throws -> TurnStatusResponse {
        let req = try makeRequest(baseURL: baseURL, path: "/api/turn/cloudflare/test", method: "POST", token: token, body: Data("{}".utf8))
        return try await perform(req, as: TurnStatusResponse.self)
    }

    public func disconnectTurnKey(baseURL: String, token: String) async throws -> TurnStatusResponse {
        let req = try makeRequest(baseURL: baseURL, path: "/api/turn/cloudflare", method: "DELETE", token: token)
        return try await perform(req, as: TurnStatusResponse.self)
    }

    // MARK: - Metered Relay Modes, Apple StoreKit 2 & Owner Dashboard

    public func fetchRelayStatus(baseURL: String, token: String) async throws -> RelayStatusResponse {
        let req = try makeRequest(baseURL: baseURL, path: "/api/relay/status", token: token)
        return try await perform(req, as: RelayStatusResponse.self)
    }

    public func setRelayPreferenceMode(baseURL: String, token: String, preferredMode: String) async throws -> RelayStatusResponse {
        let body = try encoder.encode(["preferredMode": preferredMode])
        let req = try makeRequest(baseURL: baseURL, path: "/api/relay/mode", method: "POST", token: token, body: body)
        return try await perform(req, as: RelayStatusResponse.self)
    }

    public func verifyApplePurchase(baseURL: String, token: String, signedTransactionInfo: String) async throws -> RelayStatusResponse {
        let body = try encoder.encode(["signedTransactionInfo": signedTransactionInfo])
        let req = try makeRequest(baseURL: baseURL, path: "/api/billing/apple/verify", method: "POST", token: token, body: body)
        return try await perform(req, as: RelayStatusResponse.self)
    }

    public func fetchIceServers(baseURL: String, token: String, includeTurn: Bool = false, code: String? = nil) async throws -> IceServersResponse {
        var items: [URLQueryItem] = []
        if includeTurn { items.append(URLQueryItem(name: "includeTurn", value: "1")) }
        if let code, !code.isEmpty { items.append(URLQueryItem(name: "code", value: code)) }
        let req = try makeRequest(baseURL: baseURL, path: "/api/ice", token: token, queryItems: items)
        return try await perform(req, as: IceServersResponse.self)
    }

    public func fetchOwnerOverview(baseURL: String, token: String) async throws -> OwnerOverviewStats {
        let req = try makeRequest(baseURL: baseURL, path: "/api/owner/overview", token: token)
        return try await perform(req, as: OwnerOverviewStats.self)
    }

    public func configureOwnerInstanceTurn(
        baseURL: String,
        token: String,
        action: String,
        turnKeyId: String? = nil,
        turnApiToken: String? = nil
    ) async throws {
        struct Payload: Encodable {
            let action: String
            let turnKeyId: String?
            let turnApiToken: String?
        }
        let body = try encoder.encode(Payload(action: action, turnKeyId: turnKeyId, turnApiToken: turnApiToken))
        let req = try makeRequest(baseURL: baseURL, path: "/api/owner/turn", method: "POST", token: token, body: body)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func ownerGrantCredits(baseURL: String, token: String, email: String, hours: Double, note: String?) async throws {
        struct Payload: Encodable {
            let email: String
            let hours: Double
            let note: String?
        }
        let body = try encoder.encode(Payload(email: email, hours: hours, note: note))
        let req = try makeRequest(baseURL: baseURL, path: "/api/owner/credits/grant", method: "POST", token: token, body: body)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func ownerRevokeCreditLot(baseURL: String, token: String, lotId: String) async throws {
        let body = try encoder.encode(["lotId": lotId])
        let req = try makeRequest(baseURL: baseURL, path: "/api/owner/credits/revoke", method: "POST", token: token, body: body)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }

    public func ownerExternalIdGuard(baseURL: String, token: String, action: String) async throws {
        let body = try encoder.encode(["action": action])
        let req = try makeRequest(baseURL: baseURL, path: "/api/owner/external-id-guard", method: "POST", token: token, body: body)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw parseHTTPError(status: (response as? HTTPURLResponse)?.statusCode ?? 400, data: data)
        }
    }
}
