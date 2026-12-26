import AuthenticationServices
import Foundation
import UIKit

public enum WebAuthProvider: String, Sendable {
    case google
    case microsoft
    case apple

    public var loginPath: String {
        switch self {
        case .google: return "/login"
        case .microsoft: return "/login/microsoft"
        case .apple: return "/login/apple"
        }
    }

    public var displayName: String {
        switch self {
        case .google: return "Google"
        case .microsoft: return "Microsoft"
        case .apple: return "Apple"
        }
    }
}

@MainActor
public final class GoogleAuthService: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var activeSession: ASWebAuthenticationSession?
    private var expectedState: String?

    public nonisolated static func buildAuthURL(
        serverURL: String,
        provider: WebAuthProvider,
        state: String
    ) throws -> URL {
        let cleanBase = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard var comps = URLComponents(string: "\(cleanBase)\(provider.loginPath)") else {
            throw APIError.invalidURL
        }
        comps.queryItems = [
            URLQueryItem(name: "desktop", value: "1"),
            URLQueryItem(name: "desktop_state", value: state),
        ]
        guard let authURL = comps.url else {
            throw APIError.invalidURL
        }
        return authURL
    }

    public func signIn(serverURL: String, provider: WebAuthProvider = .google) async throws -> String {
        let state = E2eePeerSession.randomBytes(count: 24).base64URLEncodedString()
        self.expectedState = state
        let authURL = try Self.buildAuthURL(serverURL: serverURL, provider: provider, state: state)

        return try await withCheckedThrowingContinuation { continuation in
            let session = ASWebAuthenticationSession(
                url: authURL,
                callbackURLScheme: "deskbridge"
            ) { [weak self] callbackURL, error in
                Task { @MainActor in
                    self?.activeSession = nil
                    let savedState = self?.expectedState
                    self?.expectedState = nil

                    if let error {
                        continuation.resume(throwing: error)
                        return
                    }
                    guard let callbackURL,
                          let parsed = CodeUtils.parseAuthCallbackURL(callbackURL) else {
                        continuation.resume(throwing: APIError.serverError(status: 400, message: "Invalid \(provider.displayName) sign-in callback URL."))
                        return
                    }
                    if let savedState, let returnedState = parsed.state, returnedState != savedState {
                        continuation.resume(throwing: APIError.serverError(status: 400, message: "OAuth state verification failed."))
                        return
                    }
                    continuation.resume(returning: parsed.token)
                }
            }
            session.presentationContextProvider = self
            session.prefersEphemeralWebBrowserSession = false
            self.activeSession = session
            if !session.start() {
                self.activeSession = nil
                self.expectedState = nil
                continuation.resume(throwing: APIError.serverError(status: 500, message: "Could not start \(provider.displayName) Sign-In session."))
            }
        }
    }

    public func consumeExpectedStateIfMatching(_ returnedState: String?) -> Bool {
        guard let expected = expectedState else { return true }
        let ok = (returnedState == expected)
        if ok { expectedState = nil }
        return ok
    }

    public func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        if let active = scenes.first(where: { $0.activationState == .foregroundActive }),
           let keyWindow = active.windows.first(where: \.isKeyWindow) ?? active.windows.first {
            return keyWindow
        }
        if let firstWindow = scenes.first?.windows.first {
            return firstWindow
        }
        return ASPresentationAnchor()
    }
}
