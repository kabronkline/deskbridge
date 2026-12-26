import Foundation
import UIKit
import UserNotifications
import WebKit

public enum GuestSessionPhase: Equatable {
    case idle
    case connecting
    case consent
    case active
    case paused
    case ended(String)
}

@MainActor
public final class GuestSessionController: ObservableObject {
    @Published public var phase: GuestSessionPhase = .idle
    @Published public var activeCode = ""
    @Published public var formattedCode = ""
    @Published public var technician: TechnicianProfile?
    @Published public var e2eeVerified: E2eeVerifiedState?
    @Published public var e2eeConfirmed = false
    @Published public var e2eeMismatch: String?
    @Published public var permissions = SessionPermissions.iosDefault
    @Published public var isBroadcastActive = false
    @Published public var isRecordingByTech = false
    @Published public var errorMessage: String?
    @Published public var activityLog: [String] = []
    @Published public var chatMessages: [ChatMessage] = []
    @Published public var latestInstruction: String?
    @Published public var guidedPointerNorm: CGPoint?
    @Published public var annotations: [AnnotationStroke] = []
    @Published public var sharedFiles: [URL] = []

    // Optional In-App Guided Web Co-Browser state
    @Published public var webURLString = "https://support.kabronkline.com"
    public weak var guidedWebView: WKWebView?

    public let pipController = PipGuidanceController()
    private let ipcServer = BroadcastIPCServer()
    private let keepalive = BackgroundKeepalive()
    private let fileService = iOSFileService()
    private let api = DeskBridgeAPI()
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    private var settings: AppSettings
    private var serverURL = AppSettings.defaultServerURL
    private var currentPsk: String?
    private var wsTask: URLSessionWebSocketTask?
    private var urlSession: URLSession?
    private var e2ee: E2eePeerSession?
    private var epoch: Int64 = E2eePeerSession.generateInitialEpoch()
    private var seenPeerHellos = Set<String>()
    private var relaySeq: Int64 = 0
    private var pingTimer: Timer?
    private var lastRxAt = Date()
    private var shouldStayConnected = false
    private var reconnectTask: Task<Void, Never>?
    private var sentIOSGuidanceNotice = false
    private var lastBroadcastJPEG: Data?
    private var lastNativeSize: CGSize = .zero

    public init(settings: AppSettings) {
        self.settings = settings
        refreshSharedFiles()
        wireIPC()
    }

    private func wireIPC() {
        ipcServer.onBroadcastStateChange = { [weak self] active in
            Task { @MainActor in
                guard let self else { return }
                self.isBroadcastActive = active
                self.appendLog(active ? "Screen Share (ReplayKit) started" : "Screen Share stopped")
                self.refreshPiP()
            }
        }
        ipcServer.onFrame = { [weak self] frame in
            Task { @MainActor in
                self?.handleCapturedBroadcastFrame(frame)
            }
        }
    }

    public func joinSession(rawInput: String) async {
        let parsed = CodeUtils.parseJoinInput(rawInput)
        guard CodeUtils.isValidSessionCode(parsed.code) else {
            errorMessage = "Enter a valid 6-digit support code."
            return
        }
        errorMessage = nil
        let targetServer = parsed.serverOverride ?? settings.normalizedServerURL
        self.serverURL = targetServer
        self.activeCode = parsed.code
        self.formattedCode = parsed.formatted
        self.currentPsk = parsed.psk
        self.phase = .connecting
        self.sentIOSGuidanceNotice = false
        self.chatMessages.removeAll()
        self.annotations.removeAll()
        self.guidedPointerNorm = nil
        self.latestInstruction = nil

        // Pre-verify session exists
        do {
            let check = try await api.checkPublicSession(baseURL: targetServer, code: parsed.code)
            guard check.exists else {
                phase = .idle
                errorMessage = check.error ?? "Support code \(parsed.formatted) not found or expired."
                return
            }
            if let name = check.technicianName {
                technician = TechnicianProfile(email: "", name: name, picture: check.technicianPicture)
            }
        } catch {
            // Proceed to WS so offline/transient errors surface clearly
        }

        shouldStayConnected = true
        startTimers()
        openSocket()
    }

    public func signGuestEula() async {
        let key = KeychainStore.getOrCreateLegalSigningKey()
        let deviceId = KeychainStore.getOrCreateGuestDeviceId()
        let stmt = LegalConsentStatement(
            consentType: "guest_eula",
            actorRole: "guest",
            actorEmail: nil,
            deviceId: deviceId,
            sessionCode: nil
        )
        if let sub = try? LegalConsent.signConsentStatement(privateKey: key, statement: stmt) {
            settings.guestLegalAcceptedVersion = LegalConsent.documentVersion
            let _ = try? await api.submitSignedConsent(baseURL: settings.normalizedServerURL, token: nil, submission: sub)
        }
    }

    public func acceptConsent(permissions: SessionPermissions) {
        self.permissions = permissions
        self.phase = .active
        appendLog("Remote support approved")

        requestNotificationPermissionIfNeeded()

        do {
            try ipcServer.start()
        } catch {
            appendLog("IPC server warning: \(error.localizedDescription)")
        }
        keepalive.start()

        sendEncrypted(.consentResponse(accepted: true, permissions: permissions, reason: nil))
        sendRaw(.lifecycleStatus(status: "active"))
        sendEncrypted(.transportMode(mode: "relay"))
        let displays = [buildCurrentDisplayInfo()]
        sendEncrypted(.displayList(displays: displays, activeDisplayId: displays[0].id))

        // Send a crisp status frame immediately so Technician doesn't see a blank black screen
        sendPlaceholderStatusFrame()
        refreshPiP()

        // Record session_consent proof asynchronously
        let code = activeCode
        let targetServer = serverURL
        Task {
            let key = KeychainStore.getOrCreateLegalSigningKey()
            let deviceId = KeychainStore.getOrCreateGuestDeviceId()
            let stmt = LegalConsentStatement(
                consentType: "session_consent",
                actorRole: "guest",
                actorEmail: nil,
                deviceId: deviceId,
                sessionCode: code
            )
            if let sub = try? LegalConsent.signConsentStatement(privateKey: key, statement: stmt) {
                let _ = try? await DeskBridgeAPI().submitSignedConsent(baseURL: targetServer, token: nil, submission: sub)
            }
        }
    }

    public func declineConsent() {
        sendEncrypted(.consentResponse(accepted: false, permissions: SessionPermissions.iosDefault, reason: "Guest declined the support request."))
        disconnect(reason: "Guest declined the support request.", notifyPeer: true)
    }

    public func togglePause() {
        guard phase == .active || phase == .paused else { return }
        let nextPaused = (phase == .active)
        phase = nextPaused ? .paused : .active
        sendEncrypted(.sessionPause(paused: nextPaused))
        sendRaw(.lifecycleStatus(status: nextPaused ? "paused" : "active"))
        appendLog(nextPaused ? "Session paused" : "Session resumed")
        if nextPaused {
            pipController.stopPiP()
        }
        refreshPiP()
    }

    public func updatePermissions(_ next: SessionPermissions) {
        self.permissions = next
        sendEncrypted(.permissionsUpdate(permissions: next))
    }

    public func sendChat(_ text: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        let msg = ChatMessage(sender: "guest", senderName: UIDevice.current.name, text: clean)
        chatMessages.append(msg)
        sendEncrypted(.chatMessage(message: msg))
    }

    public func disconnect(reason: String = "Disconnected by Guest", notifyPeer: Bool = true) {
        shouldStayConnected = false
        reconnectTask?.cancel()
        reconnectTask = nil
        stopTimers()
        if notifyPeer {
            sendRaw(.sessionEnd(reason: reason))
        }
        closeSocket()
        ipcServer.stop()
        keepalive.stop()
        pipController.stopPiP()
        isBroadcastActive = false
        isRecordingByTech = false
        e2eeConfirmed = false
        e2eeVerified = nil
        lastBroadcastJPEG = nil
        guidedPointerNorm = nil
        annotations.removeAll()
        phase = .idle
        activeCode = ""
        formattedCode = ""
    }

    public func refreshSharedFiles() {
        sharedFiles = fileService.listLocalFiles()
    }

    public func copyFileToSharedFolder(url: URL) {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        let dest = fileService.rootURL.appendingPathComponent(url.lastPathComponent)
        try? FileManager.default.removeItem(at: dest)
        try? FileManager.default.copyItem(at: url, to: dest)
        refreshSharedFiles()
    }

    public func sendPiPGuideFrameNow() {
        refreshPiP()
    }

    // MARK: - Networking

    private func openSocket() {
        guard shouldStayConnected else { return }
        closeSocket()

        let wsOrigin = CodeUtils.toWebSocketOrigin(serverURL)
        let ver = LegalConsent.appVersionString()
        guard let url = URL(string: "\(wsOrigin)/ws/session/\(activeCode)?role=guest&platform=darwin&appVersion=\(ver)") else {
            phase = .ended("Invalid WebSocket URL")
            return
        }

        let session = URLSession(configuration: .default)
        self.urlSession = session
        let task = session.webSocketTask(with: url)
        self.wsTask = task
        task.resume()

        epoch += 1
        seenPeerHellos.removeAll()
        let engine = E2eePeerSession(code: activeCode, role: "guest", psk: currentPsk, epoch: epoch)
        self.e2ee = engine
        lastRxAt = Date()
        sendRaw(.e2eeHello(engine.createHello()))
        appendLog("Connecting to session \(formattedCode)...")
        receiveLoop(for: task)
    }

    private func closeSocket() {
        wsTask?.cancel(with: .normalClosure, reason: nil)
        wsTask = nil
        urlSession?.invalidateAndCancel()
        urlSession = nil
    }

    private func startTimers() {
        stopTimers()
        pingTimer = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.shouldStayConnected else { return }
                if Date().timeIntervalSince(self.lastRxAt) > 45 {
                    self.scheduleReconnect()
                    return
                }
                self.wsTask?.send(.string("ping")) { _ in }
            }
        }
    }

    private func stopTimers() {
        pingTimer?.invalidate()
        pingTimer = nil
    }

    private func scheduleReconnect() {
        guard shouldStayConnected else { return }
        closeSocket()
        appendLog("Connection interrupted — reconnecting...")
        reconnectTask?.cancel()
        reconnectTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            if !Task.isCancelled && self.shouldStayConnected {
                self.openSocket()
            }
        }
    }

    private func receiveLoop(for task: URLSessionWebSocketTask) {
        task.receive { [weak self] result in
            Task { @MainActor in
                guard let self, self.wsTask === task else { return }
                switch result {
                case .success(let message):
                    self.lastRxAt = Date()
                    if case .string(let text) = message {
                        self.handleIncomingText(text)
                    }
                    self.receiveLoop(for: task)
                case .failure:
                    let closeCode = task.closeCode.rawValue
                    if closeCode == 1000 || closeCode == 4001 || closeCode == 4004 {
                        self.disconnect(reason: "Session ended or expired.", notifyPeer: false)
                        self.errorMessage = "Support session ended or expired."
                    } else {
                        self.scheduleReconnect()
                    }
                }
            }
        }
    }

    private func handleIncomingText(_ text: String) {
        if text == "pong" { return }
        guard let data = text.data(using: .utf8),
              let outer = try? decoder.decode(WireMessage.self, from: data) else {
            return
        }

        switch outer {
        case .sessionState(let info):
            technician = info.technician
        case .peerLeft(let role, _):
            if role == "technician" {
                e2eeConfirmed = false
                e2eeVerified = nil
                seenPeerHellos.removeAll()
                epoch += 1
                let engine = E2eePeerSession(code: activeCode, role: "guest", psk: currentPsk, epoch: epoch)
                e2ee = engine
                sendRaw(.e2eeHello(engine.createHello()))
                appendLog("Technician disconnected — waiting to reconnect")
            }
        case .sessionEnd(let reason):
            let msg = reason ?? "Ended by Technician"
            disconnect(reason: msg, notifyPeer: false)
            errorMessage = msg
        case .error(_, let msg):
            errorMessage = msg
        case .e2eeHello(let peerHello):
            guard peerHello.role == "technician", let engine = e2ee else { return }
            let ctTag = peerHello.pqCiphertext.map { String($0.prefix(24)) } ?? ""
            let key = "\(peerHello.epoch):\(peerHello.nonce):\(peerHello.publicKey):\(peerHello.hasPsk):\(peerHello.pqTargetEpoch ?? 0):\(ctTag)"
            guard seenPeerHellos.insert(key).inserted else { return }
            do {
                let verified = engine.isReady
                    ? try engine.rekeyForPeerHello(peerHello)
                    : try engine.completeHandshake(peerHello)
                e2eeVerified = verified
                e2eeMismatch = nil
                errorMessage = nil
                sendEncrypted(.e2eeReady(role: "guest", ts: Int64(Date().timeIntervalSince1970 * 1000)))
                sendEncrypted(.guestHello(guestInfo: buildGuestInfo()))
            } catch let err as E2eeError {
                if err.code == .awaitingKem {
                    // Preliminary Technician hello before Technician encapsulates our ML-KEM-1024 key.
                    return
                } else if err.code == .pskMismatch {
                    e2eeMismatch = err.message
                } else {
                    errorMessage = err.message
                }
            } catch {
                errorMessage = error.localizedDescription
            }
        case .e2eeFrame(let frame):
            guard let engine = e2ee, engine.isReady,
                  frame.epoch == engine.currentPeerEpoch,
                  frame.peerEpoch == engine.epoch else {
                return
            }
            do {
                let inner = try engine.decrypt(frame)
                handleDecrypted(inner)
            } catch let err as E2eeError {
                if err.code != .replayDetected {
                    errorMessage = err.message
                }
            } catch {
                errorMessage = error.localizedDescription
            }
        default:
            break
        }
    }

    private func handleDecrypted(_ msg: WireMessage) {
        switch msg {
        case .e2eeReady:
            e2eeConfirmed = true
            e2eeMismatch = nil
            appendLog("End-to-end encryption verified")
            if phase == .connecting {
                phase = .consent
            } else if phase == .active {
                sendEncrypted(.transportMode(mode: "relay"))
                let displays = [buildCurrentDisplayInfo()]
                sendEncrypted(.displayList(displays: displays, activeDisplayId: displays[0].id))
                sendPlaceholderStatusFrame()
            }

        case .sessionPause(let paused):
            phase = paused ? .paused : .active
            appendLog(paused ? "Paused by Technician" : "Resumed by Technician")
            refreshPiP()

        case .recordingState(let rec):
            isRecordingByTech = rec
            appendLog(rec ? "Technician started recording" : "Technician stopped recording")

        case .relayQuality(let preset, _, _, _):
            BroadcastSharedConfig.sharedDefaults?.set(preset, forKey: BroadcastSharedConfig.DefaultsKey.qualityPreset)
            DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.qualityChanged)

        case .mouseMove(let x, let y, _):
            guard phase == .active else { return }
            guidedPointerNorm = CGPoint(x: x, y: y)
            refreshPiP()

        case .mouseDown(let x, let y, _, _, _):
            guard phase == .active else { return }
            guidedPointerNorm = CGPoint(x: x, y: y)
            refreshPiP()

            if !sentIOSGuidanceNotice {
                sentIOSGuidanceNotice = true
                sendEncrypted(.actionNotice(
                    action: "mouse_down",
                    ok: true,
                    message: "iOS Screen View & Visual Guidance mode: your clicks appear as live 'TAP HERE' markers on the Guest's screen & PiP guide (Apple blocks system-wide touch injection)."
                ))
            }

            // If Guest has the optional In-App Guided Web tab open, forward click to WKWebView
            if let web = guidedWebView, UIApplication.shared.applicationState == .active {
                let js = """
                (function(){
                  var el = document.elementFromPoint(window.innerWidth * \(x), window.innerHeight * \(y));
                  if (el) { el.focus(); el.click(); }
                })();
                """
                web.evaluateJavaScript(js, completionHandler: nil)
            }

        case .mouseWheel(_, _, let dx, let dy, _):
            guard phase == .active else { return }
            if let web = guidedWebView, UIApplication.shared.applicationState == .active {
                let js = "window.scrollBy(\(dx), \(dy));"
                web.evaluateJavaScript(js, completionHandler: nil)
            }

        case .keyType(let text):
            guard phase == .active, let web = guidedWebView, UIApplication.shared.applicationState == .active else { return }
            if let jsonData = try? JSONEncoder().encode([text]),
               let jsonStr = String(data: jsonData, encoding: .utf8) {
                let js = """
                (function(){
                  var txt = (\(jsonStr))[0];
                  var el = document.activeElement;
                  if (el && ('value' in el)) {
                    el.value += txt;
                    el.dispatchEvent(new Event('input', { bubbles: true }));
                  }
                })();
                """
                web.evaluateJavaScript(js, completionHandler: nil)
            }

        case .annotateLaser(let x, let y, let active, _):
            guard phase == .active, permissions.annotations else { return }
            guidedPointerNorm = active ? CGPoint(x: x, y: y) : nil
            refreshPiP()

        case .annotateStroke(let stroke):
            guard phase == .active, permissions.annotations else { return }
            annotations.append(stroke)
            refreshPiP()

        case .annotateClear:
            annotations.removeAll()
            guidedPointerNorm = nil
            refreshPiP()

        case .chatMessage(let message):
            chatMessages.append(message)
            if message.sender == "technician" {
                latestInstruction = message.text
                refreshPiP()
                postBackgroundNotification(title: "Technician Guide", body: message.text)
            }

        case .clipboardSync(let text):
            guard phase == .active, permissions.clipboard else { return }
            UIPasteboard.general.string = text
            appendLog("Clipboard updated from Technician")

        case .clipboardRequest:
            guard phase == .active, permissions.clipboard else { return }
            sendEncrypted(.clipboardSync(text: UIPasteboard.general.string ?? ""))

        case .sysinfoReq(let reqId):
            guard phase == .active else { return }
            let tel = iOSSystemDiagnostics.collect(broadcastActive: isBroadcastActive)
            sendEncrypted(.sysinfoRes(requestId: reqId, telemetry: tel))

        case .fsListReq(let reqId, let path):
            guard phase == .active, permissions.fileTransfer else { return }
            let res = fileService.listDirectory(path: path)
            sendEncrypted(.fsListRes(requestId: reqId, result: res))

        case .fsMkdirReq(let reqId, let path):
            guard phase == .active, permissions.fileTransfer else { return }
            let res = fileService.makeDirectory(path: path)
            sendEncrypted(.fsMkdirRes(requestId: reqId, ok: res.ok, error: res.error))
            refreshSharedFiles()

        case .fileOffer(let tid, let direction, let fileName, _, _, _, let targetDir, let totalChunks):
            guard phase == .active, permissions.fileTransfer, direction == "to_guest" else { return }
            let _ = fileService.startUpload(transferId: tid, fileName: fileName, targetDir: targetDir, totalChunks: totalChunks)

        case .fileChunk(let tid, let index, let dataB64):
            guard phase == .active, permissions.fileTransfer else { return }
            if let err = fileService.appendUploadChunk(transferId: tid, index: index, dataBase64: dataB64) {
                sendEncrypted(.fileComplete(transferId: tid, savedPath: nil, error: err))
            }

        case .fileComplete(let tid, _, _):
            guard phase == .active, permissions.fileTransfer else { return }
            let done = fileService.finishUpload(transferId: tid)
            refreshSharedFiles()
            sendEncrypted(.fileComplete(transferId: tid, savedPath: done.savedPath, error: done.error))
            if done.savedPath != nil {
                appendLog("Received file in DeskBridge Shared folder")
            }

        case .fileDownloadReq(let tid, let remotePath, _, _):
            guard phase == .active, permissions.fileTransfer else { return }
            guard let file = fileService.readFileForDownload(remotePath: remotePath) else {
                sendEncrypted(.fileComplete(transferId: tid, savedPath: nil, error: "File not found in DeskBridge Shared folder"))
                return
            }
            let chunkSize = 36 * 1024
            let totalChunks = max(1, (file.data.count + chunkSize - 1) / chunkSize)
            sendEncrypted(.fileOffer(
                transferId: tid,
                direction: "to_tech",
                fileName: file.fileName,
                totalSize: Int64(file.data.count),
                fullSize: nil,
                offset: nil,
                targetDir: nil,
                totalChunks: Int64(totalChunks)
            ))
            var offset = 0
            var idx = 0
            while offset < file.data.count {
                let end = min(file.data.count, offset + chunkSize)
                let slice = file.data.subdata(in: offset..<end)
                sendEncrypted(.fileChunk(transferId: tid, index: Int64(idx), data: slice.base64EncodedString()))
                offset = end
                idx += 1
            }
            sendEncrypted(.fileComplete(transferId: tid, savedPath: nil, error: nil))

        case .specialAction(let action):
            if action == "refresh_screen" {
                if let last = lastBroadcastJPEG, phase == .active, permissions.viewScreen {
                    relaySeq += 1
                    sendEncrypted(.relayFrame(
                        displayId: "ios-main",
                        width: Int(lastNativeSize.width),
                        height: Int(lastNativeSize.height),
                        nativeWidth: Int(lastNativeSize.width),
                        nativeHeight: Int(lastNativeSize.height),
                        hdr: nil,
                        mime: "image/jpeg",
                        data: last.base64EncodedString(),
                        tiles: nil,
                        seq: relaySeq,
                        ts: Int64(Date().timeIntervalSince1970 * 1000)
                    ))
                } else {
                    sendPlaceholderStatusFrame()
                }
            } else {
                sendEncrypted(.actionNotice(
                    action: action,
                    ok: false,
                    message: "Action '\(action)' is not available on iOS/iPadOS devices."
                ))
            }

        default:
            break
        }
    }

    private func handleCapturedBroadcastFrame(_ frame: ReceivedBroadcastFrame) {
        guard phase == .active, permissions.viewScreen, e2eeConfirmed else { return }
        lastBroadcastJPEG = frame.jpegData

        let newNative = CGSize(width: frame.nativeWidth, height: frame.nativeHeight)
        if newNative != lastNativeSize && frame.nativeWidth > 0 && frame.nativeHeight > 0 {
            lastNativeSize = newNative
            let display = DisplayInfo(
                id: "ios-main",
                sourceId: "ios-main",
                name: UIDevice.current.name,
                width: frame.nativeWidth,
                height: frame.nativeHeight,
                scaleFactor: Double(UIScreen.main.scale),
                isPrimary: true
            )
            sendEncrypted(.displayList(displays: [display], activeDisplayId: display.id))
        }

        relaySeq += 1
        sendEncrypted(.relayFrame(
            displayId: "ios-main",
            width: frame.width,
            height: frame.height,
            nativeWidth: frame.nativeWidth,
            nativeHeight: frame.nativeHeight,
            hdr: nil,
            mime: "image/jpeg",
            data: frame.jpegData.base64EncodedString(),
            tiles: nil,
            seq: relaySeq,
            ts: Int64(Date().timeIntervalSince1970 * 1000)
        ))

        refreshPiP()
    }

    private func sendPlaceholderStatusFrame() {
        guard phase == .active, permissions.viewScreen else { return }
        let size = CGSize(width: 540, height: 960)
        let renderer = UIGraphicsImageRenderer(size: size)
        let img = renderer.image { ctx in
            UIColor(red: 0.008, green: 0.024, blue: 0.090, alpha: 1).setFill()
            ctx.fill(CGRect(origin: .zero, size: size))

            let title = "DeskBridge Connected"
            let body = "Waiting for Guest to tap\n\"Start Screen Share (All Apps)\"\non \(UIDevice.current.name).\n\nScreen viewing works across\niOS Settings, Home Screen & apps."
            let para = NSMutableParagraphStyle()
            para.alignment = .center
            (title as NSString).draw(
                in: CGRect(x: 40, y: 360, width: size.width - 80, height: 50),
                withAttributes: [
                    .font: UIFont.systemFont(ofSize: 32, weight: .bold),
                    .foregroundColor: UIColor(red: 0.22, green: 0.74, blue: 0.97, alpha: 1),
                    .paragraphStyle: para,
                ]
            )
            (body as NSString).draw(
                in: CGRect(x: 48, y: 424, width: size.width - 96, height: 260),
                withAttributes: [
                    .font: UIFont.systemFont(ofSize: 22, weight: .medium),
                    .foregroundColor: UIColor(white: 0.88, alpha: 1),
                    .paragraphStyle: para,
                ]
            )
        }
        guard let jpeg = img.jpegData(compressionQuality: 0.65) else { return }
        relaySeq += 1
        lastNativeSize = size
        sendEncrypted(.relayFrame(
            displayId: "ios-main",
            width: Int(size.width),
            height: Int(size.height),
            nativeWidth: Int(size.width),
            nativeHeight: Int(size.height),
            hdr: nil,
            mime: "image/jpeg",
            data: jpeg.base64EncodedString(),
            tiles: nil,
            seq: relaySeq,
            ts: Int64(Date().timeIntervalSince1970 * 1000)
        ))
    }

    private func refreshPiP() {
        pipController.renderGuidanceFrame(
            screenJPEG: lastBroadcastJPEG,
            pointerNorm: guidedPointerNorm,
            annotations: annotations,
            latestInstruction: latestInstruction,
            isPaused: phase == .paused,
            isBroadcasting: isBroadcastActive
        )
    }

    private func buildCurrentDisplayInfo() -> DisplayInfo {
        let bounds = UIScreen.main.nativeBounds
        return DisplayInfo(
            id: "ios-main",
            sourceId: "ios-main",
            name: UIDevice.current.name,
            width: max(1, Int(bounds.width)),
            height: max(1, Int(bounds.height)),
            scaleFactor: Double(UIScreen.main.nativeScale),
            isPrimary: true
        )
    }

    private func buildGuestInfo() -> GuestInfo {
        let dev = UIDevice.current
        let osName = (dev.userInterfaceIdiom == .pad) ? "iPadOS" : "iOS"
        return GuestInfo(
            hostname: dev.name,
            platform: "darwin",
            osVersion: "\(osName) \(dev.systemVersion)",
            arch: "arm64",
            username: dev.name,
            appVersion: LegalConsent.appVersionString(),
            deviceId: KeychainStore.getOrCreateGuestDeviceId(),
            displays: [buildCurrentDisplayInfo()],
            capabilities: ["relay", "clipboard", "files", "sysinfo", "annotations", "ios_guided_support"],
            permissionsGranted: OsPermissionsGranted(screenRecording: true, accessibility: false)
        )
    }

    private func sendRaw(_ msg: WireMessage) {
        guard let wsTask, let data = try? encoder.encode(msg),
              let json = String(data: data, encoding: .utf8) else { return }
        wsTask.send(.string(json)) { _ in }
    }

    private func sendEncrypted(_ msg: WireMessage) {
        guard let wsTask, let engine = e2ee, engine.isReady,
              let frame = try? engine.encrypt(msg),
              let data = try? encoder.encode(WireMessage.e2eeFrame(frame)),
              let json = String(data: data, encoding: .utf8) else { return }
        wsTask.send(.string(json)) { _ in }
    }

    private func requestNotificationPermissionIfNeeded() {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    private func postBackgroundNotification(title: String, body: String) {
        guard UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        let req = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(req)
    }

    private func appendLog(_ line: String) {
        let fmt = DateFormatter()
        fmt.dateFormat = "HH:mm:ss"
        activityLog.append("[\(fmt.string(from: Date()))] \(line)")
        if activityLog.count > 80 {
            activityLog.removeFirst(activityLog.count - 80)
        }
    }
}
