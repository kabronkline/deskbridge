import Foundation
import UIKit

public enum TechSessionPhase: Equatable {
    case idle
    case connecting
    case waitingForGuest
    case pendingConsent
    case active
    case paused
    case ended(String)
}

public struct FileTransferItem: Identifiable, Equatable {
    public let id: String
    public let fileName: String
    public let direction: String // "to_tech" | "to_guest"
    public var progressPct: Int
    public var status: String // "active" | "done" | "error"
    public var detail: String?
    public var localURL: URL?
}

public struct TerminalEntry: Identifiable, Equatable {
    public let id: String
    public let command: String
    public var cwd: String
    public var shell: String?
    public var stdout: String
    public var stderr: String
    public var exitCode: Int
    public var running: Bool
}

private struct IncomingFileBuffer {
    let fileName: String
    let totalChunks: Int
    let totalSize: Int64
    var chunks: [Data?]
    var receivedCount: Int = 0
    var bytesReceived: Int64 = 0
}

@MainActor
public final class TechnicianSessionController: ObservableObject {
    @Published public var phase: TechSessionPhase = .idle
    @Published public var wsConnected = false
    @Published public var e2eeVerified: E2eeVerifiedState?
    @Published public var e2eeConfirmed = false
    @Published public var e2eeMismatch: String?
    @Published public var guestInfo: GuestInfo?
    @Published public var desktopState: DesktopStateSnapshot?
    @Published public var uacActionBusy = false
    @Published public var aiMode: AiCopilotMode = .approveWrites
    @Published public var pendingAiApprovals: [PendingAiApproval] = []
    @Published public var aiEntries: [AiActivityEntry] = []
    @Published public var permissions = SessionPermissions.default
    @Published public var displays: [DisplayInfo] = []
    @Published public var activeDisplayId = ""
    @Published public var qualityPreset = "auto"
    @Published public var inputLocked = false
    @Published public var rttMs: Int?
    @Published public var fps: Int = 0
    @Published public var lastNotice: String?
    @Published public var lastNoticeIsWarning = false
    @Published public var relayRemainingSeconds: Int?
    @Published public var errorMessage: String?

    @Published public var currentFrameImage: UIImage?
    @Published public var frameNativeSize: CGSize = .zero
    @Published public var virtualCursorNorm: CGPoint = CGPoint(x: 0.5, y: 0.5)

    // Side panel state
    @Published public var chatMessages: [ChatMessage] = []
    @Published public var unreadChat = 0
    @Published public var fsPath = ""
    @Published public var fsParent: String?
    @Published public var fsShortcuts: [ShortcutEntry] = []
    @Published public var fsEntries: [FileEntry] = []
    @Published public var fsLoading = false
    @Published public var fsError: String?
    @Published public var transfers: [FileTransferItem] = []
    @Published public var shareableDownloadURL: URL?
    @Published public var telemetry: SystemTelemetry?
    @Published public var telemetryLoading = false
    @Published public var terminalEntries: [TerminalEntry] = []
    @Published public var terminalCwd = ""

    public let code: String
    public let formattedCode: String
    public let note: String?
    public let serverURL: String
    public let token: String
    private var currentPsk: String?

    private let compositor = CanvasCompositor()
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    private var wsTask: URLSessionWebSocketTask?
    private var urlSession: URLSession?
    private var e2ee: E2eePeerSession?
    private let mcpBridge = TechnicianMcpBridge()
    private var epoch: Int64 = E2eePeerSession.generateInitialEpoch()
    private var seenPeerHellos = Set<String>()
    private var incomingFiles: [String: IncomingFileBuffer] = [:]

    private var pingTimer: Timer?
    private var fpsTimer: Timer?
    private var pingSentAt: Date?
    private var lastRxAt = Date()
    private var frameCountWindow = 0
    private var lastKeyframeReqAt = Date.distantPast
    private var consecutiveFailures = 0
    private var shouldStayConnected = false
    private var reconnectTask: Task<Void, Never>?

    public var isIOSGuidedGuest: Bool {
        guestInfo?.isIOSGuidedGuest == true
    }

    public init(code: String, serverURL: String, token: String, psk: String?, note: String?) {
        self.code = CodeUtils.normalizeSessionCode(code)
        self.formattedCode = CodeUtils.formatSessionCode(code)
        self.serverURL = serverURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        self.token = token
        self.currentPsk = E2eePeerSession.isValidSessionPsk(psk) ? psk?.trimmingCharacters(in: .whitespacesAndNewlines) : nil
        self.note = note
    }

    public func connect() {
        guard !shouldStayConnected else { return }
        shouldStayConnected = true
        phase = .connecting
        errorMessage = nil
        startTimers()
        openSocket()
    }

    public func disconnect(endSessionOnServer: Bool) {
        shouldStayConnected = false
        reconnectTask?.cancel()
        reconnectTask = nil
        stopTimers()

        if endSessionOnServer {
            sendRawMessage(.sessionEnd(reason: "Ended by Technician (iOS)"))
            let base = serverURL
            let tok = token
            let c = code
            Task {
                try? await DeskBridgeAPI().endSession(baseURL: base, token: tok, code: c)
            }
        }
        closeSocket()
        compositor.clear()
        currentFrameImage = nil
    }

    public func renegotiateSasOnly() {
        currentPsk = nil
        e2eeMismatch = nil
        e2eeVerified = nil
        e2eeConfirmed = false
        errorMessage = nil
        seenPeerHellos.removeAll()
        epoch += 1
        let engine = E2eePeerSession(code: code, role: "technician", psk: nil, epoch: epoch)
        e2ee = engine
        let hello = engine.createHello()
        sendRawMessage(.e2eeHello(hello))
        lastNotice = "Switching to SAS verification mode..."
    }

    private func openSocket() {
        guard shouldStayConnected else { return }
        closeSocket()

        let wsOrigin = CodeUtils.toWebSocketOrigin(serverURL)
        guard let url = URL(string: "\(wsOrigin)/ws/session/\(code)?role=technician") else {
            phase = .ended("Invalid WebSocket URL")
            return
        }

        var req = URLRequest(url: url)
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")

        let session = URLSession(configuration: .default)
        self.urlSession = session
        let task = session.webSocketTask(with: req)
        self.wsTask = task
        task.resume()

        epoch += 1
        seenPeerHellos.removeAll()
        let engine = E2eePeerSession(code: code, role: "technician", psk: currentPsk, epoch: epoch)
        self.e2ee = engine
        wsConnected = true
        lastRxAt = Date()
        if phase == .connecting {
            phase = .waitingForGuest
        }

        let hello = engine.createHello()
        sendRawMessage(.e2eeHello(hello))
        receiveLoop(for: task)
    }

    private func closeSocket() {
        wsTask?.cancel(with: .normalClosure, reason: nil)
        wsTask = nil
        urlSession?.invalidateAndCancel()
        urlSession = nil
        wsConnected = false
    }

    private func scheduleReconnect(reason: String) {
        guard shouldStayConnected else { return }
        closeSocket()
        consecutiveFailures += 1
        let delay = min(8.0, pow(2.0, Double(min(consecutiveFailures - 1, 3))))
        lastNotice = "Reconnecting in \(Int(delay))s (\(reason))..."
        reconnectTask?.cancel()
        reconnectTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            if !Task.isCancelled && self.shouldStayConnected {
                self.openSocket()
            }
        }
    }

    private func startTimers() {
        stopTimers()
        pingTimer = Timer.scheduledTimer(withTimeInterval: 15, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.shouldStayConnected, self.wsConnected else { return }
                if Date().timeIntervalSince(self.lastRxAt) > 45 {
                    self.scheduleReconnect(reason: "connection timed out")
                    return
                }
                self.pingSentAt = Date()
                self.wsTask?.send(.string("ping")) { _ in }
            }
        }
        fpsTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self else { return }
                self.fps = self.frameCountWindow
                self.frameCountWindow = 0
                if self.phase == .active && self.e2eeConfirmed && !self.compositor.isKeyframeReady,
                   Date().timeIntervalSince(self.lastKeyframeReqAt) >= 2.0 {
                    self.lastKeyframeReqAt = Date()
                    self.sendEncrypted(.specialAction(action: "refresh_screen"))
                }
            }
        }
    }

    private func stopTimers() {
        pingTimer?.invalidate()
        pingTimer = nil
        fpsTimer?.invalidate()
        fpsTimer = nil
    }

    private func receiveLoop(for task: URLSessionWebSocketTask) {
        task.receive { [weak self] result in
            Task { @MainActor in
                guard let self, self.wsTask === task else { return }
                switch result {
                case .success(let message):
                    self.lastRxAt = Date()
                    self.consecutiveFailures = 0
                    if case .string(let text) = message {
                        self.handleIncomingText(text)
                    }
                    self.receiveLoop(for: task)
                case .failure(let err):
                    let closeCode = task.closeCode.rawValue
                    if closeCode == 1000 || closeCode == 4001 || closeCode == 4004 {
                        self.shouldStayConnected = false
                        self.stopTimers()
                        self.closeSocket()
                        let reason = (closeCode == 4001)
                            ? "Replaced by a newer Technician connection."
                            : "Support session ended or expired."
                        self.phase = .ended(reason)
                    } else {
                        self.scheduleReconnect(reason: err.localizedDescription)
                    }
                }
            }
        }
    }

    private func handleIncomingText(_ text: String) {
        if text == "pong" {
            if let sent = pingSentAt {
                pingSentAt = nil
                rttMs = max(1, Int(Date().timeIntervalSince(sent) * 1000))
            }
            return
        }
        guard let data = text.data(using: .utf8),
              let outer = try? decoder.decode(WireMessage.self, from: data) else {
            return
        }

        switch outer {
        case .sessionState(let info):
            if let g = info.guestInfo {
                guestInfo = g
            }
            permissions = info.permissions
            switch info.status {
            case "active": phase = .active
            case "paused": phase = .paused
            case "pending_consent": phase = .pendingConsent
            case "ended":
                shouldStayConnected = false
                phase = .ended("Session ended")
            default:
                if case .ended = phase { break }
                phase = .waitingForGuest
            }
        case .peerJoined(let role, let gInfo, _):
            if role == "guest" {
                if let gInfo { guestInfo = gInfo }
                lastNotice = "Guest joined the session tunnel"
            }
        case .peerLeft(let role, _):
            if role == "guest" {
                e2eeConfirmed = false
                e2eeVerified = nil
                e2eeMismatch = nil
                guestInfo = nil
                seenPeerHellos.removeAll()
                phase = .waitingForGuest
                epoch += 1
                let engine = E2eePeerSession(code: code, role: "technician", psk: currentPsk, epoch: epoch)
                e2ee = engine
                sendRawMessage(.e2eeHello(engine.createHello()))
                lastNotice = "Guest disconnected — waiting to reconnect"
            }
        case .sessionEnd(let reason):
            shouldStayConnected = false
            stopTimers()
            closeSocket()
            phase = .ended(reason ?? "Session ended")
        case .error(_, let message):
            errorMessage = message
        case .relayStatus(_, _, _, let remainingSeconds, let paused, let exhausted, let message):
            relayRemainingSeconds = remainingSeconds
            if exhausted == true || paused == true {
                lastNotice = message ?? "Metered relay credits exhausted — Direct P2P remains free."
                lastNoticeIsWarning = true
            }
        case .mcpRpcReq(let requestId, let tool, let args, _, let approvalTimeoutMs):
            Task { @MainActor [weak self] in
                guard let self else { return }
                await self.mcpBridge.handleRpc(
                    controller: self,
                    requestId: requestId,
                    tool: tool,
                    args: args,
                    approvalTimeoutMs: approvalTimeoutMs
                )
            }
        case .mcpRpcCancel(let requestId, _):
            mcpBridge.cancelApproval(requestId: requestId)
            pendingAiApprovals.removeAll { $0.id == requestId }
        case .e2eeHello(let peerHello):
            guard peerHello.role == "guest", let engine = e2ee else { return }
            let pqTag = peerHello.pqPublicKey.map { String($0.prefix(24)) } ?? ""
            let key = "\(peerHello.epoch):\(peerHello.nonce):\(peerHello.publicKey):\(pqTag):\(peerHello.hasPsk)"
            guard seenPeerHellos.insert(key).inserted else { return }
            do {
                let verified = engine.isReady
                    ? try engine.rekeyForPeerHello(peerHello)
                    : try engine.completeHandshake(peerHello)
                e2eeVerified = verified
                e2eeMismatch = nil
                errorMessage = nil
                if let replyHello = verified.replyHello {
                    sendRawMessage(.e2eeHello(replyHello))
                }
                let ts = Int64(Date().timeIntervalSince1970 * 1000)
                sendEncrypted(.e2eeReady(role: "technician", ts: ts))
            } catch let err as E2eeError {
                if err.code == .pskMismatch {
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
            lastNotice = "End-to-end encryption verified"
            // Request relay transport so desktop & iOS guests stream reliably with zero WebRTC native bloat
            sendEncrypted(.transportMode(mode: "relay"))
        case .guestHello(let info):
            guestInfo = info
            if !info.displays.isEmpty {
                displays = info.displays
                if activeDisplayId.isEmpty {
                    activeDisplayId = info.displays.first(where: \.isPrimary)?.id ?? info.displays[0].id
                }
            }
        case .consentResponse(let accepted, let perms, let reason):
            if accepted {
                sendRawMessage(.relayMode(active: true, transport: "ws"))
                phase = .active
                permissions = perms
                errorMessage = nil
                lastNotice = "Guest approved remote support!"
                sendEncrypted(.transportMode(mode: "relay"))
            } else {
                phase = .waitingForGuest
                errorMessage = reason ?? "Guest declined the support request."
            }
        case .permissionsUpdate(let perms):
            permissions = perms
        case .sessionPause(let paused):
            phase = paused ? .paused : .active
        case .displayList(let list, let activeId):
            displays = list
            activeDisplayId = activeId
        case .relayFrame(_, let width, let height, let natW, let natH, let hdr, let mime, let data, let tiles, _, _):
            frameCountWindow += 1
            let comp = compositor
            let hdrVal = hdr ?? false
            Task.detached(priority: .userInitiated) { [weak self] in
                guard let composited = comp.applyRelayFrame(
                    width: width,
                    height: height,
                    nativeWidth: natW,
                    nativeHeight: natH,
                    hdr: hdrVal,
                    mime: mime,
                    dataBase64: data,
                    tiles: tiles
                ) else { return }
                let uiImage = UIImage(cgImage: composited.image)
                let nativeSize = CGSize(width: composited.nativeWidth, height: composited.nativeHeight)
                await MainActor.run {
                    self?.currentFrameImage = uiImage
                    self?.frameNativeSize = nativeSize
                }
            }
        case .actionNotice(_, let ok, let message):
            lastNotice = message
            lastNoticeIsWarning = !ok
        case .chatMessage(let message):
            chatMessages.append(message)
            if message.sender == "guest" {
                unreadChat += 1
            }
        case .clipboardSync(let text):
            mcpBridge.routeClipboard(text: text)
            UIPasteboard.general.string = text
            lastNotice = "Copied Guest clipboard to your device"
            lastNoticeIsWarning = false
        case .fsListRes(let requestId, let result):
            if mcpBridge.routeFsList(requestId: requestId, result: result) { return }
            fsLoading = false
            fsPath = result.path
            fsParent = result.parentPath
            fsShortcuts = result.shortcuts
            fsEntries = result.entries
            fsError = result.error
        case .fsMkdirRes(_, let ok, let error):
            if ok {
                listDirectory(path: fsPath.isEmpty ? nil : fsPath)
            } else {
                lastNotice = error ?? "Could not create folder"
            }
        case .fileOffer(let tid, let direction, let fileName, let totalSize, let fullSize, _, _, let totalChunks):
            if direction == "to_tech" {
                if mcpBridge.routeFileOffer(transferId: tid, fileName: fileName, totalSize: totalSize, fullSize: fullSize, totalChunks: totalChunks) {
                    return
                }
                let count = max(1, min(50_000, Int(totalChunks)))
                incomingFiles[tid] = IncomingFileBuffer(
                    fileName: fileName,
                    totalChunks: count,
                    totalSize: totalSize,
                    chunks: Array(repeating: nil, count: count)
                )
            }
        case .fileChunk(let tid, let index, let dataB64):
            if mcpBridge.routeFileChunk(transferId: tid, index: index, dataB64: dataB64) { return }
            guard var buf = incomingFiles[tid],
                  index >= 0, Int(index) < buf.chunks.count,
                  buf.chunks[Int(index)] == nil,
                  let chunk = Data(base64Encoded: dataB64.trimmingCharacters(in: .whitespacesAndNewlines), options: .ignoreUnknownCharacters) else {
                return
            }
            buf.chunks[Int(index)] = chunk
            buf.receivedCount += 1
            buf.bytesReceived += Int64(chunk.count)
            incomingFiles[tid] = buf
            let pct = min(99, Int((buf.receivedCount * 100) / max(1, buf.totalChunks)))
            if let idx = transfers.firstIndex(where: { $0.id == tid }) {
                transfers[idx].progressPct = pct
            }
        case .fileComplete(let tid, let savedPath, let error):
            if mcpBridge.routeFileComplete(transferId: tid, savedPath: savedPath, error: error) { return }
            if let buf = incomingFiles.removeValue(forKey: tid) {
                if error == nil && buf.receivedCount == buf.totalChunks {
                    let safeName = URL(fileURLWithPath: buf.fileName).lastPathComponent
                    let target = FileManager.default.temporaryDirectory
                        .appendingPathComponent("\(Int(Date().timeIntervalSince1970))_\(safeName)")
                    var out = Data()
                    out.reserveCapacity(Int(buf.bytesReceived))
                    for part in buf.chunks {
                        if let part { out.append(part) }
                    }
                    do {
                        try out.write(to: target)
                        if let idx = transfers.firstIndex(where: { $0.id == tid }) {
                            transfers[idx].progressPct = 100
                            transfers[idx].status = "done"
                            transfers[idx].detail = target.lastPathComponent
                            transfers[idx].localURL = target
                        }
                        shareableDownloadURL = target
                        lastNotice = "Downloaded \(safeName)"
                    } catch {
                        if let idx = transfers.firstIndex(where: { $0.id == tid }) {
                            transfers[idx].status = "error"
                            transfers[idx].detail = error.localizedDescription
                        }
                    }
                } else if let idx = transfers.firstIndex(where: { $0.id == tid }) {
                    transfers[idx].status = "error"
                    transfers[idx].detail = error ?? "Incomplete transfer"
                }
            } else if let idx = transfers.firstIndex(where: { $0.id == tid }) {
                transfers[idx].progressPct = (error == nil) ? 100 : transfers[idx].progressPct
                transfers[idx].status = (error == nil) ? "done" : "error"
                transfers[idx].detail = error ?? savedPath
            }
        case .sysinfoRes(let reqId, let tel):
            if mcpBridge.routeSysinfo(requestId: reqId, telemetry: tel) { return }
            telemetryLoading = false
            telemetry = tel
        case .processKillRes(let reqId, let pid, let ok, let error):
            if mcpBridge.routeProcessKill(requestId: reqId, ok: ok, error: error) { return }
            lastNotice = ok ? "Ended process PID \(pid)" : (error ?? "Could not end process")
            if ok { requestSysinfo() }
        case .termOutput(let reqId, let output):
            if mcpBridge.routeTermOutput(requestId: reqId, output: output) { return }
            terminalCwd = output.cwd
            if let idx = terminalEntries.firstIndex(where: { $0.id == reqId }) {
                terminalEntries[idx].stdout = output.stdout
                terminalEntries[idx].stderr = output.stderr
                terminalEntries[idx].exitCode = output.exitCode
                terminalEntries[idx].cwd = output.cwd
                terminalEntries[idx].shell = output.shell
                terminalEntries[idx].running = false
            }
        case .termJobStatus(let reqId, let job):
            _ = mcpBridge.routeJobStatus(requestId: reqId, job: job)
        case .windowsListRes(let reqId, let dId, let wins):
            _ = mcpBridge.routeWindowsList(requestId: reqId, displayId: dId, windows: wins)
        case .desktopState(let snap):
            desktopState = snap
            guestInfo?.uacPromptActive = snap.uacPromptActive
            guestInfo?.canInteractWithUac = snap.canInteractWithUac
            guestInfo?.isSystem = snap.isSystem
            guestInfo?.isElevated = snap.isElevated
            guestInfo?.serviceState = snap.serviceState
            guestInfo?.activeDesktop = snap.activeDesktop
        case .uacStatusRes(let reqId, let status):
            _ = mcpBridge.routeUacStatus(requestId: reqId, status: status)
        case .uacRespondRes(let reqId, let result):
            if mcpBridge.routeUacRespond(requestId: reqId, result: result) { return }
            uacActionBusy = false
            let ok = result["ok"]?.boolValue ?? false
            lastNotice = ok ? "UAC \(result["action"]?.stringValue ?? "") sent" : (result["error"]?.stringValue ?? "UAC response failed")
            lastNoticeIsWarning = !ok
        case .regReadRes(let reqId, let result), .regSearchRes(let reqId, let result),
             .regWriteRes(let reqId, let result), .regDeleteRes(let reqId, let result):
            _ = mcpBridge.routeRegResult(requestId: reqId, result: result)
        case .windowManageRes(let reqId, let result):
            _ = mcpBridge.routeWindowManage(requestId: reqId, result: result)
        case .fileManageRes(let reqId, let result):
            _ = mcpBridge.routeFileManage(requestId: reqId, result: result)
        default:
            break
        }
    }

    // MARK: - Outbound Messaging

    public func sendRawMessage(_ msg: WireMessage) {
        guard let wsTask, let data = try? encoder.encode(msg),
              let json = String(data: data, encoding: .utf8) else {
            return
        }
        wsTask.send(.string(json)) { _ in }
    }

    public func setAiMode(_ mode: AiCopilotMode) {
        aiMode = mode
        lastNotice = "AI Co-Pilot: \(mode.label)"
    }

    public func decideAiApproval(requestId: String, approved: Bool) {
        pendingAiApprovals.removeAll { $0.id == requestId }
        mcpBridge.decideApproval(requestId: requestId, approved: approved)
    }

    public func respondToUacPrompt(action: String, username: String? = nil, password: String? = nil) {
        uacActionBusy = true
        let reqId = "ui-uac-\(UUID().uuidString.prefix(8))"
        sendEncrypted(.uacRespondReq(requestId: reqId, action: action, username: username, password: password, allowKeyboardFallback: true))
    }

    public func sendEncrypted(_ msg: WireMessage) {
        guard let wsTask, let engine = e2ee, engine.isReady,
              let frame = try? engine.encrypt(msg),
              let data = try? encoder.encode(WireMessage.e2eeFrame(frame)),
              let json = String(data: data, encoding: .utf8) else {
            return
        }
        wsTask.send(.string(json)) { _ in }
    }

    // MARK: - Remote Input & Controls

    public func sendMouseMove(x: Double, y: Double) {
        let cx = max(0, min(1, x))
        let cy = max(0, min(1, y))
        virtualCursorNorm = CGPoint(x: cx, y: cy)
        sendEncrypted(.mouseMove(x: cx, y: cy, displayId: activeDisplayId.isEmpty ? nil : activeDisplayId))
    }

    public func sendMouseDown(x: Double, y: Double, button: String = "left", clicks: Int = 1) {
        let cx = max(0, min(1, x))
        let cy = max(0, min(1, y))
        virtualCursorNorm = CGPoint(x: cx, y: cy)
        sendEncrypted(.mouseDown(x: cx, y: cy, button: button, clicks: clicks, displayId: activeDisplayId.isEmpty ? nil : activeDisplayId))
    }

    public func sendMouseUp(x: Double, y: Double, button: String = "left") {
        let cx = max(0, min(1, x))
        let cy = max(0, min(1, y))
        virtualCursorNorm = CGPoint(x: cx, y: cy)
        sendEncrypted(.mouseUp(x: cx, y: cy, button: button, displayId: activeDisplayId.isEmpty ? nil : activeDisplayId))
    }

    public func sendMouseWheel(x: Double, y: Double, deltaX: Double, deltaY: Double) {
        sendEncrypted(.mouseWheel(x: max(0, min(1, x)), y: max(0, min(1, y)), deltaX: deltaX, deltaY: deltaY, displayId: activeDisplayId.isEmpty ? nil : activeDisplayId))
    }

    public func sendKeyTap(code: String, key: String, modifiers: ModifiersState = ModifiersState()) {
        sendEncrypted(.keyDown(code: code, key: key, modifiers: modifiers))
        sendEncrypted(.keyUp(code: code, key: key, modifiers: modifiers))
    }

    public func sendKeyType(_ text: String) {
        guard !text.isEmpty else { return }
        sendEncrypted(.keyType(text: text))
    }

    public func sendKeyCombo(modifiers: [String], code: String) {
        sendEncrypted(.keyCombo(modifiers: modifiers, code: code))
    }

    public func sendSpecialAction(_ action: String) {
        sendEncrypted(.specialAction(action: action))
    }

    public func selectDisplay(_ displayId: String) {
        activeDisplayId = displayId
        sendEncrypted(.displaySelect(displayId: displayId))
    }

    public func setQuality(_ preset: String) {
        qualityPreset = preset
        sendEncrypted(.relayQuality(preset: preset, maxFps: nil, scale: nil, jpegQuality: nil))
    }

    public func togglePause() {
        let nextPaused = (phase != .paused)
        phase = nextPaused ? .paused : .active
        sendEncrypted(.sessionPause(paused: nextPaused))
    }

    public func toggleInputLock() {
        inputLocked.toggle()
        sendEncrypted(.inputLock(locked: inputLocked))
    }

    public func sendAnnotateLaser(x: Double, y: Double, active: Bool) {
        sendEncrypted(.annotateLaser(x: max(0, min(1, x)), y: max(0, min(1, y)), active: active, displayId: activeDisplayId.isEmpty ? nil : activeDisplayId))
    }

    public func sendAnnotateStroke(_ stroke: AnnotationStroke) {
        sendEncrypted(.annotateStroke(stroke: stroke))
    }

    public func clearAnnotations() {
        sendEncrypted(.annotateClear)
    }

    // MARK: - Collaboration Tools

    public func sendChat(_ text: String, senderName: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        let msg = ChatMessage(sender: "technician", senderName: senderName, text: clean)
        chatMessages.append(msg)
        sendEncrypted(.chatMessage(message: msg))
    }

    public func pushClipboard() {
        guard let txt = UIPasteboard.general.string, !txt.isEmpty else {
            lastNotice = "Your clipboard is empty"
            return
        }
        sendEncrypted(.clipboardSync(text: txt))
        lastNotice = "Sent clipboard to Guest"
    }

    public func requestClipboard() {
        sendEncrypted(.clipboardRequest)
    }

    public func listDirectory(path: String? = nil) {
        fsLoading = true
        fsError = nil
        sendEncrypted(.fsListReq(requestId: "fs-\(Int64(Date().timeIntervalSince1970 * 1000))", path: path))
    }

    public func createDirectory(name: String) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !fsPath.isEmpty else { return }
        let sep = fsPath.contains("\\") ? "\\" : "/"
        let full = fsPath.hasSuffix(sep) ? "\(fsPath)\(clean)" : "\(fsPath)\(sep)\(clean)"
        sendEncrypted(.fsMkdirReq(requestId: "mk-\(Int64(Date().timeIntervalSince1970 * 1000))", path: full))
    }

    public func downloadRemoteFile(remotePath: String) {
        let tid = "dl-\(UUID().uuidString.prefix(8))"
        let fileName = remotePath.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? "download.bin"
        transfers.insert(
            FileTransferItem(id: tid, fileName: fileName, direction: "to_tech", progressPct: 0, status: "active"),
            at: 0
        )
        sendEncrypted(.fileDownloadReq(transferId: tid, remotePath: remotePath, offset: nil, maxBytes: nil))
    }

    public func uploadLocalFile(url: URL, targetDir: String?) {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        guard let data = try? Data(contentsOf: url) else {
            lastNotice = "Could not read selected file"
            return
        }
        let fileName = url.lastPathComponent
        let tid = "ul-\(UUID().uuidString.prefix(8))"
        let chunkSize = 36 * 1024
        let totalChunks = max(1, (data.count + chunkSize - 1) / chunkSize)
        transfers.insert(
            FileTransferItem(id: tid, fileName: fileName, direction: "to_guest", progressPct: 0, status: "active"),
            at: 0
        )

        sendEncrypted(.fileOffer(
            transferId: tid,
            direction: "to_guest",
            fileName: fileName,
            totalSize: Int64(data.count),
            fullSize: nil,
            offset: nil,
            targetDir: targetDir,
            totalChunks: Int64(totalChunks)
        ))

        Task { @MainActor in
            if data.isEmpty {
                sendEncrypted(.fileChunk(transferId: tid, index: 0, data: ""))
            } else {
                var offset = 0
                var idx = 0
                while offset < data.count {
                    let end = min(data.count, offset + chunkSize)
                    let slice = data.subdata(in: offset..<end)
                    sendEncrypted(.fileChunk(transferId: tid, index: Int64(idx), data: slice.base64EncodedString()))
                    if let tIdx = transfers.firstIndex(where: { $0.id == tid }) {
                        transfers[tIdx].progressPct = min(95, ((idx + 1) * 95) / totalChunks)
                    }
                    offset = end
                    idx += 1
                    if idx % 4 == 0 {
                        try? await Task.sleep(nanoseconds: 10_000_000)
                    }
                }
            }
            sendEncrypted(.fileComplete(transferId: tid, savedPath: nil, error: nil))
        }
    }

    public func requestSysinfo() {
        telemetryLoading = true
        sendEncrypted(.sysinfoReq(requestId: "sys-\(Int64(Date().timeIntervalSince1970 * 1000))"))
    }

    public func killProcess(pid: Int) {
        sendEncrypted(.processKillReq(requestId: "kill-\(Int64(Date().timeIntervalSince1970 * 1000))", pid: pid))
    }

    public func execTerminal(command: String, shell: String? = nil) {
        let clean = command.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        let reqId = "term-\(UUID().uuidString.prefix(8))"
        terminalEntries.append(
            TerminalEntry(
                id: reqId,
                command: clean,
                cwd: terminalCwd.isEmpty ? "~" : terminalCwd,
                shell: shell,
                stdout: "",
                stderr: "",
                exitCode: 0,
                running: true
            )
        )
        sendEncrypted(.termExec(
            requestId: reqId,
            command: clean,
            cwd: terminalCwd.isEmpty ? nil : terminalCwd,
            shell: shell,
            timeoutSec: 60
        ))
    }
}
