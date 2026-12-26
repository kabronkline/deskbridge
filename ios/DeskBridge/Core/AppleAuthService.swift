import AuthenticationServices
import CryptoKit
import Foundation

public struct AppleNativeCredentials: Sendable, Equatable {
    public let identityToken: String
    public let rawNonce: String
    public let fullName: String?

    public init(identityToken: String, rawNonce: String, fullName: String?) {
        self.identityToken = identityToken
        self.rawNonce = rawNonce
        self.fullName = fullName
    }
}

public enum AppleAuthService {
    public static func generateRawNonce() -> String {
        E2eePeerSession.randomBytes(count: 32).base64URLEncodedString()
    }

    public static func sha512Hex(_ input: String) -> String {
        let digest = SHA512.hash(data: Data(input.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func formatFullName(_ components: PersonNameComponents?) -> String? {
        guard let components else { return nil }
        let parts = [components.givenName, components.familyName]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return parts.isEmpty ? nil : parts.joined(separator: " ")
    }

    public static func configureRequest(_ request: ASAuthorizationAppleIDRequest, rawNonce: String) {
        request.requestedScopes = [.fullName, .email]
        request.nonce = sha512Hex(rawNonce)
    }

    /// Returns nil if the user canceled the Sign in with Apple prompt.
    public static func extractCredentials(
        from result: Result<ASAuthorization, Error>,
        rawNonce: String?
    ) throws -> AppleNativeCredentials? {
        switch result {
        case .failure(let error):
            if let authErr = error as? ASAuthorizationError, authErr.code == .canceled {
                return nil
            }
            throw error
        case .success(let auth):
            guard let credential = auth.credential as? ASAuthorizationAppleIDCredential else {
                throw APIError.serverError(status: 400, message: "Unexpected Apple credential response.")
            }
            guard let tokenData = credential.identityToken,
                  let identityToken = String(data: tokenData, encoding: .utf8),
                  !identityToken.isEmpty else {
                throw APIError.serverError(status: 400, message: "Apple did not return an identity token.")
            }
            guard let rawNonce, !rawNonce.isEmpty else {
                throw APIError.serverError(status: 400, message: "Missing Sign in with Apple nonce.")
            }
            return AppleNativeCredentials(
                identityToken: identityToken,
                rawNonce: rawNonce,
                fullName: formatFullName(credential.fullName)
            )
        }
    }
}
