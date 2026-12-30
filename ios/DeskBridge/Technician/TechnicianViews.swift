import AuthenticationServices
import CoreImage.CIFilterBuiltins
import SwiftUI

public struct TechnicianRootView: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings

    public var body: some View {
        Group {
            if store.authenticated {
                TechnicianWorkspaceView(store: store, settings: settings)
            } else {
                TechnicianLoginView(store: store, settings: settings)
            }
        }
        .sheet(isPresented: $store.showLegalSheet) {
            LegalConsentSheet(
                title: "Technician Legal Agreement",
                subtitle: "Please review and cryptographically sign before starting support sessions.",
                isBusy: store.isBusy,
                onAccept: {
                    Task { await store.signTechnicianLegalConsent() }
                },
                onCancel: {
                    store.showLegalSheet = false
                }
            )
        }
        .fullScreenCover(item: $store.activeViewerRequest) { req in
            if let token = store.currentToken {
                RemoteViewerView(
                    code: req.code,
                    serverURL: settings.normalizedServerURL,
                    token: token,
                    psk: req.psk,
                    note: req.note,
                    settings: settings,
                    technicianName: store.profile?.name ?? "Technician",
                    onExit: {
                        store.activeViewerRequest = nil
                        Task { await store.refreshConsole() }
                    }
                )
            }
        }
    }
}

public struct TechnicianLoginView: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings

    @State private var showServerConfig = false
    @State private var showManualToken = false
    @State private var manualTokenInput = ""

    public var body: some View {
        ScrollView {
            VStack(spacing: 24) {
                Spacer(minLength: 28)

                DBLogoBadge(size: 72)
                    .shadow(color: DBTheme.accentStrong.opacity(0.4), radius: 20, y: 10)

                VStack(spacing: 8) {
                    Text("Technician Sign-In")
                        .font(.title.bold())
                        .foregroundColor(.white)
                    Text("Sign in with Apple, Google, or Microsoft to create encrypted support codes, manage unattended devices, and view/control remote screens.")
                        .font(.subheadline)
                        .foregroundColor(DBTheme.textSecondary)
                        .multilineTextAlignment(.center)
                }

                if let err = store.errorMessage {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundColor(DBTheme.danger)
                        Text(err)
                            .font(.caption)
                            .foregroundColor(.white)
                        Spacer()
                    }
                    .padding(12)
                    .background(DBTheme.danger.opacity(0.16))
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                }

                DBCard {
                    VStack(spacing: 12) {
                        SignInWithAppleButton(
                            .signIn,
                            onRequest: { request in
                                store.prepareAppleSignInRequest(request)
                            },
                            onCompletion: { result in
                                Task { await store.handleAppleSignInCompletion(result) }
                            }
                        )
                        .signInWithAppleButtonStyle(.white)
                        .frame(height: 50)
                        .clipShape(RoundedRectangle(cornerRadius: 12))
                        .disabled(store.isBusy)

                        Button {
                            Task { await store.signInWithGoogle() }
                        } label: {
                            HStack(spacing: 10) {
                                if store.isBusy {
                                    ProgressView().tint(.black)
                                } else {
                                    Image(systemName: "person.badge.shield.checkmark.fill")
                                }
                                Text("Sign in with Google")
                                    .font(.headline)
                            }
                            .foregroundColor(.black)
                            .frame(maxWidth: .infinity)
                            .frame(height: 50)
                            .background(DBTheme.accent)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .disabled(store.isBusy)

                        Button {
                            Task { await store.signInWithMicrosoft() }
                        } label: {
                            HStack(spacing: 10) {
                                MicrosoftLogoMark(size: 16)
                                Text("Sign in with Microsoft")
                                    .font(.headline)
                            }
                            .foregroundColor(.white)
                            .frame(maxWidth: .infinity)
                            .frame(height: 50)
                            .background(DBTheme.surface)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12)
                                    .stroke(Color.white.opacity(0.18), lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .disabled(store.isBusy)

                        Button {
                            showManualToken = true
                        } label: {
                            Text("Use Sign-In Token / API Token")
                                .font(.subheadline.weight(.medium))
                                .foregroundColor(DBTheme.textSecondary)
                        }
                        .padding(.top, 2)
                    }
                }

                DisclosureGroup("Server Settings", isExpanded: $showServerConfig) {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("DeskBridge Portal URL")
                            .font(.caption)
                            .foregroundColor(DBTheme.textSecondary)
                        TextField("https://support.kabronkline.com", text: $settings.serverURL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .padding(10)
                            .background(DBTheme.surface)
                            .foregroundColor(.white)
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                        Button("Reset to Default") {
                            settings.serverURL = AppSettings.defaultServerURL
                        }
                        .font(.caption)
                        .foregroundColor(DBTheme.accent)
                    }
                    .padding(.top, 8)
                }
                .foregroundColor(DBTheme.textSecondary)
                .padding(.horizontal, 4)

                Spacer()
            }
            .padding(24)
            .frame(maxWidth: 460)
            .frame(maxWidth: .infinity)
        }
        .background(DBTheme.background.ignoresSafeArea())
        .sheet(isPresented: $showManualToken) {
            NavigationStack {
                Form {
                    Section("Manual Sign-In Token") {
                        SecureField("db_pat_... or desktop auth token", text: $manualTokenInput)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        Text("Paste a DeskBridge Personal Access Token or token from support.kabronkline.com/desktop-auth.")
                            .font(.caption)
                            .foregroundColor(.secondary)
                    }
                    Section {
                        Button("Sign In") {
                            let tok = manualTokenInput
                            showManualToken = false
                            manualTokenInput = ""
                            Task { await store.signInWithManualToken(tok) }
                        }
                    }
                }
                .navigationTitle("Token Sign-In")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { showManualToken = false }
                    }
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}

private struct MicrosoftLogoMark: View {
    let size: CGFloat

    var body: some View {
        let gap: CGFloat = max(1.5, size * 0.1)
        let tile = (size - gap) / 2
        VStack(spacing: gap) {
            HStack(spacing: gap) {
                Rectangle().fill(Color(red: 0.949, green: 0.314, blue: 0.133)).frame(width: tile, height: tile)
                Rectangle().fill(Color(red: 0.498, green: 0.729, blue: 0.0)).frame(width: tile, height: tile)
            }
            HStack(spacing: gap) {
                Rectangle().fill(Color(red: 0.0, green: 0.643, blue: 0.937)).frame(width: tile, height: tile)
                Rectangle().fill(Color(red: 1.0, green: 0.725, blue: 0.0)).frame(width: tile, height: tile)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

public struct TechnicianWorkspaceView: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings
    @Environment(\.horizontalSizeClass) private var hSize

    enum Tab: String, CaseIterable, Identifiable {
        case sessions, devices, aiMcp, account, owner
        var id: String { rawValue }
        var label: String {
            switch self {
            case .sessions: return "Sessions"
            case .devices: return "Devices"
            case .aiMcp: return "AI & MCP"
            case .account: return "Relay & Account"
            case .owner: return "Owner"
            }
        }
        var icon: String {
            switch self {
            case .sessions: return "rectangle.connected.to.line.below"
            case .devices: return "desktopcomputer"
            case .aiMcp: return "sparkles"
            case .account: return "person.crop.circle"
            case .owner: return "crown.fill"
            }
        }
    }

    private var visibleTabs: [Tab] {
        var tabs: [Tab] = [.sessions, .devices, .aiMcp, .account]
        if store.relayStatus?.isOwner == true {
            tabs.append(.owner)
        }
        return tabs
    }

    @State private var selectedTab: Tab? = .sessions

    public var body: some View {
        if hSize == .regular {
            NavigationSplitView {
                List(visibleTabs, selection: $selectedTab) { tab in
                    Label(tab.label, systemImage: tab.icon).tag(tab)
                }
                .navigationTitle("DeskBridge")
            } detail: {
                tabContent(selectedTab ?? .sessions)
            }
            .tint(DBTheme.accent)
        } else {
            TabView(selection: Binding(get: { selectedTab ?? .sessions }, set: { selectedTab = $0 })) {
                ForEach(visibleTabs) { tab in
                    tabContent(tab)
                        .tabItem { Label(tab.label, systemImage: tab.icon) }
                        .tag(tab)
                }
            }
            .tint(DBTheme.accent)
        }
    }

    @ViewBuilder
    private func tabContent(_ tab: Tab) -> some View {
        switch tab {
        case .sessions: TechSessionsTab(store: store, settings: settings) { selectedTab = .account }
        case .devices: TechDevicesTab(store: store)
        case .aiMcp: TechAiMcpTab(store: store, settings: settings)
        case .account: TechAccountTab(store: store, settings: settings)
        case .owner: TechOwnerTab(store: store)
        }
    }
}

private struct TechSessionsTab: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings
    var onOpenTurnSetup: () -> Void
    @State private var note = ""
    @State private var useSecurityKey = true
    @State private var historyQuery = ""
    @State private var showQRInvite: TechnicianStore.CreatedInvite?
    @State private var shareInviteURL: URL?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    if let msg = store.statusMessage {
                        banner(msg, color: DBTheme.emerald)
                    }
                    if let err = store.errorMessage {
                        banner(err, color: DBTheme.danger)
                    }

                    let relayReady = store.relayStatus?.ready ?? (store.turnStatus?.configured == true)
                    if !relayReady || store.turnRequiresSetupBanner {
                        DBCard {
                            VStack(alignment: .leading, spacing: 8) {
                                Label("Relay Setup Required", systemImage: "cloud.fill")
                                    .font(.headline)
                                    .foregroundColor(DBTheme.amber)
                                Text("Direct UDP P2P is always free. Configure 12-Month Metered Relay Credits or connect your own free Cloudflare Realtime TURN key in Relay & Account before starting sessions.")
                                    .font(.caption)
                                    .foregroundColor(DBTheme.textSecondary)
                                Button("Open Relay & Credits Setup") {
                                    onOpenTurnSetup()
                                }
                                .buttonStyle(.borderedProminent)
                                .tint(DBTheme.accent)
                                .font(.caption.weight(.semibold))
                            }
                        }
                    }

                    // Create session card
                    DBCard {
                        VStack(alignment: .leading, spacing: 12) {
                            Text("Start Remote Support")
                                .font(.headline)
                                .foregroundColor(.white)
                            TextField("Session note (optional, e.g. Mom's iPhone)", text: $note)
                                .padding(10)
                                .background(DBTheme.surface)
                                .foregroundColor(.white)
                                .clipShape(RoundedRectangle(cornerRadius: 10))
                            Toggle("Include E2EE Security Key (#k=)", isOn: $useSecurityKey)
                                .font(.subheadline)
                                .foregroundColor(DBTheme.textPrimary)
                                .tint(DBTheme.accentStrong)
                            Button {
                                let n = note
                                note = ""
                                Task { await store.createSession(note: n, useSecurityKey: useSecurityKey) }
                            } label: {
                                HStack {
                                    if store.isBusy { ProgressView().tint(.black) }
                                    Image(systemName: "plus.circle.fill")
                                    Text("Generate 6-Digit Session Code")
                                        .fontWeight(.semibold)
                                }
                                .foregroundColor(.black)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 12)
                                .background(DBTheme.accent)
                                .clipShape(RoundedRectangle(cornerRadius: 10))
                            }
                            .disabled(store.isBusy)
                        }
                    }

                    // Latest invite card
                    if let invite = store.latestCreatedInvite {
                        DBCard {
                            VStack(alignment: .leading, spacing: 12) {
                                HStack {
                                    Text("Ready for Guest")
                                        .font(.caption.weight(.bold))
                                        .foregroundColor(DBTheme.emerald)
                                        .textCase(.uppercase)
                                    Spacer()
                                    if invite.psk != nil {
                                        Label("PSK Protected", systemImage: "lock.fill")
                                            .font(.caption2.weight(.semibold))
                                            .foregroundColor(DBTheme.emerald)
                                    }
                                }
                                Text(invite.formattedCode)
                                    .font(.system(size: 36, weight: .bold, design: .monospaced))
                                    .foregroundColor(DBTheme.accent)
                                    .frame(maxWidth: .infinity, alignment: .center)

                                HStack(spacing: 8) {
                                    Button {
                                        UIPasteboard.general.string = invite.formattedCode
                                        store.statusMessage = "Copied code \(invite.formattedCode)"
                                    } label: {
                                        Label("Code", systemImage: "doc.on.doc")
                                            .frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(.bordered)

                                    Button {
                                        UIPasteboard.general.string = invite.joinURL
                                        store.statusMessage = "Copied invite link"
                                    } label: {
                                        Label("Link", systemImage: "link")
                                            .frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(.bordered)

                                    Button {
                                        showQRInvite = invite
                                    } label: {
                                        Label("QR", systemImage: "qrcode")
                                            .frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(.bordered)
                                }

                                HStack(spacing: 8) {
                                    if let u = URL(string: invite.joinURL) {
                                        Button {
                                            shareInviteURL = u
                                        } label: {
                                            Label("Share", systemImage: "square.and.arrow.up")
                                                .frame(maxWidth: .infinity)
                                        }
                                        .buttonStyle(.bordered)
                                    }

                                    Button {
                                        store.activeViewerRequest = .init(
                                            code: invite.code,
                                            psk: invite.psk,
                                            note: invite.note.isEmpty ? nil : invite.note
                                        )
                                    } label: {
                                        Label("Open Viewer", systemImage: "play.fill")
                                            .frame(maxWidth: .infinity)
                                    }
                                    .buttonStyle(.borderedProminent)
                                    .tint(DBTheme.emerald)
                                }
                            }
                        }
                    }

                    // Active & recent sessions + 1-year searchable history/CSV
                    DBCard {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                Text("Sessions & History")
                                    .font(.headline)
                                    .foregroundColor(.white)
                                Spacer()
                                Button {
                                    if let csvURL = store.exportHistoryCSV() {
                                        shareInviteURL = csvURL
                                    }
                                } label: {
                                    Image(systemName: "square.and.arrow.up")
                                        .foregroundColor(DBTheme.accent)
                                }
                                Button {
                                    Task { await store.refreshConsole() }
                                } label: {
                                    Image(systemName: "arrow.clockwise")
                                        .foregroundColor(DBTheme.accent)
                                }
                            }

                            HStack(spacing: 8) {
                                TextField("Search code, note, host...", text: $historyQuery)
                                    .padding(8)
                                    .background(DBTheme.surface)
                                    .foregroundColor(.white)
                                    .clipShape(RoundedRectangle(cornerRadius: 8))
                                    .onSubmit {
                                        Task { await store.searchHistory(query: historyQuery) }
                                    }
                                Button("Search") {
                                    Task { await store.searchHistory(query: historyQuery) }
                                }
                                .buttonStyle(.bordered)
                                .font(.caption)
                            }

                            let displayRows = (!store.historySessions.isEmpty || !store.historyQuery.isEmpty) ? store.historySessions : store.sessions
                            if displayRows.isEmpty {
                                Text("No sessions yet. Generate a 6-digit code above to begin.")
                                    .font(.subheadline)
                                    .foregroundColor(DBTheme.textSecondary)
                                    .padding(.vertical, 8)
                            } else {
                                ForEach(displayRows) { s in
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            HStack(spacing: 6) {
                                                Text(s.formattedCode)
                                                    .font(.system(.subheadline, design: .monospaced).bold())
                                                    .foregroundColor(.white)
                                                Text(s.status.replacingOccurrences(of: "_", with: " ").capitalized)
                                                    .font(.caption2.weight(.semibold))
                                                    .foregroundColor(s.status == "active" ? DBTheme.emerald : DBTheme.textSecondary)
                                            }
                                            if let label = s.guestHostname ?? s.note, !label.isEmpty {
                                                Text(label)
                                                    .font(.caption)
                                                    .foregroundColor(DBTheme.textSecondary)
                                            }
                                        }
                                        Spacer()
                                        if s.status != "ended" {
                                            Button("Open") {
                                                store.openExistingSession(s)
                                            }
                                            .buttonStyle(.borderedProminent)
                                            .tint(DBTheme.accentStrong)
                                            .font(.caption)

                                            Button(role: .destructive) {
                                                Task { await store.endSession(code: s.code) }
                                            } label: {
                                                Image(systemName: "xmark.circle")
                                            }
                                        }
                                    }
                                    .padding(.vertical, 6)
                                    Divider().background(DBTheme.border.opacity(0.4))
                                }
                            }

                            if store.historyNextCursor != nil {
                                Button("Load Older History") {
                                    Task { await store.searchHistory(query: store.historyQuery, append: true) }
                                }
                                .font(.caption.weight(.semibold))
                                .foregroundColor(DBTheme.accent)
                            }
                        }
                    }
                }
                .padding()
            }
            .onAppear { useSecurityKey = settings.useSecurityKeyByDefault }
            .background(DBTheme.background.ignoresSafeArea())
            .navigationTitle("Sessions")
            .refreshable {
                await store.refreshConsole()
            }
            .sheet(item: $showQRInvite) { invite in
                QRInviteSheet(invite: invite)
            }
            .sheet(isPresented: Binding(get: { shareInviteURL != nil }, set: { if !$0 { shareInviteURL = nil } })) {
                if let url = shareInviteURL {
                    ActivityView(items: [url])
                }
            }
        }
    }

    private func banner(_ text: String, color: Color) -> some View {
        Text(text)
            .font(.caption.weight(.medium))
            .foregroundColor(.white)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(12)
            .background(color.opacity(0.2))
            .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}

private struct TechDevicesTab: View {
    @ObservedObject var store: TechnicianStore
    @State private var manualDeviceId = ""
    @State private var manualPasscode = ""
    @State private var searchQuery = ""

    private var filteredDevices: [UnattendedDevice] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if q.isEmpty { return store.devices }
        return store.devices.filter {
            $0.name.lowercased().contains(q)
                || $0.hostname.lowercased().contains(q)
                || $0.deviceId.contains(q)
        }
    }

    var body: some View {
        NavigationStack {
            List {
                Section("Connect by 9-Digit Device ID") {
                    TextField("XXX-XXX-XXX", text: $manualDeviceId)
                        .keyboardType(.numberPad)
                    SecureField("Access Passcode (optional if owned)", text: $manualPasscode)
                    Button {
                        Task {
                            await store.connectToDevice(deviceId: manualDeviceId, passcode: manualPasscode)
                        }
                    } label: {
                        HStack {
                            if store.isBusy { ProgressView() }
                            Text("Connect to Device")
                        }
                    }
                    .disabled(store.isBusy || CodeUtils.normalizeDeviceId(manualDeviceId).count != 9)
                }

                Section("My Unattended Devices (\(store.devicesOnlineCount) online / \(store.devicesTotalCount))") {
                    TextField("Filter devices...", text: $searchQuery)
                    if filteredDevices.isEmpty {
                        Text("No unattended computers found.")
                            .foregroundColor(DBTheme.textSecondary)
                    } else {
                        ForEach(filteredDevices) { dev in
                            let live = store.sessions.first { $0.status != "ended" && $0.deviceId == dev.deviceId }
                            HStack {
                                Image(systemName: dev.platform == "darwin" ? "laptopcomputer" : "desktopcomputer")
                                    .foregroundColor(dev.online ? DBTheme.emerald : DBTheme.textSecondary)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(dev.name).font(.headline)
                                    Text("\(CodeUtils.formatDeviceId(dev.deviceId)) · \(dev.osVersion)")
                                        .font(.caption)
                                        .foregroundColor(DBTheme.textSecondary)
                                    if let live {
                                        Text("Live \(live.formattedCode) (\(live.status))")
                                            .font(.caption2.bold())
                                            .foregroundColor(DBTheme.emerald)
                                    }
                                }
                                Spacer()
                                Circle()
                                    .fill(dev.online ? DBTheme.emerald : DBTheme.border)
                                    .frame(width: 10, height: 10)
                                if let live {
                                    Button("Open") {
                                        store.openExistingSession(live)
                                    }
                                    .buttonStyle(.borderedProminent)
                                    .tint(DBTheme.emerald)
                                } else {
                                    Button("Connect") {
                                        Task { await store.connectToDevice(deviceId: dev.deviceId, passcode: nil) }
                                    }
                                    .buttonStyle(.borderedProminent)
                                    .tint(DBTheme.accentStrong)
                                    .disabled(!dev.online || store.isBusy)
                                }
                            }
                            .swipeActions(edge: .trailing) {
                                Button("Remove", role: .destructive) {
                                    Task { await store.removeDevice(deviceId: dev.deviceId) }
                                }
                            }
                        }
                    }
                }
            }
            .navigationTitle("Devices")
            .refreshable {
                await store.refreshConsole()
            }
        }
    }
}

private struct TechAccountTab: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings
    @State private var apiTokenDraft = ""
    @State private var manualAccountIdDraft = ""
    @State private var selectedAccountId = ""
    @State private var showAccountIdField = false
    @State private var manualKeyIdDraft = ""
    @State private var manualKeyTokenDraft = ""
    @State private var showManualForm = false

    init(store: TechnicianStore, settings: AppSettings) {
        self.store = store
        self.settings = settings
    }

    private func turnSourceLabel(_ source: String) -> String {
        switch source {
        case "cloudflare_oauth": return "1-Click OAuth"
        case "cloudflare_api_token": return "Scoped API Token"
        case "cloudflare_turn_key": return "Manual TURN Key"
        default: return "Not Connected"
        }
    }

    private func formatRelayDuration(_ sec: Int) -> String {
        let s = max(0, sec)
        if s == 0 { return "0m" }
        let h = s / 3600
        let m = (s % 3600) / 60
        if h > 0 && m > 0 { return "\(h)h \(m)m" }
        if h > 0 { return "\(h)h" }
        if m > 0 { return "\(m)m" }
        return "\(s)s"
    }

    var body: some View {
        NavigationStack {
            List {
                if let p = store.profile {
                    Section("Account") {
                        HStack(spacing: 12) {
                            if let pic = p.picture, let url = URL(string: pic) {
                                AsyncImage(url: url) { img in
                                    img.resizable().scaledToFill()
                                } placeholder: {
                                    Circle().fill(DBTheme.surface)
                                }
                                .frame(width: 48, height: 48)
                                .clipShape(Circle())
                            } else {
                                DBLogoBadge(size: 48)
                            }
                            VStack(alignment: .leading, spacing: 2) {
                                Text(p.name).font(.headline)
                                Text(p.email).font(.caption).foregroundColor(DBTheme.textSecondary)
                            }
                        }
                    }
                }

                Section("NAT Relay Mode & 12-Month Metered Credits") {
                    if let rs = store.relayStatus {
                        LabeledContent("Direct UDP P2P", value: "Always Free")
                            .foregroundColor(DBTheme.emerald)
                        LabeledContent("Prepaid Balance", value: formatRelayDuration(rs.creditSecondsRemaining))
                            .foregroundColor(rs.creditSecondsRemaining > 0 ? DBTheme.emerald : DBTheme.textSecondary)
                        if rs.isOwner {
                            LabeledContent("Owner Role", value: "Free Instance Relay Enabled")
                                .foregroundColor(DBTheme.amber)
                        }
                        Picker(
                            "Relay Preference",
                            selection: Binding(
                                get: { rs.preferredMode },
                                set: { next in
                                    Task { await store.setRelayPreferenceMode(next) }
                                }
                            )
                        ) {
                            Text("Auto (Smart)").tag("auto")
                            Text("Option 1: Metered Credits").tag("metered_credits")
                            Text("Option 2: BYO Cloudflare TURN").tag("byo_turn")
                            if rs.isOwner {
                                Text("Option 3: Owner Free").tag("owner_free")
                            }
                        }
                        .disabled(store.relayBusy)

                        Text("Credits are only deducted while relaying via TURN or Edge WebSocket fallback (never for direct P2P). Unused credits expire 12 months from purchase and never auto-renew.")
                            .font(.caption2)
                            .foregroundColor(DBTheme.textSecondary)

                        ForEach(rs.creditPacks) { pack in
                            let priceDisplay = store.storeKit.productsById[pack.appleProductId]?.displayPrice ?? pack.priceLabel
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text(pack.name).font(.subheadline.weight(.semibold))
                                        if let badgeText = pack.badge, !badgeText.isEmpty {
                                            Text(badgeText)
                                                .font(.caption2.bold())
                                                .padding(.horizontal, 6)
                                                .padding(.vertical, 2)
                                                .background(DBTheme.amber.opacity(0.2))
                                                .foregroundColor(DBTheme.amber)
                                                .clipShape(Capsule())
                                        }
                                    }
                                    Text("\(priceDisplay) · Non-renewing (12-month expiry)")
                                        .font(.caption)
                                        .foregroundColor(DBTheme.accent)
                                }
                                Spacer()
                                Button("Purchase") {
                                    Task { await store.purchaseApplePack(pack) }
                                }
                                .buttonStyle(.borderedProminent)
                                .tint(DBTheme.emerald)
                                .disabled(store.storeKit.isPurchasing)
                            }
                            .padding(.vertical, 2)
                        }

                        Button("Restore Pending Apple Purchases") {
                            Task { await store.restorePendingApplePurchases() }
                        }
                        .disabled(store.storeKit.isPurchasing)

                        Button("Refresh Relay Status") {
                            Task { await store.refreshRelayStatus() }
                        }
                        .disabled(store.relayBusy)

                        if !rs.activeLots.isEmpty {
                            DisclosureGroup("Active Credit Lots (\(rs.activeLots.count))") {
                                ForEach(rs.activeLots) { lot in
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(lot.packName).font(.caption.bold())
                                            Text("\(lot.provider) · \(formatRelayDuration(lot.availableSeconds)) / \(formatRelayDuration(lot.totalSeconds)) left")
                                                .font(.caption2)
                                                .foregroundColor(DBTheme.textSecondary)
                                        }
                                        Spacer()
                                        Text(Date(timeIntervalSince1970: Double(lot.expiresAt) / 1000.0), style: .date)
                                            .font(.caption2)
                                            .foregroundColor(DBTheme.textSecondary)
                                    }
                                }
                            }
                        }

                        HStack(spacing: 16) {
                            Link("Terms of Use", destination: URL(string: "https://support.kabronkline.com/terms")!)
                                .font(.caption)
                            Link("Privacy Policy", destination: URL(string: "https://support.kabronkline.com/privacy")!)
                                .font(.caption)
                        }
                    } else {
                        Button("Load Relay & Credit Packs") {
                            Task { await store.refreshRelayStatus() }
                        }
                    }
                }

                Section("Option 2: BYO Cloudflare Realtime TURN Relay") {
                    if let t = store.turnStatus {
                        LabeledContent("Status", value: t.configured ? "Connected (\(turnSourceLabel(t.source)))" : "Setup Required")
                            .foregroundColor(t.configured ? DBTheme.emerald : DBTheme.amber)
                        if let kid = t.turnKeyId, !kid.isEmpty {
                            LabeledContent("TURN Key ID", value: kid)
                                .font(.caption.monospaced())
                        }
                        if let acct = t.cloudflareAccountName, !acct.isEmpty {
                            LabeledContent("Cloudflare Account", value: acct)
                        }
                        if let err = t.lastError, !err.isEmpty {
                            Text("Last error: \(err)")
                                .font(.caption)
                                .foregroundColor(DBTheme.danger)
                        }

                        if t.configured {
                            Button("Test Live TURN Key") {
                                Task { await store.testTurnKey() }
                            }
                            .disabled(store.turnBusy)

                            Button("Disconnect TURN Key", role: .destructive) {
                                Task { await store.disconnectTurnKey() }
                            }
                            .disabled(store.turnBusy)
                        }

                        if t.oauthAvailable, let oauthURL = store.cloudflareOAuthStartURL() {
                            Link(destination: oauthURL) {
                                Label("Connect Cloudflare (1-Click OAuth)", systemImage: "cloud.fill")
                            }
                            .foregroundColor(DBTheme.accent)
                        }

                        Button("Refresh TURN Status") {
                            Task { await store.refreshTurnStatus() }
                        }
                        .disabled(store.turnBusy)

                        let fallbackTemplate = "https://dash.cloudflare.com/?to=%2F%3Aaccount%2Fapi-tokens&permissionGroupKeys=%5B%7B%22key%22%3A%22realtime%22%2C%22type%22%3A%22admin%22%7D%2C%7B%22key%22%3A%22account_settings%22%2C%22type%22%3A%22read%22%7D%5D&name=DeskBridge+TURN+Onboarding"
                        if let tplURL = URL(string: t.scopedTokenTemplateUrl.isEmpty ? fallbackTemplate : t.scopedTokenTemplateUrl) {
                            Link("Open Pre-Filled Token Page", destination: tplURL)
                                .foregroundColor(DBTheme.emerald)
                        }

                        SecureField("Paste Scoped Cloudflare API Token", text: $apiTokenDraft)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()

                        if !store.turnAccounts.isEmpty {
                            Picker("Cloudflare Account", selection: $selectedAccountId) {
                                ForEach(store.turnAccounts) { acct in
                                    Text(acct.name).tag(acct.id)
                                }
                            }
                        }

                        Toggle("Specify Account ID manually", isOn: $showAccountIdField)
                            .font(.caption)
                        if showAccountIdField {
                            TextField("Cloudflare Account ID", text: $manualAccountIdDraft)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                        }

                        Button("Create & Link TURN Key") {
                            let tok = apiTokenDraft
                            let chosen = !selectedAccountId.isEmpty
                                ? selectedAccountId
                                : (manualAccountIdDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : manualAccountIdDraft)
                            apiTokenDraft = ""
                            Task { await store.provisionTurnWithToken(apiToken: tok, accountId: chosen) }
                        }
                        .disabled(store.turnBusy || apiTokenDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .foregroundColor(DBTheme.emerald)

                        DisclosureGroup("Manual TURN Key ID + Token", isExpanded: $showManualForm) {
                            TextField("TURN Key ID", text: $manualKeyIdDraft)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                            SecureField("TURN API Token", text: $manualKeyTokenDraft)
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                            Button("Verify & Save Manual TURN Key") {
                                let kId = manualKeyIdDraft
                                let kTok = manualKeyTokenDraft
                                manualKeyIdDraft = ""
                                manualKeyTokenDraft = ""
                                Task { await store.saveManualTurnKey(turnKeyId: kId, turnApiToken: kTok) }
                            }
                            .disabled(store.turnBusy || manualKeyIdDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || manualKeyTokenDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                    } else {
                        Button("Load TURN Status") {
                            Task { await store.refreshTurnStatus() }
                        }
                    }
                }

                Section("Compliance") {
                    if store.legalStatus?.accepted == true {
                        Label("Agreement Accepted (\(LegalConsent.documentVersion))", systemImage: "checkmark.seal.fill")
                            .foregroundColor(DBTheme.emerald)
                    } else {
                        Button("Review & Accept Terms") {
                            store.showLegalSheet = true
                        }
                        .foregroundColor(DBTheme.amber)
                    }
                }

                Section("Preferences") {
                    Picker("Default AI Co-Pilot Mode", selection: $settings.defaultAiMode) {
                        ForEach(AiCopilotMode.allCases) { m in
                            Text(m.label).tag(m.rawValue)
                        }
                    }
                    Picker("Default Pointer Mode", selection: $settings.pointerMode) {
                        ForEach(PointerMode.allCases) { m in
                            Text(m.label).tag(m)
                        }
                    }
                    Picker("Default Quality", selection: $settings.defaultQuality) {
                        ForEach(["auto", "native", "high", "balanced", "fast"], id: \.self) { q in
                            Text(q.capitalized).tag(q)
                        }
                    }
                    Toggle("Start Interactive Control", isOn: $settings.startInteractive)
                    Toggle("Confirm Power Actions", isOn: $settings.confirmPowerActions)
                    Toggle("Confirm End Session", isOn: $settings.confirmEndSession)
                    Toggle("Include #k= Security Key", isOn: $settings.useSecurityKeyByDefault)
                    TextField("Server URL", text: $settings.serverURL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }

                Section {
                    Button("Sign Out", role: .destructive) {
                        store.signOut()
                    }
                }
            }
            .navigationTitle("Relay & Account")
            .task {
                if store.relayStatus == nil {
                    await store.refreshRelayStatus()
                }
                if store.turnStatus == nil {
                    await store.refreshTurnStatus()
                }
            }
        }
    }
}

public struct QRInviteSheet: View {
    public let invite: TechnicianStore.CreatedInvite
    @Environment(\.dismiss) private var dismiss

    public var body: some View {
        NavigationStack {
            VStack(spacing: 20) {
                Text("Scan to Join Session")
                    .font(.title2.bold())
                    .foregroundColor(.white)
                Text(invite.formattedCode)
                    .font(.system(size: 32, weight: .bold, design: .monospaced))
                    .foregroundColor(DBTheme.accent)

                if let qr = generateQR(from: invite.joinURL) {
                    Image(uiImage: qr)
                        .interpolation(.none)
                        .resizable()
                        .scaledToFit()
                        .frame(width: 240, height: 240)
                        .padding(16)
                        .background(Color.white)
                        .clipShape(RoundedRectangle(cornerRadius: 20))
                }

                Text("Point the Guest's DeskBridge app or iPhone Camera at this QR code to connect directly.")
                    .font(.subheadline)
                    .foregroundColor(DBTheme.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)

                Spacer()
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(DBTheme.background.ignoresSafeArea())
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .preferredColorScheme(.dark)
    }

    private func generateQR(from string: String) -> UIImage? {
        let context = CIContext()
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(string.utf8)
        filter.correctionLevel = "M"
        guard let outputImage = filter.outputImage else { return nil }
        let scaled = outputImage.transformed(by: CGAffineTransform(scaleX: 10, y: 10))
        guard let cgImage = context.createCGImage(scaled, from: scaled.extent) else { return nil }
        return UIImage(cgImage: cgImage)
    }
}

public struct LegalConsentSheet: View {
    public let title: String
    public let subtitle: String
    public let isBusy: Bool
    public let onAccept: () -> Void
    public let onCancel: () -> Void

    @State private var showFullTerms = false

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    HStack(spacing: 12) {
                        DBLogoBadge(size: 44)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(title)
                                .font(.headline)
                                .foregroundColor(.white)
                            Text(subtitle)
                                .font(.caption)
                                .foregroundColor(DBTheme.textSecondary)
                        }
                    }

                    VStack(spacing: 10) {
                        summaryRow(
                            icon: "lock.shield.fill",
                            color: DBTheme.emerald,
                            heading: "End-to-end encrypted.",
                            detail: "Screen video, input, files, terminal, and chat stay encrypted between endpoints and are never stored on our servers."
                        )
                        summaryRow(
                            icon: "checkmark.shield.fill",
                            color: DBTheme.accent,
                            heading: "Authorized access only.",
                            detail: "Use DeskBridge only on devices you own or have permission to support."
                        )
                        summaryRow(
                            icon: "sparkles",
                            color: DBTheme.accentStrong,
                            heading: "Free P2P & BYO TURN; optional prepaid relay.",
                            detail: "Direct UDP P2P and self-hosted Owner mode are free. Optionally link your own Cloudflare TURN key or buy non-renewing 12-month metered relay credits."
                        )
                    }

                    DisclosureGroup(isExpanded: $showFullTerms) {
                        VStack(alignment: .leading, spacing: 12) {
                            ForEach(LegalConsent.sections) { sec in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(sec.title)
                                        .font(.caption.bold())
                                        .foregroundColor(.white)
                                    Text(sec.body)
                                        .font(.caption2)
                                        .foregroundColor(DBTheme.textSecondary)
                                }
                            }
                        }
                        .padding(.top, 8)
                    } label: {
                        Text("Read Full Terms & Privacy (\(LegalConsent.documentVersion))")
                            .font(.caption.weight(.semibold))
                            .foregroundColor(DBTheme.accent)
                    }
                    .padding(12)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 12))

                    Text("By tapping Accept & Continue, you agree to DeskBridge's Terms of Service and Privacy Policy.")
                        .font(.caption)
                        .foregroundColor(DBTheme.textSecondary)

                    Button {
                        onAccept()
                    } label: {
                        HStack(spacing: 8) {
                            if isBusy { ProgressView().tint(.black) }
                            Text(isBusy ? "Continuing..." : "Accept & Continue")
                                .fontWeight(.semibold)
                        }
                        .foregroundColor(.black)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 14)
                        .background(DBTheme.emerald)
                        .clipShape(RoundedRectangle(cornerRadius: 12))
                    }
                    .disabled(isBusy)
                }
                .padding()
            }
            .background(DBTheme.background.ignoresSafeArea())
            .navigationTitle("Terms & Privacy")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel", action: onCancel)
                }
            }
        }
        .preferredColorScheme(.dark)
    }

    private func summaryRow(icon: String, color: Color, heading: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: icon)
                .foregroundColor(color)
                .font(.body)
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(heading)
                    .font(.subheadline.weight(.semibold))
                    .foregroundColor(.white)
                Text(detail)
                    .font(.caption)
                    .foregroundColor(DBTheme.textSecondary)
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(DBTheme.card)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}
