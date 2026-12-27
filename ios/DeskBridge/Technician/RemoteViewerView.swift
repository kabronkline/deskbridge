import SwiftUI
import UniformTypeIdentifiers

private enum ViewerPanel: String, Identifiable {
    case chat
    case clipboard
    case files
    case diagnostics
    case terminal
    case ai

    var id: String { rawValue }
}

private enum WindowsUacMode: Equatable {
    case activeSystem
    case activeAdminNoSecDesk
    case offAdminBlocked
    case offStandardUser
    case offUserUpgradeable
}

public struct RemoteViewerView: View {
    @StateObject private var controller: TechnicianSessionController
    @ObservedObject var settings: AppSettings
    let technicianName: String
    let onExit: () -> Void

    @State private var pointerMode: PointerMode
    @State private var toolMode: ViewerToolMode = .control
    @State private var annotationColor = "#ef4444"
    @State private var localStrokes: [AnnotationStroke] = []
    @State private var activePanel: ViewerPanel?
    @State private var showKeyboardBar = false
    @State private var showSasDialog = false
    @State private var showUacStatusAlert = false
    @State private var showEndConfirm = false
    @State private var showFileImporter = false
    @State private var shareURL: URL?
    @State private var showUacCredsSheet = false
    @State private var uacUsername = ""
    @State private var uacPassword = ""

    // Keyboard drawer state
    @State private var textInput = ""
    @State private var modCtrl = false
    @State private var modAlt = false
    @State private var modShift = false
    @State private var modMeta = false

    // Panel input state
    @State private var chatDraft = ""
    @State private var newFolderName = ""
    @State private var terminalCommand = ""

    private let palette = ["#ef4444", "#f59e0b", "#22c55e", "#38bdf8", "#a855f7", "#ffffff"]

    public init(
        code: String,
        serverURL: String,
        token: String,
        psk: String?,
        note: String?,
        settings: AppSettings,
        technicianName: String,
        onExit: @escaping () -> Void
    ) {
        _controller = StateObject(
            wrappedValue: TechnicianSessionController(
                code: code,
                serverURL: serverURL,
                token: token,
                psk: psk,
                note: note
            )
        )
        self.settings = settings
        self.technicianName = technicianName
        self.onExit = onExit
        _pointerMode = State(initialValue: settings.pointerMode)
    }

    public var body: some View {
        ZStack {
            DBTheme.background.ignoresSafeArea()

            VStack(spacing: 0) {
                topToolbar

                if controller.isIOSGuidedGuest && controller.phase == .active {
                    HStack(spacing: 8) {
                        Image(systemName: "hand.point.up.left.fill")
                            .foregroundColor(DBTheme.accent)
                        Text("iOS Guided View — Tap or draw on screen to point for Guest")
                            .font(.caption.weight(.medium))
                            .foregroundColor(DBTheme.textPrimary)
                        Spacer()
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(DBTheme.accentStrong.opacity(0.2))
                }

                if controller.desktopState?.uacPromptActive == true || controller.guestInfo?.uacPromptActive == true {
                    let canUac = controller.desktopState?.canInteractWithUac ?? controller.guestInfo?.canInteractWithUac ?? false
                    HStack(spacing: 8) {
                        Image(systemName: "shield.lefthalf.filled")
                            .foregroundColor(DBTheme.amber)
                        Text("UAC Active")
                            .font(.caption.bold())
                            .foregroundColor(.white)
                        Spacer()
                        if canUac {
                            Button("Accept") { controller.respondToUacPrompt(action: "accept") }
                                .buttonStyle(.borderedProminent).tint(DBTheme.emerald).font(.caption)
                            Button("Deny") { controller.respondToUacPrompt(action: "deny") }
                                .buttonStyle(.bordered).font(.caption)
                            Button("Login") { showUacCredsSheet = true }
                                .buttonStyle(.bordered).font(.caption)
                        } else if windowsUacMode == .offStandardUser {
                            Text("Standard User (Guest clicks locally)")
                                .font(.caption2)
                                .foregroundColor(DBTheme.amber)
                            Button("Admin Upgrade") { controller.sendSpecialAction("elevate_service") }
                                .buttonStyle(.bordered).font(.caption)
                        } else {
                            Text("Mode Off")
                                .font(.caption2)
                                .foregroundColor(DBTheme.amber)
                            Button("Upgrade Service") { controller.sendSpecialAction("elevate_service") }
                                .buttonStyle(.borderedProminent).tint(DBTheme.emerald).font(.caption)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(DBTheme.amber.opacity(0.22))
                }

                if let front = controller.pendingAiApprovals.first {
                    HStack(spacing: 8) {
                        Image(systemName: "sparkles")
                            .foregroundColor(DBTheme.accent)
                        VStack(alignment: .leading, spacing: 1) {
                            Text("AI: \(front.tool)").font(.caption.monospaced().bold()).foregroundColor(.white)
                            Text(front.summary).font(.caption2).foregroundColor(DBTheme.textSecondary).lineLimit(1)
                        }
                        Spacer()
                        Button("Approve") {
                            controller.decideAiApproval(requestId: front.id, approved: true)
                        }
                        .buttonStyle(.borderedProminent).tint(DBTheme.emerald).font(.caption)
                        Button("Deny") {
                            controller.decideAiApproval(requestId: front.id, approved: false)
                        }
                        .buttonStyle(.bordered).font(.caption)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(DBTheme.accentStrong.opacity(0.25))
                }

                if let mismatch = controller.e2eeMismatch {
                    HStack(spacing: 10) {
                        Image(systemName: "exclamationmark.shield.fill")
                            .foregroundColor(DBTheme.amber)
                        Text(mismatch)
                            .font(.caption)
                            .foregroundColor(.white)
                        Spacer()
                        Button("Switch to SAS") {
                            controller.renegotiateSasOnly()
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundColor(.black)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(DBTheme.amber)
                        .clipShape(Capsule())
                    }
                    .padding(10)
                    .background(DBTheme.amber.opacity(0.2))
                }

                if let err = controller.errorMessage {
                    HStack {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundColor(DBTheme.danger)
                        Text(err)
                            .font(.caption)
                            .foregroundColor(.white)
                        Spacer()
                        Button { controller.errorMessage = nil } label: {
                            Image(systemName: "xmark")
                                .font(.caption)
                                .foregroundColor(DBTheme.textSecondary)
                        }
                    }
                    .padding(10)
                    .background(DBTheme.danger.opacity(0.18))
                }

                ZStack {
                    if let img = controller.currentFrameImage {
                        RemoteCanvasRepresentable(
                            image: img,
                            pointerMode: pointerMode,
                            toolMode: toolMode,
                            annotationColor: annotationColor,
                            virtualCursorNorm: controller.virtualCursorNorm,
                            activeDisplayId: controller.activeDisplayId.isEmpty ? nil : controller.activeDisplayId,
                            strokes: localStrokes,
                            onMove: { x, y in controller.sendMouseMove(x: x, y: y) },
                            onMouseDown: { x, y, btn, clicks in
                                controller.sendMouseDown(x: x, y: y, button: btn, clicks: clicks)
                            },
                            onMouseUp: { x, y, btn in controller.sendMouseUp(x: x, y: y, button: btn) },
                            onWheel: { x, y, dx, dy in controller.sendMouseWheel(x: x, y: y, deltaX: dx, deltaY: dy) },
                            onLaser: { x, y, active in controller.sendAnnotateLaser(x: x, y: y, active: active) },
                            onStrokeComplete: { stroke in
                                localStrokes.append(stroke)
                                controller.sendAnnotateStroke(stroke)
                            }
                        )
                    } else {
                        waitingPlaceholder
                    }

                    if let notice = controller.lastNotice {
                        VStack {
                            Spacer()
                            HStack(spacing: 6) {
                                if controller.lastNoticeIsWarning {
                                    Image(systemName: "exclamationmark.triangle.fill")
                                        .font(.caption)
                                        .foregroundColor(DBTheme.amber)
                                }
                                Text(notice)
                                    .font(.caption.weight(.medium))
                                    .foregroundColor(controller.lastNoticeIsWarning ? DBTheme.amber : .white)
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                            .background(Color.black.opacity(0.8))
                            .overlay(
                                Capsule().stroke(controller.lastNoticeIsWarning ? DBTheme.amber.opacity(0.6) : Color.clear, lineWidth: 1)
                            )
                            .clipShape(Capsule())
                            .padding(.bottom, 12)
                        }
                        .allowsHitTesting(false)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)

                if toolMode != .control {
                    annotationBar
                }

                if showKeyboardBar {
                    keyboardDrawer
                }

                bottomActionBar
            }
        }
        .onAppear {
            controller.aiMode = AiCopilotMode.from(raw: settings.defaultAiMode)
            controller.connect()
        }
        .sheet(isPresented: $showUacCredsSheet) {
            NavigationStack {
                Form {
                    Section("Admin Credentials for UAC Prompt") {
                        TextField("DOMAIN\\Admin or .\\Admin", text: $uacUsername)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        SecureField("Password", text: $uacPassword)
                    }
                    Section {
                        Button("Submit") {
                            let u = uacUsername
                            let p = uacPassword
                            uacPassword = ""
                            showUacCredsSheet = false
                            controller.respondToUacPrompt(action: "credentials", username: u, password: p)
                        }
                        .disabled(uacUsername.isEmpty)
                    }
                }
                .navigationTitle("UAC Credentials")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { showUacCredsSheet = false }
                    }
                }
            }
            .preferredColorScheme(.dark)
        }
        .onDisappear {
            controller.disconnect(endSessionOnServer: false)
        }
        .onChange(of: controller.shareableDownloadURL) { nextURL in
            if let nextURL {
                shareURL = nextURL
            }
        }
        .alert("End Support Session?", isPresented: $showEndConfirm) {
            Button("Leave Viewer Only") {
                controller.disconnect(endSessionOnServer: false)
                onExit()
            }
            Button("End Session for Everyone", role: .destructive) {
                controller.disconnect(endSessionOnServer: true)
                onExit()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Leaving keeps session \(controller.formattedCode) open. Ending disconnects the Guest immediately.")
        }
        .alert("End-to-End Encryption", isPresented: $showSasDialog) {
            Button("OK", role: .cancel) {}
        } message: {
            if let v = controller.e2eeVerified {
                Text("Mode: \(v.pskBound ? "Security Key (#k=) + ML-KEM-1024 + ECDH P-521" : "ML-KEM-1024 + ECDH P-521 SAS Verification")\n\nCode: \(v.sasCode)\nSymbols: \(v.sasEmojis.joined(separator: " "))\n\(v.sasLabels.joined(separator: " · "))\n\nFingerprint: \(v.fingerprintHex)")
            } else {
                Text("Waiting for peer encryption handshake...")
            }
        }
        .alert("Windows UAC Secure Desktop", isPresented: $showUacStatusAlert) {
            if let mode = windowsUacMode, mode != .activeSystem {
                let btnTitle = mode == .offStandardUser ? "Upgrade Service (Admin Login)" : "Upgrade to System Service"
                Button(btnTitle) {
                    controller.sendSpecialAction("elevate_service")
                }
            }
            Button("OK", role: .cancel) {}
        } message: {
            Text(uacStatusSummaryText)
        }
        .sheet(item: $activePanel) { panel in
            panelSheet(panel)
        }
        .sheet(isPresented: Binding(get: { shareURL != nil }, set: { if !$0 { shareURL = nil } })) {
            if let url = shareURL {
                ActivityView(items: [url])
            }
        }
        .fileImporter(
            isPresented: $showFileImporter,
            allowedContentTypes: [.data, .item],
            allowsMultipleSelection: false
        ) { result in
            if case .success(let urls) = result, let first = urls.first {
                controller.uploadLocalFile(url: first, targetDir: controller.fsPath.isEmpty ? nil : controller.fsPath)
            }
        }
    }

    // MARK: - Top Toolbar

    private var topToolbar: some View {
        HStack(spacing: 10) {
            Button {
                showEndConfirm = true
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "chevron.left")
                    Text("Close")
                }
                .font(.subheadline.weight(.semibold))
                .foregroundColor(DBTheme.textPrimary)
            }

            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text(controller.formattedCode)
                        .font(.system(.subheadline, design: .monospaced).weight(.bold))
                        .foregroundColor(.white)
                    statusPill
                }
                if let info = controller.guestInfo {
                    Text("\(info.hostname) · \(info.osVersion)")
                        .font(.caption2)
                        .foregroundColor(DBTheme.textSecondary)
                        .lineLimit(1)
                }
            }

            Spacer()

            Button {
                showSasDialog = true
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: controller.e2eeConfirmed ? "lock.shield.fill" : "lock.open")
                    if let v = controller.e2eeVerified {
                        Text(v.sasCode)
                            .font(.system(.caption2, design: .monospaced).weight(.bold))
                    }
                }
                .foregroundColor(controller.e2eeConfirmed ? DBTheme.emerald : DBTheme.amber)
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .background((controller.e2eeConfirmed ? DBTheme.emerald : DBTheme.amber).opacity(0.15))
                .clipShape(Capsule())
            }

            if let mode = windowsUacMode {
                let (label, icon, tint): (String, String, Color) = {
                    switch mode {
                    case .activeSystem: return ("UAC On", "checkmark.shield.fill", DBTheme.emerald)
                    case .activeAdminNoSecDesk: return ("UAC Admin", "checkmark.shield.fill", DBTheme.emerald)
                    case .offAdminBlocked: return ("UAC Off", "shield.slash.fill", DBTheme.amber)
                    case .offStandardUser: return ("Std User", "exclamationmark.shield.fill", DBTheme.amber)
                    case .offUserUpgradeable: return ("UAC Off", "shield.slash", DBTheme.textSecondary)
                    }
                }()
                Button {
                    showUacStatusAlert = true
                } label: {
                    HStack(spacing: 3) {
                        Image(systemName: icon)
                            .font(.caption2)
                        Text(label)
                            .font(.system(size: 10, weight: .bold))
                    }
                    .foregroundColor(tint)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 5)
                    .background(tint.opacity(0.15))
                    .clipShape(Capsule())
                }
            }

            if controller.fps > 0 || controller.rttMs != nil {
                Text("\(controller.fps) fps" + (controller.rttMs.map { " · \($0)ms" } ?? ""))
                    .font(.caption2.monospacedDigit())
                    .foregroundColor(DBTheme.textSecondary)
            }

            if controller.displays.count > 1 {
                Menu {
                    ForEach(controller.displays) { d in
                        Button {
                            controller.selectDisplay(d.id)
                        } label: {
                            HStack {
                                Text("\(d.name) (\(d.width)×\(d.height))")
                                if d.id == controller.activeDisplayId {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    Image(systemName: "display.2")
                        .foregroundColor(DBTheme.textPrimary)
                        .padding(6)
                        .background(DBTheme.surface)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                }
            }

            Menu {
                ForEach(["auto", "native", "high", "balanced", "fast"], id: \.self) { q in
                    Button {
                        controller.setQuality(q)
                    } label: {
                        HStack {
                            Text(q.capitalized)
                            if q == controller.qualityPreset { Image(systemName: "checkmark") }
                        }
                    }
                }
                Divider()
                Button(controller.phase == .paused ? "Resume Session" : "Pause Session") {
                    controller.togglePause()
                }
                Button("Refresh Screen") {
                    controller.sendSpecialAction("refresh_screen")
                }
            } label: {
                Image(systemName: "slider.horizontal.3")
                    .foregroundColor(DBTheme.textPrimary)
                    .padding(6)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(DBTheme.card)
    }

    private var statusPill: some View {
        let (label, color): (String, Color) = {
            switch controller.phase {
            case .idle, .connecting: return ("Connecting", DBTheme.amber)
            case .waitingForGuest: return ("Waiting", DBTheme.amber)
            case .pendingConsent: return ("Consent", DBTheme.accent)
            case .active: return ("Live", DBTheme.emerald)
            case .paused: return ("Paused", DBTheme.amber)
            case .ended: return ("Ended", DBTheme.danger)
            }
        }()
        return Text(label)
            .font(.system(size: 10, weight: .bold))
            .foregroundColor(color)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(color.opacity(0.18))
            .clipShape(Capsule())
    }

    private var waitingPlaceholder: some View {
        VStack(spacing: 16) {
            if case .ended(let reason) = controller.phase {
                Image(systemName: "phone.down.fill")
                    .font(.system(size: 40))
                    .foregroundColor(DBTheme.danger)
                Text("Session Ended")
                    .font(.title3.bold())
                    .foregroundColor(.white)
                Text(reason)
                    .font(.subheadline)
                    .foregroundColor(DBTheme.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
                Button("Return to Console") {
                    onExit()
                }
                .buttonStyle(.borderedProminent)
                .tint(DBTheme.accentStrong)
            } else {
                ProgressView()
                    .scaleEffect(1.3)
                    .tint(DBTheme.accent)
                Text(controller.phase == .waitingForGuest ? "Waiting for Guest to join \(controller.formattedCode)..." : "Waiting for screen frame...")
                    .font(.headline)
                    .foregroundColor(.white)
                    .multilineTextAlignment(.center)
                Text("Encrypted end-to-end with ML-KEM-1024 + ECDH P-521 + HKDF-SHA-512 + AES-256-GCM.")
                    .font(.caption)
                    .foregroundColor(DBTheme.textSecondary)
            }
        }
        .padding(24)
    }

    // MARK: - Annotation Strip

    private var annotationBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 10) {
                ForEach(ViewerToolMode.allCases.filter { $0 != .control }, id: \.self) { t in
                    Button {
                        toolMode = t
                    } label: {
                        Text(t.rawValue.capitalized)
                            .font(.caption.weight(.semibold))
                            .foregroundColor(toolMode == t ? .black : .white)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(toolMode == t ? DBTheme.accent : DBTheme.surface)
                            .clipShape(Capsule())
                    }
                }
                Divider().frame(height: 18)
                ForEach(palette, id: \.self) { hex in
                    Circle()
                        .fill(Color(hex: hex))
                        .frame(width: 22, height: 22)
                        .overlay(
                            Circle().stroke(Color.white, lineWidth: annotationColor == hex ? 2.5 : 0)
                        )
                        .onTapGesture { annotationColor = hex }
                }
                Button("Clear") {
                    localStrokes.removeAll()
                    controller.clearAnnotations()
                }
                .font(.caption.weight(.semibold))
                .foregroundColor(DBTheme.danger)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
        }
        .background(DBTheme.card.opacity(0.95))
    }

    // MARK: - Keyboard Drawer

    private var keyboardDrawer: some View {
        VStack(spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    modToggle("Ctrl", isOn: $modCtrl)
                    modToggle("Alt", isOn: $modAlt)
                    modToggle("Shift", isOn: $modShift)
                    modToggle("Cmd", isOn: $modMeta)
                    Divider().frame(height: 18)
                    keyChip("Esc", code: "Escape", key: "Escape")
                    keyChip("Tab", code: "Tab", key: "Tab")
                    keyChip("Enter", code: "Enter", key: "Enter")
                    keyChip("Del", code: "Delete", key: "Delete")
                    keyChip("←", code: "ArrowLeft", key: "ArrowLeft")
                    keyChip("↑", code: "ArrowUp", key: "ArrowUp")
                    keyChip("↓", code: "ArrowDown", key: "ArrowDown")
                    keyChip("→", code: "ArrowRight", key: "ArrowRight")
                }
                .padding(.horizontal, 12)
            }

            HStack(spacing: 8) {
                TextField("Type text to send...", text: $textInput)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .padding(8)
                    .background(DBTheme.surface)
                    .foregroundColor(.white)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                    .onSubmit { sendTypedText() }

                Button("Send") {
                    sendTypedText()
                }
                .font(.subheadline.weight(.semibold))
                .foregroundColor(.black)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(DBTheme.accent)
                .clipShape(RoundedRectangle(cornerRadius: 8))
            }
            .padding(.horizontal, 12)
        }
        .padding(.vertical, 8)
        .background(DBTheme.card)
    }

    private func modToggle(_ title: String, isOn: Binding<Bool>) -> some View {
        Button {
            isOn.wrappedValue.toggle()
        } label: {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundColor(isOn.wrappedValue ? .black : .white)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(isOn.wrappedValue ? DBTheme.accent : DBTheme.surface)
                .clipShape(RoundedRectangle(cornerRadius: 6))
        }
    }

    private func keyChip(_ label: String, code: String, key: String) -> some View {
        Button {
            let mods = ModifiersState(ctrl: modCtrl, alt: modAlt, shift: modShift, meta: modMeta)
            controller.sendKeyTap(code: code, key: key, modifiers: mods)
        } label: {
            Text(label)
                .font(.caption.weight(.semibold))
                .foregroundColor(.white)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(DBTheme.surface)
                .clipShape(RoundedRectangle(cornerRadius: 6))
        }
    }

    private func sendTypedText() {
        let activeMods = [
            modCtrl ? "ctrl" : nil,
            modAlt ? "alt" : nil,
            modShift ? "shift" : nil,
            modMeta ? "meta" : nil,
        ].compactMap { $0 }

        if !activeMods.isEmpty && textInput.count == 1 {
            controller.sendKeyCombo(modifiers: activeMods, code: textInput)
        } else {
            controller.sendKeyType(textInput)
        }
        textInput = ""
    }

    // MARK: - Bottom Action Bar

    private var bottomActionBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 10) {
                toolbarBtn(
                    icon: pointerMode == .trackpad ? "hand.draw.fill" : "hand.tap.fill",
                    title: pointerMode.label,
                    active: toolMode == .control
                ) {
                    if toolMode != .control {
                        toolMode = .control
                    } else {
                        pointerMode = (pointerMode == .trackpad) ? .direct : .trackpad
                    }
                }

                toolbarBtn(
                    icon: "pencil.tip.crop.circle",
                    title: "Annotate",
                    active: toolMode != .control
                ) {
                    toolMode = (toolMode == .control) ? .laser : .control
                }

                toolbarBtn(
                    icon: "keyboard",
                    title: "Keys",
                    active: showKeyboardBar
                ) {
                    showKeyboardBar.toggle()
                }

                Menu {
                    Button("Ctrl+Alt+Del") { controller.sendSpecialAction("ctrl_alt_del") }
                    Button("Lock Screen") { controller.sendSpecialAction("lock_screen") }
                    Button("Task Manager / Activity Monitor") { controller.sendSpecialAction("task_manager") }
                    Button("Switch Window") { controller.sendSpecialAction("switch_window") }
                    Button("Show Desktop") { controller.sendSpecialAction("show_desktop") }
                    Divider()
                    Button("Copy") { controller.sendSpecialAction("copy") }
                    Button("Paste") { controller.sendSpecialAction("paste") }
                    Button("Undo") { controller.sendSpecialAction("undo") }
                    Divider()
                    Button(controller.inputLocked ? "Unlock Guest Input" : "Lock Guest Input") {
                        controller.toggleInputLock()
                    }
                    if controller.guestInfo?.isWindowsGuest == true, let mode = windowsUacMode {
                        switch mode {
                        case .activeSystem:
                            Label("UAC Secure Desktop Active", systemImage: "checkmark.shield.fill")
                                .disabled(true)
                        case .activeAdminNoSecDesk, .offAdminBlocked:
                            Button("Upgrade to System Service (Instant)") {
                                controller.sendSpecialAction("elevate_service")
                            }
                        case .offStandardUser:
                            Button("Upgrade to System Service (Admin Login)") {
                                controller.sendSpecialAction("elevate_service")
                            }
                            Button("Elevate as Admin (Admin Login)") {
                                controller.sendSpecialAction("elevate_admin")
                            }
                        case .offUserUpgradeable:
                            Button("Upgrade to System Service (UAC)") {
                                controller.sendSpecialAction("elevate_service")
                            }
                            Button("Elevate as Admin") {
                                controller.sendSpecialAction("elevate_admin")
                            }
                        }
                    }
                    Button("Refresh Screen") { controller.sendSpecialAction("refresh_screen") }
                    Divider()
                    Button("Sign Out Guest") { controller.sendSpecialAction("sign_out") }
                    Button("Sleep") { controller.sendSpecialAction("sleep") }
                    Button("Hibernate") { controller.sendSpecialAction("hibernate") }
                    Button("Reboot", role: .destructive) { controller.sendSpecialAction("reboot") }
                    Button("Shutdown", role: .destructive) { controller.sendSpecialAction("shutdown") }
                } label: {
                    VStack(spacing: 2) {
                        Image(systemName: "bolt.circle")
                            .font(.system(size: 16))
                        Text("Actions")
                            .font(.system(size: 10, weight: .medium))
                    }
                    .foregroundColor(DBTheme.textPrimary)
                    .frame(minWidth: 52)
                    .padding(.vertical, 6)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                }

                toolbarBtn(
                    icon: "bubble.left.and.bubble.right",
                    title: "Chat",
                    badge: controller.unreadChat
                ) {
                    controller.unreadChat = 0
                    activePanel = .chat
                }

                toolbarBtn(icon: "doc.on.clipboard", title: "Clip") {
                    activePanel = .clipboard
                }

                toolbarBtn(icon: "folder", title: "Files") {
                    activePanel = .files
                    if controller.fsEntries.isEmpty { controller.listDirectory() }
                }

                toolbarBtn(icon: "cpu", title: "Info") {
                    activePanel = .diagnostics
                    controller.requestSysinfo()
                }

                toolbarBtn(
                    icon: "sparkles",
                    title: "AI",
                    badge: controller.pendingAiApprovals.count
                ) {
                    activePanel = .ai
                }

                if !controller.isIOSGuidedGuest {
                    toolbarBtn(icon: "terminal", title: "Term") {
                        activePanel = .terminal
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
        }
        .background(DBTheme.card)
    }

    private func toolbarBtn(
        icon: String,
        title: String,
        active: Bool = false,
        badge: Int = 0,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            ZStack(alignment: .topTrailing) {
                VStack(spacing: 2) {
                    Image(systemName: icon)
                        .font(.system(size: 16))
                    Text(title)
                        .font(.system(size: 10, weight: .medium))
                }
                .foregroundColor(active ? .black : DBTheme.textPrimary)
                .frame(minWidth: 52)
                .padding(.vertical, 6)
                .background(active ? DBTheme.accent : DBTheme.surface)
                .clipShape(RoundedRectangle(cornerRadius: 10))

                if badge > 0 {
                    Text("\(badge)")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundColor(.white)
                        .padding(.horizontal, 4)
                        .padding(.vertical, 1)
                        .background(DBTheme.danger)
                        .clipShape(Capsule())
                        .offset(x: 4, y: -4)
                }
            }
        }
    }

    // MARK: - Side Panels

    @ViewBuilder
    private func panelSheet(_ panel: ViewerPanel) -> some View {
        NavigationStack {
            Group {
                switch panel {
                case .chat: chatPanel
                case .clipboard: clipboardPanel
                case .files: filesPanel
                case .diagnostics: diagnosticsPanel
                case .terminal: terminalPanel
                case .ai: aiPanel
                }
            }
            .navigationTitle(panel.rawValue.capitalized)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { activePanel = nil }
                }
            }
        }
        .preferredColorScheme(.dark)
    }

    private var chatPanel: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(controller.chatMessages) { msg in
                        VStack(alignment: msg.sender == "technician" ? .trailing : .leading, spacing: 2) {
                            Text(msg.senderName)
                                .font(.caption2)
                                .foregroundColor(DBTheme.textSecondary)
                            Text(msg.text)
                                .font(.subheadline)
                                .foregroundColor(msg.sender == "technician" ? .black : .white)
                                .padding(10)
                                .background(msg.sender == "technician" ? DBTheme.accent : DBTheme.surface)
                                .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .frame(maxWidth: .infinity, alignment: msg.sender == "technician" ? .trailing : .leading)
                    }
                }
                .padding()
            }
            HStack(spacing: 8) {
                TextField("Message Guest...", text: $chatDraft)
                    .padding(10)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .onSubmit { submitChat() }
                Button("Send") { submitChat() }
                    .buttonStyle(.borderedProminent)
                    .tint(DBTheme.accentStrong)
            }
            .padding()
            .background(DBTheme.card)
        }
        .background(DBTheme.background)
    }

    private func submitChat() {
        let draft = chatDraft
        chatDraft = ""
        controller.sendChat(draft, senderName: technicianName)
    }

    private var clipboardPanel: some View {
        VStack(spacing: 16) {
            DBCard {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Bidirectional Clipboard Sync")
                        .font(.headline)
                        .foregroundColor(.white)
                    Text("Securely send your iPhone/iPad clipboard text to the remote device, or pull the remote clipboard here.")
                        .font(.subheadline)
                        .foregroundColor(DBTheme.textSecondary)
                    HStack {
                        Button("Send My Clipboard") {
                            controller.pushClipboard()
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(DBTheme.accentStrong)

                        Button("Pull Guest Clipboard") {
                            controller.requestClipboard()
                        }
                        .buttonStyle(.bordered)
                    }
                }
            }
            Spacer()
        }
        .padding()
        .background(DBTheme.background)
    }

    private var filesPanel: some View {
        VStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    if let parent = controller.fsParent {
                        Button {
                            controller.listDirectory(path: parent)
                        } label: {
                            Label("Up", systemImage: "arrow.up.left")
                        }
                        .buttonStyle(.bordered)
                    }
                    ForEach(controller.fsShortcuts) { s in
                        Button(s.label) {
                            controller.listDirectory(path: s.path)
                        }
                        .buttonStyle(.bordered)
                    }
                    Button {
                        showFileImporter = true
                    } label: {
                        Label("Upload", systemImage: "arrow.up.doc")
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(DBTheme.accentStrong)
                }
                .padding(.horizontal)
                .padding(.vertical, 10)
            }
            if !controller.fsPath.isEmpty {
                Text(controller.fsPath)
                    .font(.caption.monospaced())
                    .foregroundColor(DBTheme.textSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal)
                    .padding(.bottom, 6)
            }
            HStack(spacing: 8) {
                TextField("New folder name", text: $newFolderName)
                    .padding(8)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                Button("Create") {
                    controller.createDirectory(name: newFolderName)
                    newFolderName = ""
                }
                .buttonStyle(.bordered)
            }
            .padding(.horizontal)
            .padding(.bottom, 8)

            List {
                if !controller.transfers.isEmpty {
                    Section("Transfers") {
                        ForEach(controller.transfers) { t in
                            HStack {
                                VStack(alignment: .leading) {
                                    Text(t.fileName).font(.subheadline)
                                    Text("\(t.direction == "to_tech" ? "Download" : "Upload") · \(t.status) · \(t.progressPct)%")
                                        .font(.caption)
                                        .foregroundColor(DBTheme.textSecondary)
                                }
                                Spacer()
                                if let url = t.localURL {
                                    Button("Share") { shareURL = url }
                                        .buttonStyle(.bordered)
                                }
                            }
                        }
                    }
                }
                Section("Files") {
                    if controller.fsLoading {
                        ProgressView()
                    } else if let err = controller.fsError {
                        Text(err).foregroundColor(DBTheme.danger)
                    } else {
                        ForEach(controller.fsEntries) { entry in
                            Button {
                                if entry.isDirectory {
                                    controller.listDirectory(path: entry.path)
                                } else {
                                    controller.downloadRemoteFile(remotePath: entry.path)
                                }
                            } label: {
                                HStack {
                                    Image(systemName: entry.isDirectory ? "folder.fill" : "doc.fill")
                                        .foregroundColor(entry.isDirectory ? DBTheme.accent : DBTheme.textSecondary)
                                    VStack(alignment: .leading) {
                                        Text(entry.name)
                                            .foregroundColor(.white)
                                        if !entry.isDirectory {
                                            Text(CodeUtils.formatBytes(entry.size))
                                                .font(.caption2)
                                                .foregroundColor(DBTheme.textSecondary)
                                        }
                                    }
                                    Spacer()
                                    if !entry.isDirectory {
                                        Image(systemName: "arrow.down.circle")
                                            .foregroundColor(DBTheme.accent)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .listStyle(.insetGrouped)
        }
        .background(DBTheme.background)
    }

    private var windowsUacMode: WindowsUacMode? {
        guard let g = controller.guestInfo, g.isWindowsGuest else { return nil }
        let snap = controller.desktopState
        let isSystem = snap?.isSystem ?? g.isSystem ?? false
        if isSystem { return .activeSystem }
        let isElevated = snap?.isElevated ?? g.isElevated ?? false
        let secureDesktop = g.uacSecureDesktopEnabled ?? true
        let canInteract = snap?.canInteractWithUac ?? g.canInteractWithUac ?? (isElevated && !secureDesktop)
        if isElevated {
            return canInteract ? .activeAdminNoSecDesk : .offAdminBlocked
        }
        if g.canElevate == false {
            return .offStandardUser
        }
        return .offUserUpgradeable
    }

    private var formattedServiceState: String {
        switch controller.desktopState?.serviceState ?? controller.guestInfo?.serviceState ?? "unknown" {
        case "running": return "Running"
        case "stopped": return "Stopped"
        case "not_installed": return "Not Installed"
        case "unavailable": return "Unavailable"
        default: return "Unknown"
        }
    }

    private var uacStatusSummaryText: String {
        guard let mode = windowsUacMode else { return "" }
        let osPolicy: String = {
            if let enabled = controller.guestInfo?.uacSecureDesktopEnabled {
                return enabled ? "Enabled" : "Disabled"
            }
            return "Unknown"
        }()
        let desc: String
        let acct: String
        switch mode {
        case .activeSystem:
            desc = "Active — DeskBridgeService (LocalSystem) can view and respond to UAC prompts, lock screens, and Ctrl+Alt+Del."
            acct = "LocalSystem Service"
        case .activeAdminNoSecDesk:
            desc = "Active (Admin) — OS Secure Desktop dimming is disabled, so UAC prompts are controllable."
            acct = "Administrator (Elevated)"
        case .offAdminBlocked:
            desc = "Off — OS Secure Desktop blocks Admin mode. Upgrade to System Service (no UAC click needed)."
            acct = "Administrator (Elevated)"
        case .offStandardUser:
            desc = "Off — Guest is a Standard Windows user (non-admin). Installing System Service requires Administrator credentials; otherwise the Guest clicks UAC prompts locally."
            acct = "Standard User (Non-Admin)"
        case .offUserUpgradeable:
            desc = "Off — Running in user mode. Upgrade to System Service once for full UAC Secure Desktop control."
            acct = "Administrator (Standard Token)"
        }
        return "\(desc)\n\nGuest Account: \(acct)\nSystem Service: \(formattedServiceState)\nOS Secure Desktop Policy: \(osPolicy)"
    }

    private var diagnosticsPanel: some View {
        List {
            if let info = controller.guestInfo, info.isWindowsGuest, let mode = windowsUacMode {
                Section("Windows Privilege & UAC") {
                    let uacLabel: String = {
                        switch mode {
                        case .activeSystem: return "Active (LocalSystem)"
                        case .activeAdminNoSecDesk: return "Active (Admin)"
                        default: return "Off (Guest handles locally)"
                        }
                    }()
                    let acctLabel: String = {
                        switch mode {
                        case .activeSystem: return "LocalSystem Service"
                        case .activeAdminNoSecDesk, .offAdminBlocked: return "Administrator (Elevated)"
                        case .offUserUpgradeable: return "Administrator (Standard Token)"
                        case .offStandardUser: return "Standard User (Non-Admin)"
                        }
                    }()
                    let osPolicy: String = {
                        if let enabled = info.uacSecureDesktopEnabled {
                            return enabled ? "Enabled" : "Disabled"
                        }
                        return "Unknown"
                    }()
                    LabeledContent("UAC Secure Desktop", value: uacLabel)
                    LabeledContent("Guest Account", value: acctLabel)
                    LabeledContent("System Service", value: formattedServiceState)
                    LabeledContent("OS Secure Desktop Policy", value: osPolicy)
                }
            }
            if controller.telemetryLoading {
                ProgressView("Collecting diagnostics...")
            } else if let tel = controller.telemetry {
                Section("System") {
                    LabeledContent("Host", value: tel.hostname)
                    LabeledContent("OS", value: "\(tel.osRelease) (\(tel.arch))")
                    LabeledContent("CPU", value: "\(tel.cpuModel) (\(tel.cpuCores) cores · \(tel.cpuLoadPercent)%)")
                    LabeledContent("Memory", value: "\(CodeUtils.formatBytes(tel.memoryUsedBytes)) / \(CodeUtils.formatBytes(tel.memoryTotalBytes))")
                    LabeledContent("Uptime", value: "\(tel.uptimeSeconds / 3600)h \((tel.uptimeSeconds % 3600) / 60)m")
                }
                Section("Storage") {
                    ForEach(tel.disks) { disk in
                        LabeledContent(disk.mount, value: "\(CodeUtils.formatBytes(disk.freeBytes)) free / \(CodeUtils.formatBytes(disk.totalBytes))")
                    }
                }
                Section("Network") {
                    ForEach(tel.networkInterfaces) { net in
                        LabeledContent(net.name, value: net.address)
                    }
                }
                Section("Processes / Status") {
                    ForEach(tel.processes.prefix(60)) { proc in
                        HStack {
                            VStack(alignment: .leading) {
                                Text(proc.name).font(.subheadline)
                                Text("PID \(proc.pid)" + (proc.memory.map { " · \($0)" } ?? "") + (proc.cpu.map { " · \($0)" } ?? ""))
                                    .font(.caption2)
                                    .foregroundColor(DBTheme.textSecondary)
                            }
                            Spacer()
                            if proc.pid >= 100 && !controller.isIOSGuidedGuest {
                                Button("End", role: .destructive) {
                                    controller.killProcess(pid: proc.pid)
                                }
                                .buttonStyle(.bordered)
                                .font(.caption)
                            }
                        }
                    }
                }
            } else {
                Button("Load Diagnostics") {
                    controller.requestSysinfo()
                }
            }
        }
        .refreshable {
            controller.requestSysinfo()
        }
    }

    private var terminalPanel: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    ForEach(controller.terminalEntries) { entry in
                        VStack(alignment: .leading, spacing: 4) {
                            Text("$ \(entry.command)")
                                .font(.caption.monospaced().bold())
                                .foregroundColor(DBTheme.accent)
                            if entry.running {
                                ProgressView().scaleEffect(0.8)
                            } else {
                                if !entry.stdout.isEmpty {
                                    Text(entry.stdout)
                                        .font(.caption2.monospaced())
                                        .foregroundColor(.white)
                                        .textSelection(.enabled)
                                }
                                if !entry.stderr.isEmpty {
                                    Text(entry.stderr)
                                        .font(.caption2.monospaced())
                                        .foregroundColor(DBTheme.danger)
                                        .textSelection(.enabled)
                                }
                                Text("exit \(entry.exitCode) · \(entry.cwd)")
                                    .font(.caption2.monospaced())
                                    .foregroundColor(DBTheme.textSecondary)
                            }
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(DBTheme.card)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                    }
                }
                .padding()
            }
            HStack(spacing: 8) {
                TextField("Command...", text: $terminalCommand)
                    .font(.subheadline.monospaced())
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .padding(10)
                    .background(DBTheme.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .onSubmit { runTerminal() }
                Button("Run") { runTerminal() }
                    .buttonStyle(.borderedProminent)
                    .tint(DBTheme.accentStrong)
            }
            .padding()
            .background(DBTheme.card)
        }
        .background(DBTheme.background)
    }

    private var aiPanel: some View {
        List {
            Section("AI Co-Pilot Mode") {
                Picker("Mode", selection: Binding(
                    get: { controller.aiMode },
                    set: { controller.setAiMode($0) }
                )) {
                    ForEach(AiCopilotMode.allCases) { m in
                        Text(m.label).tag(m)
                    }
                }
                .pickerStyle(.segmented)
            }
            if !controller.pendingAiApprovals.isEmpty {
                Section("Pending Approvals (\(controller.pendingAiApprovals.count))") {
                    ForEach(controller.pendingAiApprovals) { p in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(p.tool).font(.caption.monospaced().bold())
                            Text(p.summary).font(.caption2).foregroundColor(DBTheme.textSecondary)
                            HStack {
                                Button("Approve") {
                                    controller.decideAiApproval(requestId: p.id, approved: true)
                                }
                                .buttonStyle(.borderedProminent).tint(DBTheme.emerald)
                                Button("Deny", role: .destructive) {
                                    controller.decideAiApproval(requestId: p.id, approved: false)
                                }
                                .buttonStyle(.bordered)
                            }
                        }
                    }
                }
            }
            Section("Tool Call Log") {
                if controller.aiEntries.isEmpty {
                    Text("No MCP tool calls yet. Connect ChatGPT, Claude, Gemini, or Antigravity to your MCP URL while this viewer stays open.")
                        .font(.caption).foregroundColor(DBTheme.textSecondary)
                } else {
                    ForEach(controller.aiEntries) { e in
                        VStack(alignment: .leading, spacing: 2) {
                            HStack {
                                Text(e.tool).font(.caption.monospaced().bold())
                                Spacer()
                                Text(e.status).font(.caption2).foregroundColor(e.status == "done" ? DBTheme.emerald : DBTheme.textSecondary)
                            }
                            Text(e.summary).font(.caption2).foregroundColor(DBTheme.textSecondary)
                            if let prev = e.preview {
                                Text(prev).font(.caption2.monospaced()).foregroundColor(DBTheme.accent)
                            }
                        }
                    }
                }
            }
        }
    }

    private func runTerminal() {
        let cmd = terminalCommand
        terminalCommand = ""
        controller.execTerminal(command: cmd)
    }
}

public struct ActivityView: UIViewControllerRepresentable {
    public let items: [Any]

    public func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: items, applicationActivities: nil)
    }

    public func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}

private extension Color {
    init(hex: String) {
        var clean = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        if clean.hasPrefix("#") { clean.removeFirst() }
        var val: UInt64 = 0
        Scanner(string: clean).scanHexInt64(&val)
        self.init(
            red: Double((val >> 16) & 0xff) / 255,
            green: Double((val >> 8) & 0xff) / 255,
            blue: Double(val & 0xff) / 255
        )
    }
}
