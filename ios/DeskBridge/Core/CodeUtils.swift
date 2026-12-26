import Foundation

public struct ParsedJoinInput: Equatable, Sendable {
    public let code: String
    public let formatted: String
    public let psk: String?
    public let serverOverride: String?

    public init(code: String, formatted: String, psk: String?, serverOverride: String?) {
        self.code = code
        self.formatted = formatted
        self.psk = psk
        self.serverOverride = serverOverride
    }
}

public struct ParsedAuthCallback: Equatable, Sendable {
    public let token: String
    public let state: String?
}

public enum CodeUtils {
    /// Strip non-digits and cap at 6 characters.
    public static func normalizeSessionCode(_ input: String) -> String {
        String(input.filter(\.isASCII).filter(\.isNumber).prefix(6))
    }

    /// Format a 6-digit support code as XXX-XXX.
    public static func formatSessionCode(_ code: String) -> String {
        let clean = normalizeSessionCode(code)
        if clean.count <= 3 { return clean }
        let split = clean.index(clean.startIndex, offsetBy: 3)
        return "\(clean[..<split])-\(clean[split...])"
    }

    public static func isValidSessionCode(_ code: String) -> Bool {
        let clean = normalizeSessionCode(code)
        return clean.count == 6 && clean.allSatisfy { $0.isASCII && $0.isNumber }
    }

    /// Strip non-digits and cap at 9 characters.
    public static func normalizeDeviceId(_ input: String) -> String {
        String(input.filter(\.isASCII).filter(\.isNumber).prefix(9))
    }

    /// Format a 9-digit device ID as XXX-XXX-XXX.
    public static func formatDeviceId(_ id: String) -> String {
        let clean = normalizeDeviceId(id)
        var parts: [String] = []
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let end = clean.index(idx, offsetBy: 3, limitedBy: clean.endIndex) ?? clean.endIndex
            parts.append(String(clean[idx..<end]))
            idx = end
        }
        return parts.joined(separator: "-")
    }

    public static func formatBytes(_ bytes: Int64) -> String {
        guard bytes >= 0 else { return "0 B" }
        let units = ["B", "KB", "MB", "GB", "TB"]
        var value = Double(bytes)
        var idx = 0
        while value >= 1024 && idx < units.count - 1 {
            value /= 1024
            idx += 1
        }
        if value >= 10 || idx == 0 {
            return String(format: "%.0f %@", value, units[idx])
        }
        return String(format: "%.1f %@", value, units[idx])
    }

    public static func formatBytes(_ bytes: UInt64) -> String {
        formatBytes(Int64(min(bytes, UInt64(Int64.max))))
    }

    /// Extract a valid `#k=` or `?k=` PSK from a raw fragment/query string.
    public static func extractPsk(fromFragmentOrQuery raw: String?) -> String? {
        guard let raw, !raw.isEmpty else { return nil }
        let clean = raw.hasPrefix("#") || raw.hasPrefix("?") ? String(raw.dropFirst()) : raw
        guard let comps = URLComponents(string: "https://deskbridge.local/?\(clean)") else {
            return nil
        }
        if let k = comps.queryItems?.first(where: { $0.name == "k" })?.value {
            let trimmed = k.trimmingCharacters(in: .whitespacesAndNewlines)
            if E2eePeerSession.isValidSessionPsk(trimmed) {
                return trimmed
            }
        }
        return nil
    }

    /// Parses a bare 6-digit code (`842915`, `842-915`), invite URL (`https://support.kabronkline.com/join/842-915#k=...`),
    /// or deep link (`deskbridge://join/842915?k=...&t=...`).
    public static func parseJoinInput(_ raw: String) -> ParsedJoinInput {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let url = URL(string: trimmed), let scheme = url.scheme?.lowercased(),
           scheme == "deskbridge" || scheme == "https" || scheme == "http" {
            let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
            var extractedCode = ""
            if scheme == "deskbridge", url.host?.lowercased() == "join" {
                extractedCode = normalizeSessionCode(url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")))
            } else {
                let parts = url.pathComponents
                if let joinIdx = parts.firstIndex(where: { $0.lowercased() == "join" }),
                   joinIdx + 1 < parts.count {
                    extractedCode = normalizeSessionCode(parts[joinIdx + 1])
                } else if let last = parts.last {
                    extractedCode = normalizeSessionCode(last)
                }
            }
            let pskFromQuery = comps?.queryItems?.first(where: { $0.name == "k" })?.value
            let pskFromFrag = extractPsk(fromFragmentOrQuery: comps?.fragment)
            let candidatePsk = [pskFromFrag, pskFromQuery]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { E2eePeerSession.isValidSessionPsk($0) }

            var serverOverride: String?
            if (scheme == "https" || scheme == "http"), let host = url.host, !host.isEmpty {
                var origin = "\(scheme)://\(host)"
                if let port = url.port {
                    origin += ":\(port)"
                }
                if isSafeServerURL(origin) {
                    serverOverride = origin
                }
            }
            return ParsedJoinInput(
                code: extractedCode,
                formatted: formatSessionCode(extractedCode),
                psk: candidatePsk,
                serverOverride: serverOverride
            )
        }

        // Plain text or dashed code
        let code = normalizeSessionCode(trimmed)
        return ParsedJoinInput(
            code: code,
            formatted: formatSessionCode(code),
            psk: nil,
            serverOverride: nil
        )
    }

    public static func parseAuthCallbackURL(_ url: URL) -> ParsedAuthCallback? {
        guard url.scheme?.lowercased() == "deskbridge",
              url.host?.lowercased() == "auth" else {
            return nil
        }
        let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
        let queryItems = comps?.queryItems ?? []
        let fragItems: [URLQueryItem]
        if let frag = comps?.fragment, !frag.isEmpty,
           let fc = URLComponents(string: "https://deskbridge.local/?\(frag)") {
            fragItems = fc.queryItems ?? []
        } else {
            fragItems = []
        }
        let allItems = queryItems + fragItems
        guard let token = allItems.first(where: { $0.name == "token" })?.value,
              !token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let state = allItems.first(where: { $0.name == "state" })?.value
        return ParsedAuthCallback(
            token: token.trimmingCharacters(in: .whitespacesAndNewlines),
            state: state
        )
    }

    public static func isSafeServerURL(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: trimmed), let scheme = url.scheme?.lowercased(),
              let host = url.host?.lowercased(), !host.isEmpty else {
            return false
        }
        if scheme == "https" { return true }
        if scheme == "http" {
            return host == "127.0.0.1" || host == "localhost" || host == "::1"
        }
        return false
    }

    public static func toWebSocketOrigin(_ serverURL: String) -> String {
        let trimmed = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        if trimmed.hasPrefix("https://") {
            return "wss://" + trimmed.dropFirst("https://".count)
        }
        if trimmed.hasPrefix("http://") {
            return "ws://" + trimmed.dropFirst("http://".count)
        }
        return "wss://\(trimmed)"
    }
}
