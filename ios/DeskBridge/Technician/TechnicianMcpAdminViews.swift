import SwiftUI

public struct TechAiMcpTab: View {
    @ObservedObject var store: TechnicianStore
    @ObservedObject var settings: AppSettings

    @State private var selectedClient = "chatgpt"
    @State private var oauthPreset = "all_web"
    @State private var oauthName = ""
    @State private var customRedirect = ""
    @State private var newTokenName = "iOS CLI"

    private var mcpURL: String { "\(settings.normalizedServerURL)/mcp" }
    private var authURL: String { "\(settings.normalizedServerURL)/oauth/authorize" }
    private var tokenURL: String { "\(settings.normalizedServerURL)/oauth/token" }

    public var body: some View {
        NavigationStack {
            List {
                Section("Remote MCP Server") {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(mcpURL)
                            .font(.caption.monospaced())
                            .foregroundColor(DBTheme.accent)
                            .textSelection(.enabled)
                        Text("Connect ChatGPT, Claude, Gemini, Antigravity, Cursor, or VS Code directly to this URL. Keep a session open inside DeskBridge iOS to bridge E2EE tool calls with no web browser tab.")
                            .font(.caption)
                            .foregroundColor(DBTheme.textSecondary)
                        HStack {
                            Button("Copy URL") {
                                UIPasteboard.general.string = mcpURL
                                store.statusMessage = "Copied MCP URL"
                            }
                            .buttonStyle(.borderedProminent)
                            .tint(DBTheme.accentStrong)

                            Button("Test Connection") {
                                Task { await store.testMcpHealth() }
                            }
                            .buttonStyle(.bordered)
                        }
                        if let health = store.mcpHealth {
                            Label(health.message, systemImage: health.ok ? "checkmark.circle.fill" : "xmark.circle.fill")
                                .font(.caption)
                                .foregroundColor(health.ok ? DBTheme.emerald : DBTheme.danger)
                        }
                    }
                    .padding(.vertical, 4)
                }

                Section("AI Harness Setup") {
                    Picker("Client", selection: $selectedClient) {
                        Text("ChatGPT Web").tag("chatgpt")
                        Text("Claude Web & Desktop").tag("claude")
                        Text("Gemini Web & CLI").tag("gemini")
                        Text("Antigravity").tag("antigravity")
                        Text("Claude Code").tag("claude_code")
                        Text("Cursor / VS Code").tag("ide")
                    }
                    setupInstructions
                }

                if let created = store.revealedOAuthClient {
                    Section("New OAuth App (Copy Now)") {
                        LabeledContent("Client ID", value: created.client.clientId)
                            .font(.caption.monospaced())
                        LabeledContent("Secret", value: created.clientSecret)
                            .font(.caption.monospaced())
                        HStack {
                            Button("Copy ID") { UIPasteboard.general.string = created.client.clientId }
                            Button("Copy Secret") { UIPasteboard.general.string = created.clientSecret }
                            Button("Dismiss", role: .cancel) { store.revealedOAuthClient = nil }
                        }
                        .font(.caption)
                    }
                }

                if let (name, raw) = store.revealedApiToken {
                    Section("New API Token: \(name)") {
                        Text(raw)
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                        HStack {
                            Button("Copy Token") { UIPasteboard.general.string = raw }
                            Button("Dismiss", role: .cancel) { store.revealedApiToken = nil }
                        }
                    }
                }

                Section("Connected AI Apps (\(store.oauthGrants.count))") {
                    if store.oauthGrants.isEmpty {
                        Text("No OAuth apps connected yet.")
                            .foregroundColor(DBTheme.textSecondary)
                    } else {
                        ForEach(store.oauthGrants) { g in
                            HStack {
                                VStack(alignment: .leading) {
                                    Text(g.clientName).font(.subheadline.weight(.semibold))
                                    Text(g.scope).font(.caption2).foregroundColor(DBTheme.textSecondary)
                                }
                                Spacer()
                                Button("Disconnect", role: .destructive) {
                                    Task { await store.revokeOAuthGrant(id: g.id) }
                                }
                                .font(.caption)
                            }
                        }
                    }
                }

                Section("Static OAuth App Credentials") {
                    Picker("Preset", selection: $oauthPreset) {
                        Text("All Web Apps").tag("all_web")
                        Text("ChatGPT Web").tag("chatgpt_web")
                        Text("Claude Web").tag("claude_web")
                        Text("Gemini Web").tag("gemini_web")
                        Text("Custom").tag("custom")
                    }
                    TextField("App label (optional)", text: $oauthName)
                    if oauthPreset == "custom" {
                        TextField("Redirect URIs (comma-separated)", text: $customRedirect)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                    }
                    Button("Create OAuth App") {
                        let uris = oauthPreset == "custom" && !customRedirect.isEmpty
                            ? customRedirect.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
                            : nil
                        let label = oauthName.trimmingCharacters(in: .whitespaces)
                        oauthName = ""
                        Task { await store.createOAuthClient(preset: oauthPreset, name: label.isEmpty ? nil : label, redirectUris: uris) }
                    }
                    ForEach(store.oauthClients) { c in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(c.clientName).font(.subheadline)
                                Text(c.clientId).font(.caption2.monospaced()).foregroundColor(DBTheme.textSecondary)
                            }
                            Spacer()
                            Button("Delete", role: .destructive) {
                                Task { await store.deleteOAuthClient(clientId: c.clientId) }
                            }
                            .font(.caption)
                        }
                    }
                }

                Section("Manual API Tokens (db_pat_)") {
                    HStack {
                        TextField("Token name", text: $newTokenName)
                        Button("Create") {
                            let n = newTokenName
                            Task { await store.createApiToken(name: n) }
                        }
                    }
                    ForEach(store.apiTokens) { tok in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(tok.name).font(.subheadline)
                                Text(tok.tokenPrefix).font(.caption2.monospaced()).foregroundColor(DBTheme.textSecondary)
                            }
                            Spacer()
                            Button("Revoke", role: .destructive) {
                                Task { await store.revokeApiToken(id: tok.id) }
                            }
                            .font(.caption)
                        }
                    }
                }
            }
            .navigationTitle("AI & MCP")
            .task { await store.refreshMcpData() }
            .refreshable { await store.refreshMcpData() }
        }
    }

    @ViewBuilder
    private var setupInstructions: some View {
        switch selectedClient {
        case "chatgpt":
            Text("In ChatGPT -> Settings -> Connectors -> Add MCP Server, paste the MCP URL and select OAuth.")
                .font(.caption).foregroundColor(DBTheme.textSecondary)
        case "claude":
            Text("In claude.ai -> Settings -> Integrations -> Add Custom Connector, paste the MCP URL and click Connect.")
                .font(.caption).foregroundColor(DBTheme.textSecondary)
        case "gemini":
            VStack(alignment: .leading, spacing: 4) {
                Text("Create a static OAuth app below for Gemini Web/Enterprise, using:")
                    .font(.caption).foregroundColor(DBTheme.textSecondary)
                Text("Auth: \(authURL)\nToken: \(tokenURL)\nScope: deskbridge:mcp")
                    .font(.caption2.monospaced()).foregroundColor(DBTheme.accent)
            }
        case "antigravity":
            Text("agy mcp add --type http deskbridge \(mcpURL)")
                .font(.caption2.monospaced()).textSelection(.enabled)
        case "claude_code":
            Text("claude mcp add --scope user --transport http deskbridge \(mcpURL)")
                .font(.caption2.monospaced()).textSelection(.enabled)
        default:
            Text("Add HTTP MCP server URL \(mcpURL) in Cursor or VS Code settings.")
                .font(.caption).foregroundColor(DBTheme.textSecondary)
        }
    }
}

public struct TechAdminTab: View {
    @ObservedObject var store: TechnicianStore
    @State private var instKeyId = ""
    @State private var instApiToken = ""
    @State private var regEmail = ""
    @State private var regNote = ""

    public var body: some View {
        NavigationStack {
            List {
                if let err = store.adminError {
                    Section {
                        Text(err).font(.caption).foregroundColor(DBTheme.danger)
                    }
                }
                if let msg = store.statusMessage {
                    Section {
                        Text(msg).font(.caption).foregroundColor(DBTheme.emerald)
                    }
                }

                if let ov = store.adminStats {
                    Section("Overview") {
                        LabeledContent("Sessions", value: "\(ov.sessionsActive) active / \(ov.sessionsTotal) total")
                        LabeledContent("Devices", value: "\(ov.devicesOnline) online / \(ov.devicesTotal) total")
                        LabeledContent("Technicians", value: "\(ov.technicianCount)")
                    }

                    Section("Instance Shared Cloudflare TURN") {
                        LabeledContent("Source", value: ov.adminRelaySource)
                        if let kid = ov.adminRelayKeyId, !kid.isEmpty {
                            LabeledContent("TURN Key ID", value: kid).font(.caption.monospaced())
                        }
                        Button("Use My Personal TURN Key") {
                            Task { await store.configureAdminInstanceTurn(action: "use_my_turn") }
                        }
                        .disabled(store.adminBusy)
                        TextField("Instance TURN Key ID", text: $instKeyId)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Instance TURN API Token", text: $instApiToken)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        Button("Save Instance TURN Key") {
                            let k = instKeyId; let t = instApiToken
                            instKeyId = ""; instApiToken = ""
                            Task { await store.configureAdminInstanceTurn(action: "manual", turnKeyId: k, turnApiToken: t) }
                        }
                        .disabled(store.adminBusy || instKeyId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || instApiToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        Button("Clear Stored Instance TURN", role: .destructive) {
                            Task { await store.configureAdminInstanceTurn(action: "clear") }
                        }
                        .disabled(store.adminBusy)
                    }

                    Section("Authorized Technician Emails") {
                        Text("Register emails allowed to sign in as Technicians via Google, Microsoft, Apple, or DeskBridge Account.")
                            .font(.caption2)
                            .foregroundColor(DBTheme.textSecondary)
                        TextField("technician@company.com", text: $regEmail)
                            .textInputAutocapitalization(.never)
                            .keyboardType(.emailAddress)
                            .autocorrectionDisabled()
                        TextField("Optional Note", text: $regNote)
                        Button("Register Email") {
                            let em = regEmail.trimmingCharacters(in: .whitespacesAndNewlines)
                            let n = regNote.trimmingCharacters(in: .whitespacesAndNewlines)
                            regEmail = ""; regNote = ""
                            Task { await store.adminRegisterTechnician(email: em, note: n.isEmpty ? nil : n) }
                        }
                        .disabled(store.adminBusy || regEmail.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                        if let authTechs = ov.authorizedTechnicians, !authTechs.isEmpty {
                            ForEach(authTechs) { entry in
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(entry.email).font(.caption.bold())
                                        if let note = entry.note, !note.isEmpty {
                                            Text(note)
                                                .font(.caption2)
                                                .foregroundColor(DBTheme.textSecondary)
                                        }
                                    }
                                    Spacer()
                                    Button("Remove", role: .destructive) {
                                        Task { await store.adminRemoveTechnician(email: entry.email) }
                                    }
                                    .font(.caption)
                                    .disabled(store.adminBusy)
                                }
                            }
                        }
                    }

                    if let guardInfo = ov.externalIdGuard {
                        Section("Entra External ID MAU Guard (\(guardInfo.monthYm))") {
                            LabeledContent("Monthly Active Users", value: "\(guardInfo.currentMau) / \(guardInfo.maxMau)")
                            LabeledContent("Status", value: guardInfo.paused ? "Paused" : "Active")
                                .foregroundColor(guardInfo.paused ? DBTheme.amber : DBTheme.emerald)
                            Button(guardInfo.paused ? "Reset Guard" : "Trip Pause") {
                                Task { await store.adminExternalIdGuard(action: guardInfo.paused ? "reset" : "trip") }
                            }
                            .disabled(store.adminBusy)
                        }
                    }

                    if !ov.technicians.isEmpty {
                        Section("Recent Active Technicians (\(ov.technicians.count))") {
                            ForEach(ov.technicians.prefix(20)) { t in
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(t.email).font(.caption.bold())
                                    Text("Mode: \(t.effectiveMode)\(t.turnLinked ? " · BYO TURN" : "")")
                                        .font(.caption2).foregroundColor(DBTheme.textSecondary)
                                }
                            }
                        }
                    }
                } else {
                    Section {
                        Button(store.adminBusy ? "Loading Overview..." : "Load Admin Dashboard") {
                            Task { await store.refreshAdminOverview() }
                        }
                        .disabled(store.adminBusy)
                    }
                }
            }
            .navigationTitle("Admin Dashboard")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        Task { await store.refreshAdminOverview() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .disabled(store.adminBusy)
                }
            }
            .task {
                if store.adminStats == nil {
                    await store.refreshAdminOverview()
                }
            }
        }
    }
}
