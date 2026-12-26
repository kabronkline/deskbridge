import SwiftUI

public struct RootView: View {
    @ObservedObject var settings: AppSettings
    @ObservedObject var techStore: TechnicianStore
    @ObservedObject var guestController: GuestSessionController

    public var body: some View {
        VStack(spacing: 0) {
            // Hide top role switcher during active live sessions for maximum screen space
            if shouldShowRoleBar {
                HStack(spacing: 12) {
                    DBLogoBadge(size: 28)
                    Text("DeskBridge")
                        .font(.headline.bold())
                        .foregroundColor(.white)
                    Spacer()
                    Picker("Role", selection: $settings.activeRole) {
                        Text("Technician").tag(AppRoleMode.technician)
                        Text("Get Support").tag(AppRoleMode.guest)
                    }
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 220)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(DBTheme.card)
            }

            Group {
                if settings.activeRole == .technician {
                    TechnicianRootView(store: techStore, settings: settings)
                } else {
                    GuestRootView(controller: guestController, settings: settings)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(DBTheme.background.ignoresSafeArea())
        .preferredColorScheme(.dark)
    }

    private var shouldShowRoleBar: Bool {
        if settings.activeRole == .guest {
            switch guestController.phase {
            case .active, .paused, .consent: return false
            default: return true
            }
        }
        return techStore.activeViewerRequest == nil
    }
}
