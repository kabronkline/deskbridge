import ReplayKit
import SwiftUI
import UniformTypeIdentifiers
import WebKit

public struct GuestRootView: View {
    @ObservedObject var controller: GuestSessionController
    @ObservedObject var settings: AppSettings

    public var body: some View {
        Group {
            switch controller.phase {
            case .idle, .connecting, .ended:
                GuestJoinView(controller: controller, settings: settings)
            case .consent:
                GuestConsentView(controller: controller)
            case .active, .paused:
                GuestActiveSessionView(controller: controller, settings: settings)
            }
        }
    }
}

public struct GuestJoinView: View {
    @ObservedObject var controller: GuestSessionController
    @ObservedObject var settings: AppSettings

    @State private var codeInput = ""
    @State private var showQRScanner = false
    @State private var showEulaSheet = false

    public var body: some View {
        ScrollView {
            VStack(spacing: 22) {
                Spacer(minLength: 20)

                DBLogoBadge(size: 68)
                    .shadow(color: DBTheme.emerald.opacity(0.35), radius: 18, y: 8)

                VStack(spacing: 8) {
                    Text("Get Remote Support")
                        .font(.title.bold())
                        .foregroundColor(.white)
                    Text("Share your iPhone or iPad screen securely with a Technician and receive live visual guidance right over your apps.")
                        .font(.subheadline)
                        .foregroundColor(DBTheme.textSecondary)
                        .multilineTextAlignment(.center)
                }

                if let err = controller.errorMessage {
                    Text(err)
                        .font(.caption)
                        .foregroundColor(.white)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(DBTheme.danger.opacity(0.2))
                        .clipShape(RoundedRectangle(cornerRadius: 12))
                }

                DBCard {
                    VStack(spacing: 14) {
                        Text("Enter 6-Digit Support Code")
                            .font(.caption.weight(.bold))
                            .foregroundColor(DBTheme.textSecondary)
                            .textCase(.uppercase)

                        TextField("000-000", text: $codeInput)
                            .keyboardType(.numberPad)
                            .multilineTextAlignment(.center)
                            .font(.system(size: 30, weight: .bold, design: .monospaced))
                            .foregroundColor(.white)
                            .padding(.vertical, 12)
                            .background(DBTheme.background)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                            .onChange(of: codeInput) { next in
                                if next.contains("://") {
                                    let parsed = CodeUtils.parseJoinInput(next)
                                    if CodeUtils.isValidSessionCode(parsed.code) {
                                        startJoin(next)
                                    }
                                } else {
                                    codeInput = CodeUtils.formatSessionCode(next)
                                }
                            }

                        Button {
                            startJoin(codeInput)
                        } label: {
                            HStack {
                                if controller.phase == .connecting {
                                    ProgressView().tint(.black)
                                }
                                Text("Connect to Support")
                                    .fontWeight(.semibold)
                            }
                            .foregroundColor(.black)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 14)
                            .background(DBTheme.emerald)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .disabled(!CodeUtils.isValidSessionCode(codeInput) || controller.phase == .connecting)

                        HStack(spacing: 10) {
                            Button {
                                if let pasted = UIPasteboard.general.string {
                                    let parsed = CodeUtils.parseJoinInput(pasted)
                                    if CodeUtils.isValidSessionCode(parsed.code) {
                                        codeInput = parsed.formatted
                                        startJoin(pasted)
                                    } else {
                                        controller.errorMessage = "Clipboard does not contain a valid DeskBridge code or link."
                                    }
                                }
                            } label: {
                                Label("Paste Invite", systemImage: "doc.on.clipboard")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.bordered)

                            Button {
                                showQRScanner = true
                            } label: {
                                Label("Scan QR", systemImage: "qrcode.viewfinder")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                }

                DBCard {
                    VStack(alignment: .leading, spacing: 8) {
                        Label("How iOS Screen Sharing Works", systemImage: "info.circle.fill")
                            .font(.subheadline.bold())
                            .foregroundColor(DBTheme.accent)
                        Text("Apple protects iPhone & iPad apps from third-party remote taps. During a session, your Technician can **view your entire screen** (via ReplayKit) and **point, draw, and send step-by-step guides** in a floating Picture-in-Picture window over Settings and any app.")
                            .font(.caption)
                            .foregroundColor(DBTheme.textSecondary)
                    }
                }

                Spacer()
            }
            .padding(24)
            .frame(maxWidth: 480)
            .frame(maxWidth: .infinity)
        }
        .background(DBTheme.background.ignoresSafeArea())
        .sheet(isPresented: $showQRScanner) {
            QRScannerSheet { scanned in
                startJoin(scanned)
            }
        }
        .sheet(isPresented: $showEulaSheet) {
            LegalConsentSheet(
                title: "Guest Terms & Privacy",
                subtitle: "Accept once before joining a remote support session. Zero-knowledge E2EE keeps all screen content private.",
                isBusy: false,
                onAccept: {
                    showEulaSheet = false
                    Task {
                        await controller.signGuestEula()
                        await controller.joinSession(rawInput: codeInput)
                    }
                },
                onCancel: {
                    showEulaSheet = false
                }
            )
        }
    }

    private func startJoin(_ input: String) {
        codeInput = input
        if !settings.hasAcceptedCurrentGuestLegal {
            showEulaSheet = true
            return
        }
        Task { await controller.joinSession(rawInput: input) }
    }
}

public struct GuestConsentView: View {
    @ObservedObject var controller: GuestSessionController
    @State private var perms = SessionPermissions.iosDefault

    public var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                if let mismatch = controller.e2eeMismatch {
                    DBCard {
                        VStack(spacing: 8) {
                            Label("Security Key Mismatch", systemImage: "exclamationmark.shield.fill")
                                .foregroundColor(DBTheme.amber)
                                .font(.headline)
                            Text(mismatch)
                                .font(.caption)
                                .foregroundColor(DBTheme.textSecondary)
                        }
                    }
                }

                DBCard {
                    VStack(spacing: 12) {
                        Image(systemName: "person.badge.shield.checkmark.fill")
                            .font(.system(size: 40))
                            .foregroundColor(DBTheme.emerald)
                        Text(controller.technician?.name ?? "Support Technician")
                            .font(.title2.bold())
                            .foregroundColor(.white)
                        Text("is requesting to view your screen and guide you on session \(controller.formattedCode).")
                            .font(.subheadline)
                            .foregroundColor(DBTheme.textSecondary)
                            .multilineTextAlignment(.center)

                        if let v = controller.e2eeVerified {
                            VStack(spacing: 4) {
                                Text("Verification Code: \(v.sasCode)")
                                    .font(.caption.monospaced().bold())
                                    .foregroundColor(DBTheme.emerald)
                                Text(v.sasEmojis.joined(separator: "  "))
                                    .font(.title3)
                                Text(v.sasLabels.joined(separator: " · "))
                                    .font(.caption2)
                                    .foregroundColor(DBTheme.textSecondary)
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity)
                            .background(DBTheme.emerald.opacity(0.12))
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                        }
                    }
                }

                DBCard {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Session Permissions")
                            .font(.headline)
                            .foregroundColor(.white)
                        Toggle("View Screen (ReplayKit)", isOn: $perms.viewScreen)
                        Toggle("Visual Guidance & Annotations", isOn: $perms.annotations)
                        Toggle("Clipboard Sync", isOn: $perms.clipboard)
                        Toggle("Shared Files Folder", isOn: $perms.fileTransfer)
                    }
                    .tint(DBTheme.emerald)
                    .foregroundColor(.white)
                }

                HStack(spacing: 12) {
                    Button {
                        controller.declineConsent()
                    } label: {
                        Text("Decline")
                            .fontWeight(.semibold)
                            .foregroundColor(.white)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 14)
                            .background(DBTheme.surface)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                    }

                    Button {
                        controller.acceptConsent(permissions: perms)
                    } label: {
                        Text("Allow Support")
                            .fontWeight(.semibold)
                            .foregroundColor(.black)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 14)
                            .background(DBTheme.emerald)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                    }
                }
            }
            .padding(20)
            .frame(maxWidth: 500)
            .frame(maxWidth: .infinity)
        }
        .background(DBTheme.background.ignoresSafeArea())
    }
}

public struct GuestActiveSessionView: View {
    @ObservedObject var controller: GuestSessionController
    @ObservedObject var settings: AppSettings

    enum GuestTab: String, CaseIterable {
        case controls = "Controls"
        case chat = "Chat"
        case web = "Guided Web"
        case files = "Files & Log"
    }

    @State private var selectedTab: GuestTab = .controls
    @State private var chatDraft = ""
    @State private var showFileImporter = false

    public var body: some View {
        VStack(spacing: 0) {
            // Top Status Header
            VStack(spacing: 10) {
                HStack {
                    Circle()
                        .fill(controller.phase == .paused ? DBTheme.amber : (controller.isBroadcastActive ? DBTheme.emerald : DBTheme.accent))
                        .frame(width: 10, height: 10)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(controller.technician?.name ?? "Technician Connected")
                            .font(.subheadline.bold())
                            .foregroundColor(.white)
                        Text(statusSubtitle)
                            .font(.caption2)
                            .foregroundColor(DBTheme.textSecondary)
                    }
                    Spacer()
                    if controller.isRecordingByTech {
                        Text("REC")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundColor(.white)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 3)
                            .background(DBTheme.danger)
                            .clipShape(Capsule())
                    }
                    Button("Stop") {
                        controller.disconnect()
                    }
                    .font(.caption.weight(.bold))
                    .foregroundColor(.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(DBTheme.danger)
                    .clipShape(Capsule())
                }

                // Prominent ReplayKit Broadcast + PiP buttons
                HStack(spacing: 10) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 12)
                            .fill(controller.isBroadcastActive ? DBTheme.emerald.opacity(0.2) : DBTheme.accent)
                        HStack(spacing: 8) {
                            Image(systemName: controller.isBroadcastActive ? "record.circle.fill" : "rectangle.inset.filled.and.person.filled")
                            Text(controller.isBroadcastActive ? "Sharing Screen (Tap to Manage)" : "Start Screen Share (All Apps)")
                                .font(.caption.weight(.bold))
                        }
                        .foregroundColor(controller.isBroadcastActive ? DBTheme.emerald : .black)

                        BroadcastPickerRepresentable()
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .opacity(0.02)
                    }
                    .frame(height: 44)

                    if controller.pipController.isPiPSupported {
                        Button {
                            if controller.pipController.isPiPActive {
                                controller.pipController.stopPiP()
                            } else {
                                controller.sendPiPGuideFrameNow()
                                controller.pipController.startPiP()
                            }
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: "pip.enter")
                                Text(controller.pipController.isPiPActive ? "PiP On" : "PiP Guide")
                                    .font(.caption.weight(.bold))
                            }
                            .foregroundColor(.white)
                            .padding(.horizontal, 12)
                            .frame(height: 44)
                            .background(DBTheme.surface)
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                    }
                }
            }
            .padding(14)
            .background(DBTheme.card)

            Picker("Tab", selection: $selectedTab) {
                ForEach(GuestTab.allCases, id: \.self) { t in
                    Text(t.rawValue).tag(t)
                }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(DBTheme.background)

            // Hidden tiny inline PiP sample buffer layer host so AVPictureInPictureController stays active
            PipLayerHostView(displayLayer: controller.pipController.displayLayer)
                .frame(width: 1, height: 1)
                .opacity(0.01)

            Group {
                switch selectedTab {
                case .controls: controlsTab
                case .chat: chatTab
                case .web: guidedWebTab
                case .files: filesAndLogTab
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(DBTheme.background.ignoresSafeArea())
        .fileImporter(isPresented: $showFileImporter, allowedContentTypes: [.data, .item]) { result in
            if case .success(let url) = result {
                controller.copyFileToSharedFolder(url: url)
            }
        }
    }

    private var statusSubtitle: String {
        if controller.phase == .paused { return "Paused · Session \(controller.formattedCode)" }
        if controller.isBroadcastActive { return "LIVE · Sharing across all apps · \(controller.formattedCode)" }
        return "Connected · Tap Start Screen Share · \(controller.formattedCode)"
    }

    private var controlsTab: some View {
        ScrollView {
            VStack(spacing: 14) {
                if let inst = controller.latestInstruction {
                    DBCard {
                        VStack(alignment: .leading, spacing: 6) {
                            Label("Latest Technician Guide", systemImage: "hand.point.up.left.fill")
                                .font(.caption.bold())
                                .foregroundColor(DBTheme.accent)
                            Text(inst)
                                .font(.subheadline)
                                .foregroundColor(.white)
                        }
                    }
                }

                DBCard {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Live Permissions")
                            .font(.headline)
                            .foregroundColor(.white)
                        Toggle("View Screen", isOn: Binding(
                            get: { controller.permissions.viewScreen },
                            set: { v in
                                var p = controller.permissions
                                p.viewScreen = v
                                controller.updatePermissions(p)
                            }
                        ))
                        Toggle("Visual Guidance & Pointers", isOn: Binding(
                            get: { controller.permissions.annotations },
                            set: { v in
                                var p = controller.permissions
                                p.annotations = v
                                controller.updatePermissions(p)
                            }
                        ))
                        Toggle("Clipboard Sync", isOn: Binding(
                            get: { controller.permissions.clipboard },
                            set: { v in
                                var p = controller.permissions
                                p.clipboard = v
                                controller.updatePermissions(p)
                            }
                        ))
                        Toggle("Shared Files Folder", isOn: Binding(
                            get: { controller.permissions.fileTransfer },
                            set: { v in
                                var p = controller.permissions
                                p.fileTransfer = v
                                controller.updatePermissions(p)
                            }
                        ))
                    }
                    .tint(DBTheme.emerald)
                    .foregroundColor(.white)
                }

                HStack(spacing: 12) {
                    Button {
                        controller.togglePause()
                    } label: {
                        Label(controller.phase == .paused ? "Resume Sharing" : "Pause Sharing", systemImage: controller.phase == .paused ? "play.fill" : "pause.fill")
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(controller.phase == .paused ? DBTheme.emerald : DBTheme.amber)
                }
            }
            .padding()
        }
    }

    private var chatTab: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(controller.chatMessages) { msg in
                        VStack(alignment: msg.sender == "guest" ? .trailing : .leading, spacing: 2) {
                            Text(msg.senderName).font(.caption2).foregroundColor(DBTheme.textSecondary)
                            Text(msg.text)
                                .font(.subheadline)
                                .foregroundColor(msg.sender == "guest" ? .black : .white)
                                .padding(10)
                                .background(msg.sender == "guest" ? DBTheme.emerald : DBTheme.surface)
                                .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .frame(maxWidth: .infinity, alignment: msg.sender == "guest" ? .trailing : .leading)
                    }
                }
                .padding()
            }
            HStack(spacing: 8) {
                TextField("Reply to Technician...", text: $chatDraft)
                    .padding(10)
                    .background(DBTheme.surface)
                    .foregroundColor(.white)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                    .onSubmit { sendChat() }
                Button("Send") { sendChat() }
                    .buttonStyle(.borderedProminent)
                    .tint(DBTheme.emerald)
            }
            .padding()
            .background(DBTheme.card)
        }
    }

    private func sendChat() {
        let txt = chatDraft
        chatDraft = ""
        controller.sendChat(txt)
    }

    private var guidedWebTab: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                TextField("https://...", text: $controller.webURLString)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .keyboardType(.URL)
                    .padding(8)
                    .background(DBTheme.surface)
                    .foregroundColor(.white)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                Button("Go") {
                    var str = controller.webURLString.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !str.hasPrefix("http") { str = "https://\(str)" }
                    controller.webURLString = str
                    if let u = URL(string: str) {
                        controller.guidedWebView?.load(URLRequest(url: u))
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(DBTheme.accentStrong)
            }
            .padding(10)
            .background(DBTheme.card)

            ZStack {
                GuidedWebViewRepresentable(urlString: controller.webURLString) { webView in
                    controller.guidedWebView = webView
                }

                // Technician live "TAP HERE" marker over the in-app web page
                if let pt = controller.guidedPointerNorm {
                    GeometryReader { geo in
                        ZStack {
                            Circle()
                                .stroke(Color.red, lineWidth: 3)
                                .frame(width: 34, height: 34)
                            Text("TAP HERE")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundColor(.white)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Color.red)
                                .clipShape(Capsule())
                                .offset(y: -28)
                        }
                        .position(x: pt.x * geo.size.width, y: pt.y * geo.size.height)
                    }
                    .allowsHitTesting(false)
                }
            }
        }
    }

    private var filesAndLogTab: some View {
        List {
            Section {
                Button {
                    showFileImporter = true
                } label: {
                    Label("Add File to DeskBridge Shared", systemImage: "plus.doc")
                }
                ForEach(controller.sharedFiles, id: \.path) { url in
                    Text(url.lastPathComponent)
                }
            } header: {
                Text("Shared Files (Files App)")
            }

            Section("Activity Log") {
                ForEach(controller.activityLog.reversed(), id: \.self) { line in
                    Text(line).font(.caption2.monospaced())
                }
            }
        }
    }
}

public struct BroadcastPickerRepresentable: UIViewRepresentable {
    public func makeUIView(context: Context) -> RPSystemBroadcastPickerView {
        let picker = RPSystemBroadcastPickerView(frame: CGRect(x: 0, y: 0, width: 200, height: 44))
        picker.preferredExtension = BroadcastSharedConfig.broadcastExtensionBundleID
        picker.showsMicrophoneButton = false
        for sub in picker.subviews {
            if let btn = sub as? UIButton {
                btn.imageView?.tintColor = .clear
            }
        }
        return picker
    }

    public func updateUIView(_ uiView: RPSystemBroadcastPickerView, context: Context) {}
}

private struct GuidedWebViewRepresentable: UIViewRepresentable {
    let urlString: String
    let onWebViewCreated: (WKWebView) -> Void

    func makeUIView(context: Context) -> WKWebView {
        let web = WKWebView()
        if let url = URL(string: urlString) {
            web.load(URLRequest(url: url))
        }
        DispatchQueue.main.async {
            onWebViewCreated(web)
        }
        return web
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {}
}
