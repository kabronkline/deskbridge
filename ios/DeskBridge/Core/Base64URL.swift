import Foundation

public extension Data {
    /// Base64URL encoding without padding (RFC 4648 §5), matching TypeScript & Rust DeskBridge E2EE/legal modules.
    func base64URLEncodedString() -> String {
        base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    /// Decode a Base64URL string (tolerant of optional padding and surrounding whitespace).
    init?(base64URLEncoded input: String) {
        let clean = input
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = clean.count % 4
        let padded: String
        if remainder == 0 {
            padded = clean
        } else if remainder == 1 {
            return nil
        } else {
            padded = clean + String(repeating: "=", count: 4 - remainder)
        }
        guard let decoded = Data(base64Encoded: padded) else {
            return nil
        }
        self = decoded
    }
}
