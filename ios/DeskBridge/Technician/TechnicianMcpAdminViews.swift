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
