import SwiftUI

@main
struct DeskBridgeApp: App {
    @StateObject private var settings: AppSettings
    @StateObject private var techStore: TechnicianStore
    @StateObject private var guestController: GuestSessionController

    init() {
        let s = AppSettings()
        _settings = StateObject(wrappedValue: s)
        _techStore = StateObject(wrappedValue: TechnicianStore(settings: s))
        _guestController = StateObject(wrappedValue: GuestSessionController(settings: s))
    }

    var body: some Scene {
        WindowGroup {
            RootView(
                settings: settings,
                techStore: techStore,
                guestController: guestController
            )
            .onOpenURL { url in
                handleDeepLink(url)
            }
        }
    }

    private func handleDeepLink(_ url: URL) {
        guard let scheme = url.scheme?.lowercased(), scheme == "deskbridge" else { return }
        switch url.host?.lowercased() {
        case "auth":
            settings.activeRole = .technician
            Task { await techStore.handleAuthCallbackURL(url) }
        case "join":
            settings.activeRole = .guest
            let raw = url.absoluteString
            if settings.hasAcceptedCurrentGuestLegal {
                Task { await guestController.joinSession(rawInput: raw) }
            }
        default:
            break
        }
    }
}
