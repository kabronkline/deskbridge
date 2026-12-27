import Foundation
import UIKit

public enum AiCopilotMode: String, CaseIterable, Identifiable, Sendable {
    case approveWrites = "approve_writes"
    case auto = "auto"
    case off = "off"

    public var id: String { rawValue }
    public var label: String {
        switch self {
        case .approveWrites: return "Approve Writes"
        case .auto: return "Full Auto"
        case .off: return "Off"
        }
    }

    public static func from(raw: String) -> AiCopilotMode {
        AiCopilotMode(rawValue: raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()) ?? .approveWrites
    }
}

public struct PendingAiApproval: Identifiable, Equatable, Sendable {
    public let id: String
    public let tool: String
    public let summary: String
}

public struct AiActivityEntry: Identifiable, Equatable, Sendable {
    public let id: String
    public let tool: String
    public let summary: String
    public let readOnly: Bool
    public var status: String // "pending_approval" | "running" | "done" | "denied" | "error"
    public let startedAt: Date
    public var durationMs: Int?
    public var preview: String?
}

public enum McpApprovalDecision: Sendable {
    case approved
    case denied
    case cancelled
}

public struct McpRpcError: Error, Sendable {
    public let message: String
    public let code: String?
    public init(_ message: String, code: String? = nil) {
        self.message = message
        self.code = code
    }
}

public enum TechnicianMcpHelpers {
    public static let jsonStartMarker = "---DESKBRIDGE_JSON_START---"
    public static let jsonEndMarker = "---DESKBRIDGE_JSON_END---"

    public static let readOnlyTools: Set<String> = [
        "get_session_details",
        "get_system_info",
        "list_windows",
        "get_job_status",
        "take_screenshot",
        "select_display",
        "list_files",
        "read_file",
        "get_clipboard",
        "find_user_data",
        "read_registry",
        "search_registry",
        "get_uac_status",
        "list_services",
        "query_event_logs",
        "list_scheduled_tasks",
        "list_users_and_groups",
        "get_network_config",
        "get_windows_inventory",
        "list_installed_software",
        "search_files",
    ]

    public static func isReadOnlyTool(tool: String, args: AnyCodable) -> Bool {
        if readOnlyTools.contains(tool) { return true }
        if tool == "run_playbook" && args["readOnly"]?.boolValue == true { return true }
        return false
    }

    public static func summarizeToolCall(tool: String, args: AnyCodable) -> String {
        switch tool {
        case "run_command", "start_command":
            let shell = args["shell"]?.stringValue ?? "auto"
            let cmd = args["command"]?.stringValue ?? ""
            let tag = tool == "start_command" ? " · bg" : ""
            return "[\(shell)\(tag)] \(cmd)"
        case "run_playbook":
            let title = args["title"]?.stringValue ?? args["playbook"]?.stringValue ?? ""
            return "Playbook: \(title)"
        case "read_registry":
            let vn = args["valueName"]?.stringValue.map { " [\($0)]" } ?? ""
            return "Read registry \(args["hive"]?.stringValue ?? "")\\\(args["path"]?.stringValue ?? "")\(vn)"
        case "search_registry":
            return "Search registry \(args["hive"]?.stringValue ?? "")\\\(args["path"]?.stringValue ?? "") for \"\(args["query"]?.stringValue ?? "")\""
        case "write_registry":
            return "Write registry \(args["hive"]?.stringValue ?? "")\\\(args["path"]?.stringValue ?? "") [\(args["valueName"]?.stringValue ?? "")]"
        case "delete_registry":
            return "Delete registry \(args["hive"]?.stringValue ?? "")\\\(args["path"]?.stringValue ?? "")"
        case "get_uac_status":
            return "Inspect UAC Secure Desktop status"
        case "respond_uac_prompt":
            let pw = (args["password"]?.stringValue?.isEmpty == false) ? " (password redacted)" : ""
            return "UAC \(args["action"]?.stringValue ?? "")\(pw)"
        case "request_elevation":
            let mode = args["mode"]?.stringValue == "service" ? "Upgrade to Windows Service (LocalSystem)" : "Request Admin elevation"
            return "\(mode): \(args["reason"]?.stringValue ?? "")"
        case "manage_service":
            return "Service \(args["action"]?.stringValue ?? ""): \(args["name"]?.stringValue ?? "")"
        case "manage_file":
            return "File \(args["action"]?.stringValue ?? ""): \(args["path"]?.stringValue ?? "")"
        case "manage_window":
            return "Window \(args["action"]?.stringValue ?? ""): \(args["title"]?.stringValue ?? "")"
        case "download_file_to_technician":
            return "Download: \(args["remote_path"]?.stringValue ?? "")"
        default:
            return args.jsonString()
        }
    }

    public static func parseDeskBridgeJsonOutput(_ stdout: String) -> AnyCodable {
        if let sRange = stdout.range(of: jsonStartMarker) {
            let after = stdout[sRange.upperBound...]
            let body: Substring
            if let eRange = after.range(of: jsonEndMarker) {
                body = after[..<eRange.lowerBound]
            } else {
                body = after
            }
            let trimmed = body.trimmingCharacters(in: .whitespacesAndNewlines)
            if let data = trimmed.data(using: .utf8),
               let parsed = try? JSONDecoder().decode(AnyCodable.self, from: data) {
                return parsed
            }
        }
        let trimmed = stdout.trimmingCharacters(in: .whitespacesAndNewlines)
        if let data = trimmed.data(using: .utf8),
           let parsed = try? JSONDecoder().decode(AnyCodable.self, from: data) {
            return parsed
        }
        return .object(["ok": .bool(true), "rawOutput": .string(stdout)])
    }

    public static func encodeScreenshotPNG(
        image: UIImage?,
        crop: (x: Double, y: Double, w: Double, h: Double)? = nil,
        maxWidth: Int = 1920
    ) -> AnyCodable? {
        guard let image, let cg = image.cgImage else { return nil }
        let fullW = cg.width
        let fullH = cg.height
        guard fullW > 0, fullH > 0 else { return nil }

        let croppedCG: CGImage
        if let crop {
            let nx = max(0, min(0.99, crop.x))
            let ny = max(0, min(0.99, crop.y))
            let nw = max(0.01, min(1.0 - nx, crop.w))
            let nh = max(0.01, min(1.0 - ny, crop.h))
            let rect = CGRect(
                x: floor(nx * Double(fullW)),
                y: floor(ny * Double(fullH)),
                width: max(1, round(nw * Double(fullW))),
                height: max(1, round(nh * Double(fullH)))
            ).intersection(CGRect(x: 0, y: 0, width: fullW, height: fullH))
            croppedCG = cg.cropping(to: rect) ?? cg
        } else {
            croppedCG = cg
        }

        let clampedMax = max(320, min(3840, maxWidth))
        let outImage: UIImage
        if croppedCG.width > clampedMax {
            let scale = CGFloat(clampedMax) / CGFloat(croppedCG.width)
            let newSize = CGSize(width: CGFloat(clampedMax), height: max(1, (CGFloat(croppedCG.height) * scale).rounded()))
            let renderer = UIGraphicsImageRenderer(size: newSize)
            outImage = renderer.image { _ in
                UIImage(cgImage: croppedCG).draw(in: CGRect(origin: .zero, size: newSize))
            }
        } else {
            outImage = UIImage(cgImage: croppedCG)
        }

        guard let png = outImage.pngData(), let outCg = outImage.cgImage else { return nil }
        return .object([
            "dataBase64": .string(png.base64EncodedString()),
            "mimeType": .string("image/png"),
            "width": .int(outCg.width),
            "height": .int(outCg.height),
            "nativeWidth": .int(fullW),
            "nativeHeight": .int(fullH),
        ])
    }
}

@MainActor
public final class TechnicianMcpBridge {
    private struct FileReadBuf {
        let maxBytes: Int
        let requestedOffset: Int64
        var fileName: String
        var totalSize: Int64 = 0
        var fullSize: Int64?
        var chunks: [Data?] = []
        var received: Int = 0
        var cont: CheckedContinuation<AnyCodable, Error>
    }

    private var approvals: [String: CheckedContinuation<McpApprovalDecision, Never>] = [:]
    private var sysinfoWaiters: [String: CheckedContinuation<SystemTelemetry, Error>] = [:]
    private var fsListWaiters: [String: CheckedContinuation<DirListResult, Error>] = [:]
    private var fileReadWaiters: [String: FileReadBuf] = [:]
    private var fileUploadWaiters: [String: CheckedContinuation<(Bool, String?, String?), Error>] = [:]
    private var termWaiters: [String: CheckedContinuation<TerminalOutput, Error>] = [:]
    private var jobWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var windowsWaiters: [String: CheckedContinuation<(String?, AnyCodable), Error>] = [:]
    private var uacStatusWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var uacRespondWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var regWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var windowManageWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var fileManageWaiters: [String: CheckedContinuation<AnyCodable, Error>] = [:]
    private var killWaiters: [String: CheckedContinuation<(Bool, String?), Error>] = [:]
    private var clipboardWaiters: [CheckedContinuation<String, Error>] = []

    public init() {}

    public func decideApproval(requestId: String, approved: Bool) {
        if let cont = approvals.removeValue(forKey: requestId) {
            cont.resume(returning: approved ? .approved : .denied)
        }
    }

    public func cancelApproval(requestId: String) {
        if let cont = approvals.removeValue(forKey: requestId) {
            cont.resume(returning: .cancelled)
        }
    }

    // MARK: - Inbound Guest Response Routing

    public func routeSysinfo(requestId: String, telemetry: SystemTelemetry) -> Bool {
        guard let c = sysinfoWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: telemetry)
        return true
    }

    public func routeFsList(requestId: String, result: DirListResult) -> Bool {
        guard let c = fsListWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: result)
        return true
    }

    public func routeFileOffer(transferId: String, fileName: String, totalSize: Int64, fullSize: Int64?, totalChunks: Int64) -> Bool {
        guard var buf = fileReadWaiters[transferId] else { return false }
        buf.fileName = fileName
        buf.totalSize = totalSize
        buf.fullSize = fullSize
        buf.chunks = Array(repeating: nil, count: max(1, min(50_000, Int(totalChunks))))
        buf.received = 0
        fileReadWaiters[transferId] = buf
        return true
    }

    public func routeFileChunk(transferId: String, index: Int64, dataB64: String) -> Bool {
        guard var buf = fileReadWaiters[transferId] else { return false }
        if index >= 0, Int(index) < buf.chunks.count, buf.chunks[Int(index)] == nil,
           let chunk = Data(base64Encoded: dataB64.trimmingCharacters(in: .whitespacesAndNewlines), options: .ignoreUnknownCharacters) {
            buf.chunks[Int(index)] = chunk
            buf.received += 1
            fileReadWaiters[transferId] = buf
        }
        return true
    }

    public func routeFileComplete(transferId: String, savedPath: String?, error: String?) -> Bool {
        if let c = fileUploadWaiters.removeValue(forKey: transferId) {
            c.resume(returning: (error == nil, savedPath, error))
            return true
        }
        guard let buf = fileReadWaiters.removeValue(forKey: transferId) else { return false }
        if let error {
            buf.cont.resume(throwing: McpRpcError(error))
            return true
        }
        var combined = Data()
        for part in buf.chunks {
            if let part { combined.append(part) }
        }
        let fullSz = buf.fullSize ?? buf.totalSize
        let sliceLen = min(combined.count, buf.maxBytes)
        let text = String(decoding: combined.prefix(sliceLen), as: UTF8.self)
        let nextOff = buf.requestedOffset + Int64(sliceLen)
        let truncated = nextOff < fullSz || combined.count > buf.maxBytes
        buf.cont.resume(returning: .object([
            "ok": .bool(true),
            "text": .string(text),
            "size": .int(Int(fullSz)),
            "bytesRead": .int(sliceLen),
            "offset": .int(Int(buf.requestedOffset)),
            "truncated": .bool(truncated),
            "nextOffset": truncated ? .int(Int(nextOff)) : .null,
        ]))
        return true
    }

    public func routeTermOutput(requestId: String, output: TerminalOutput) -> Bool {
        guard let c = termWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: output)
        return true
    }

    public func routeJobStatus(requestId: String, job: AnyCodable) -> Bool {
        guard let c = jobWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: job)
        return true
    }

    public func routeWindowsList(requestId: String, displayId: String?, windows: AnyCodable) -> Bool {
        guard let c = windowsWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: (displayId, windows))
        return true
    }

    public func routeUacStatus(requestId: String, status: AnyCodable) -> Bool {
        guard let c = uacStatusWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: status)
        return true
    }

    public func routeUacRespond(requestId: String, result: AnyCodable) -> Bool {
        guard let c = uacRespondWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: result)
        return true
    }

    public func routeRegResult(requestId: String, result: AnyCodable) -> Bool {
        guard let c = regWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: result)
        return true
    }

    public func routeWindowManage(requestId: String, result: AnyCodable) -> Bool {
        guard let c = windowManageWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: result)
        return true
    }

    public func routeFileManage(requestId: String, result: AnyCodable) -> Bool {
        guard let c = fileManageWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: result)
        return true
    }

    public func routeProcessKill(requestId: String, ok: Bool, error: String?) -> Bool {
        guard let c = killWaiters.removeValue(forKey: requestId) else { return false }
        c.resume(returning: (ok, error))
        return true
    }

    public func routeClipboard(text: String) {
        if !clipboardWaiters.isEmpty {
            let c = clipboardWaiters.removeFirst()
            c.resume(returning: text)
        }
    }

    // MARK: - Main RPC Entry Point

    public func handleRpc(
        controller: TechnicianSessionController,
        requestId: String,
        tool: String,
        args: AnyCodable,
        approvalTimeoutMs: Int?
    ) async {
        let startedAt = Date()
        let readOnly = TechnicianMcpHelpers.isReadOnlyTool(tool: tool, args: args)
        let summary = TechnicianMcpHelpers.summarizeToolCall(tool: tool, args: args)

        func reply(_ ok: Bool, result: AnyCodable? = nil, error: String? = nil, code: String? = nil) {
            controller.sendRawMessage(.mcpRpcRes(requestId: requestId, ok: ok, result: result, error: error, code: code))
        }

        func updateEntry(status: String, preview: String? = nil) {
            let dur = Int(Date().timeIntervalSince(startedAt) * 1000)
            if let idx = controller.aiEntries.firstIndex(where: { $0.id == requestId }) {
                controller.aiEntries[idx].status = status
                controller.aiEntries[idx].durationMs = dur
                if let preview { controller.aiEntries[idx].preview = preview }
            }
        }

        if controller.aiMode == .off {
            controller.aiEntries.insert(
                AiActivityEntry(id: requestId, tool: tool, summary: summary, readOnly: readOnly, status: "denied", startedAt: startedAt, durationMs: 0, preview: "AI Co-Pilot is Off"),
                at: 0
            )
            controller.aiEntries = Array(controller.aiEntries.prefix(50))
            reply(false, error: "AI Co-Pilot is turned Off by the Technician.", code: "AI_COPILOT_OFF")
            return
        }

        if controller.aiMode == .approveWrites && !readOnly {
            controller.aiEntries.insert(
                AiActivityEntry(id: requestId, tool: tool, summary: summary, readOnly: false, status: "pending_approval", startedAt: startedAt),
                at: 0
            )
            controller.aiEntries = Array(controller.aiEntries.prefix(50))
            controller.pendingAiApprovals.removeAll { $0.id == requestId }
            controller.pendingAiApprovals.append(PendingAiApproval(id: requestId, tool: tool, summary: summary))
            controller.sendRawMessage(.mcpRpcState(requestId: requestId, state: "pending_approval", queueLength: controller.pendingAiApprovals.count, aiMode: "approve_writes"))

            let waitBudgetSec = Double(min(120_000, max(10_000, approvalTimeoutMs ?? 45_000))) / 1000.0
            let decision: McpApprovalDecision = await withCheckedContinuation { cont in
                approvals[requestId] = cont
                Task { @MainActor [weak self] in
                    try? await Task.sleep(nanoseconds: UInt64(waitBudgetSec * 1_000_000_000))
                    if let c = self?.approvals.removeValue(forKey: requestId) {
                        c.resume(returning: .cancelled)
                    }
                }
            }
            controller.pendingAiApprovals.removeAll { $0.id == requestId }
            if decision != .approved {
                let code = decision == .denied ? "APPROVAL_DENIED" : "APPROVAL_TIMEOUT"
                let msg = decision == .denied
                    ? "Technician denied AI request for \(tool)."
                    : "APPROVAL_TIMEOUT: Technician iOS app (\(controller.formattedCode)) did not approve \"\(tool)\" in time."
                updateEntry(status: decision == .denied ? "denied" : "error", preview: msg)
                reply(false, error: msg, code: code)
                return
            }
            controller.sendRawMessage(.mcpRpcState(requestId: requestId, state: "running", queueLength: nil, aiMode: controller.aiMode.rawValue))
            updateEntry(status: "running")
        } else {
            controller.aiEntries.insert(
                AiActivityEntry(id: requestId, tool: tool, summary: summary, readOnly: readOnly, status: "running", startedAt: startedAt),
                at: 0
            )
            controller.aiEntries = Array(controller.aiEntries.prefix(50))
            controller.sendRawMessage(.mcpRpcState(requestId: requestId, state: "running", queueLength: nil, aiMode: controller.aiMode.rawValue))
        }

        do {
            let (result, preview) = try await executeTool(controller: controller, tool: tool, args: args, summary: summary)
            updateEntry(status: "done", preview: preview)
            reply(true, result: result)
        } catch let err as McpRpcError {
            updateEntry(status: "error", preview: err.message)
            reply(false, error: err.message, code: err.code)
        } catch {
            updateEntry(status: "error", preview: error.localizedDescription)
            reply(false, error: error.localizedDescription)
        }
    }

    private func execCmd(controller: TechnicianSessionController, command: String, shell: String?, cwd: String?, timeoutSec: Int, runAs: String? = nil) async throws -> TerminalOutput {
        let reqId = "ai-term-\(UUID().uuidString.prefix(8))"
        return try await withTimeout(seconds: Double(timeoutSec + 15), onTimeout: {
            self.termWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out running Guest command"))
        }) {
            try await withCheckedThrowingContinuation { cont in
                self.termWaiters[reqId] = cont
                controller.sendEncrypted(.termExec(requestId: reqId, command: command, cwd: cwd, shell: shell, timeoutSec: timeoutSec, runAs: runAs))
            }
        }
    }

    private func withTimeout<T: Sendable>(seconds: Double, onTimeout: @escaping @MainActor () -> Void, _ op: @escaping () async throws -> T) async throws -> T {
        let timerTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            if !Task.isCancelled { onTimeout() }
        }
        defer { timerTask.cancel() }
        return try await op()
    }

    private func executeTool(controller: TechnicianSessionController, tool: String, args: AnyCodable, summary: String) async throws -> (AnyCodable, String?) {
        guard controller.phase == .active else {
            throw McpRpcError("Guest session is not currently active.")
        }
        let perms = controller.permissions
        let guestCaps = controller.guestInfo?.capabilities ?? []
        let isMac = controller.guestInfo?.platform == "darwin"
        let dispOpt = controller.activeDisplayId.isEmpty ? nil : controller.activeDisplayId

        switch tool {
        case "get_session_details":
            return (.object([
                "code": .string(controller.code),
                "formattedCode": .string(controller.formattedCode),
                "status": .string("active"),
                "aiMode": .string(controller.aiMode.rawValue),
                "pendingApprovalCount": .int(controller.pendingAiApprovals.count),
                "technicianClient": .string("ios"),
                "guestInfo": controller.guestInfo.map { AnyCodable.fromEncodable($0) } ?? .null,
                "desktopState": controller.desktopState.map { AnyCodable.fromEncodable($0) } ?? .null,
                "permissions": AnyCodable.fromEncodable(perms),
                "displays": AnyCodable.fromEncodable(controller.displays),
                "activeDisplayId": .string(controller.activeDisplayId),
                "cwd": controller.terminalCwd.isEmpty ? .null : .string(controller.terminalCwd),
            ]), "\(controller.guestInfo?.hostname ?? "Guest") · AI=\(controller.aiMode.rawValue)")

        case "take_screenshot":
            let cropTuple: (Double, Double, Double, Double)?
            if let c = args["crop"], let x = c["x"]?.doubleValue, let y = c["y"]?.doubleValue, let w = c["w"]?.doubleValue, let h = c["h"]?.doubleValue {
                cropTuple = (x, y, w, h)
            } else {
                cropTuple = nil
            }
            let maxW = args["max_width"]?.intValue ?? 1920
            guard let shot = TechnicianMcpHelpers.encodeScreenshotPNG(image: controller.currentFrameImage, crop: cropTuple, maxWidth: maxW) else {
                throw McpRpcError("No active video frame rendered yet.")
            }
            return (shot, "\(shot["width"]?.intValue ?? 0)x\(shot["height"]?.intValue ?? 0) PNG")

        case "get_system_info":
            let reqId = "ai-sys-\(UUID().uuidString.prefix(8))"
            let tel: SystemTelemetry = try await withTimeout(seconds: 20, onTimeout: {
                self.sysinfoWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out getting system info"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.sysinfoWaiters[reqId] = cont
                    controller.sendEncrypted(.sysinfoReq(requestId: reqId))
                }
            }
            return (AnyCodable.fromEncodable(tel), "\(tel.hostname) · CPU \(tel.cpuLoadPercent)%")

        case "list_files":
            guard perms.fileTransfer else { throw McpRpcError("Guest disabled File Transfer.") }
            let reqId = "ai-fs-\(UUID().uuidString.prefix(8))"
            let res: DirListResult = try await withTimeout(seconds: 20, onTimeout: {
                self.fsListWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out listing directory"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.fsListWaiters[reqId] = cont
                    controller.sendEncrypted(.fsListReq(requestId: reqId, path: args["path"]?.stringValue))
                }
            }
            if let err = res.error { throw McpRpcError(err) }
            return (AnyCodable.fromEncodable(res), "\(res.path) (\(res.entries.count) entries)")

        case "read_file":
            guard perms.fileTransfer else { throw McpRpcError("Guest disabled File Transfer.") }
            guard let remotePath = args["remote_path"]?.stringValue, !remotePath.isEmpty else { throw McpRpcError("Missing remote_path") }
            let reqOffset = Int64(max(0, args["offset"]?.intValue ?? 0))
            let reqMax = min(524_288, max(1024, args["max_bytes"]?.intValue ?? 262_144))
            let tid = "ai-rd-\(UUID().uuidString.prefix(8))"
            let res: AnyCodable = try await withTimeout(seconds: 35, onTimeout: {
                self.fileReadWaiters.removeValue(forKey: tid)?.cont.resume(throwing: McpRpcError("Timed out reading file"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.fileReadWaiters[tid] = FileReadBuf(maxBytes: reqMax, requestedOffset: reqOffset, fileName: remotePath, cont: cont)
                    controller.sendEncrypted(.fileDownloadReq(transferId: tid, remotePath: remotePath, offset: args["offset"] != nil ? reqOffset : nil, maxBytes: Int64(reqMax)))
                }
            }
            return (res, remotePath)

        case "write_file":
            guard perms.fileTransfer else { throw McpRpcError("Guest disabled File Transfer.") }
            let fileName = args["file_name"]?.stringValue ?? ""
            let remoteDir = args["remote_dir"]?.stringValue
            let content = args["content"]?.stringValue ?? ""
            let rawData = args["encoding"]?.stringValue == "base64"
                ? (Data(base64Encoded: content.trimmingCharacters(in: .whitespacesAndNewlines), options: .ignoreUnknownCharacters) ?? Data())
                : Data(content.utf8)
            let tid = "ai-wr-\(UUID().uuidString.prefix(8))"
            let chunkSize = 36 * 1024
            let totalChunks = max(1, (rawData.count + chunkSize - 1) / chunkSize)
            let (ok, savedPath, err): (Bool, String?, String?) = try await withTimeout(seconds: 30, onTimeout: {
                self.fileUploadWaiters.removeValue(forKey: tid)?.resume(throwing: McpRpcError("Timed out uploading file"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.fileUploadWaiters[tid] = cont
                    controller.sendEncrypted(.fileOffer(transferId: tid, direction: "to_guest", fileName: fileName, totalSize: Int64(rawData.count), fullSize: nil, offset: nil, targetDir: remoteDir, totalChunks: Int64(totalChunks)))
                    if rawData.isEmpty {
                        controller.sendEncrypted(.fileChunk(transferId: tid, index: 0, data: ""))
                    } else {
                        var off = 0, idx = 0
                        while off < rawData.count {
                            let end = min(rawData.count, off + chunkSize)
                            controller.sendEncrypted(.fileChunk(transferId: tid, index: Int64(idx), data: rawData.subdata(in: off..<end).base64EncodedString()))
                            off = end; idx += 1
                        }
                    }
                    controller.sendEncrypted(.fileComplete(transferId: tid, savedPath: nil, error: nil))
                }
            }
            if !ok { throw McpRpcError(err ?? "Upload failed") }
            return (.object(["ok": .bool(true), "savedPath": savedPath.map { .string($0) } ?? .null]), "Saved \(fileName)")

        case "run_command", "run_playbook":
            guard perms.remoteTerminal else { throw McpRpcError("Guest disabled Remote Terminal.") }
            let cmd = args["command"]?.stringValue ?? ""
            guard !cmd.isEmpty else { throw McpRpcError("Empty command") }
            let shell = args["shell"]?.stringValue
            let cwd = args["cwd"]?.stringValue ?? (controller.terminalCwd.isEmpty ? nil : controller.terminalCwd)
            let runAs = args["run_as"]?.stringValue
            if tool == "run_playbook" && args["background"]?.boolValue == true {
                guard guestCaps.contains("jobs") else { throw McpRpcError("Guest does not support background jobs.") }
                let reqId = "ai-job-\(UUID().uuidString.prefix(8))"
                let job: AnyCodable = try await withTimeout(seconds: 20, onTimeout: {
                    self.jobWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out starting job"))
                }) {
                    try await withCheckedThrowingContinuation { cont in
                        self.jobWaiters[reqId] = cont
                        controller.sendEncrypted(.termJobStart(requestId: reqId, command: cmd, cwd: cwd, shell: shell, timeoutSec: args["timeout_sec"]?.intValue ?? 600, runAs: runAs))
                    }
                }
                return (job, "Started bg playbook")
            }
            let out = try await execCmd(controller: controller, command: cmd, shell: shell, cwd: cwd, timeoutSec: min(180, max(5, args["timeout_sec"]?.intValue ?? 60)), runAs: runAs)
            return (AnyCodable.fromEncodable(out), "exit \(out.exitCode)")

        case "start_command":
            guard perms.remoteTerminal, guestCaps.contains("jobs") else { throw McpRpcError("Background jobs unavailable.") }
            let reqId = "ai-job-\(UUID().uuidString.prefix(8))"
            let job: AnyCodable = try await withTimeout(seconds: 20, onTimeout: {
                self.jobWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out starting job"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.jobWaiters[reqId] = cont
                    controller.sendEncrypted(.termJobStart(requestId: reqId, command: args["command"]?.stringValue ?? "", cwd: args["cwd"]?.stringValue, shell: args["shell"]?.stringValue, timeoutSec: args["timeout_sec"]?.intValue ?? 600, runAs: args["run_as"]?.stringValue))
                }
            }
            return (job, "Started job")

        case "get_job_status":
            let reqId = "ai-jp-\(UUID().uuidString.prefix(8))"
            let job: AnyCodable = try await withTimeout(seconds: 20, onTimeout: {
                self.jobWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out polling job"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.jobWaiters[reqId] = cont
                    controller.sendEncrypted(.termJobPoll(requestId: reqId, jobId: args["job_id"]?.stringValue ?? "", stdoutOffset: args["stdout_offset"]?.intValue, stderrOffset: args["stderr_offset"]?.intValue, maxBytes: args["max_bytes"]?.intValue))
                }
            }
            return (job, "Polled job")

        case "cancel_job":
            let reqId = "ai-jc-\(UUID().uuidString.prefix(8))"
            let job: AnyCodable = try await withTimeout(seconds: 20, onTimeout: {
                self.jobWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out cancelling job"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.jobWaiters[reqId] = cont
                    controller.sendEncrypted(.termJobCancel(requestId: reqId, jobId: args["job_id"]?.stringValue ?? ""))
                }
            }
            return (job, "Cancelled job")

        case "list_windows":
            guard guestCaps.contains("windows") else { throw McpRpcError("Guest does not support native list_windows.") }
            let reqId = "ai-win-\(UUID().uuidString.prefix(8))"
            let (dId, wins): (String?, AnyCodable) = try await withTimeout(seconds: 20, onTimeout: {
                self.windowsWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out listing windows"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.windowsWaiters[reqId] = cont
                    controller.sendEncrypted(.windowsListReq(requestId: reqId))
                }
            }
            return (.object(["displayId": dId.map { .string($0) } ?? .null, "windows": wins]), "\(wins.arrayValue?.count ?? 0) windows")

        case "read_registry", "search_registry", "write_registry", "delete_registry":
            if isMac { throw McpRpcError("Windows Registry tools are only supported on Windows Guests.") }
            if guestCaps.contains("registry") {
                let reqId = "ai-reg-\(UUID().uuidString.prefix(8))"
                let payload = args.objectValue ?? [:]
                let res: AnyCodable = try await withTimeout(seconds: 45, onTimeout: {
                    self.regWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out on registry operation"))
                }) {
                    try await withCheckedThrowingContinuation { cont in
                        self.regWaiters[reqId] = cont
                        switch tool {
                        case "read_registry": controller.sendEncrypted(.regReadReq(requestId: reqId, payload: payload))
                        case "search_registry": controller.sendEncrypted(.regSearchReq(requestId: reqId, payload: payload))
                        case "write_registry": controller.sendEncrypted(.regWriteReq(requestId: reqId, payload: payload))
                        default: controller.sendEncrypted(.regDeleteReq(requestId: reqId, payload: payload))
                        }
                    }
                }
                if res["ok"]?.boolValue == false { throw McpRpcError(res["error"]?.stringValue ?? "Registry error") }
                return (res, "\(tool) completed")
            }
            let psCmd = args["windowsCommand"]?.stringValue ?? ""
            guard perms.remoteTerminal, !psCmd.isEmpty else { throw McpRpcError("Registry unavailable.") }
            let out = try await execCmd(controller: controller, command: psCmd, shell: "powershell", cwd: nil, timeoutSec: 60)
            let parsed = TechnicianMcpHelpers.parseDeskBridgeJsonOutput(out.stdout)
            if parsed["ok"]?.boolValue == false { throw McpRpcError(parsed["error"]?.stringValue ?? out.stderr) }
            return (parsed, "\(tool) (PS fallback)")

        case "get_uac_status":
            let wantShot = args["include_screenshot"]?.boolValue != false
            if !guestCaps.contains("uac") {
                var dict: [String: AnyCodable] = [
                    "uacPromptActive": .bool(controller.desktopState?.uacPromptActive ?? false),
                    "activeDesktop": .string(controller.desktopState?.activeDesktop ?? "Unknown"),
                    "canInteractWithUac": .bool(controller.guestInfo?.canInteractWithUac ?? false),
                    "note": .string("Update Guest DeskBridge for native UAC Secure Desktop inspection."),
                ]
                if wantShot, let shot = TechnicianMcpHelpers.encodeScreenshotPNG(image: controller.currentFrameImage) {
                    dict["screenshot"] = shot
                }
                return (.object(dict), "UAC fallback")
            }
            let reqId = "ai-uac-\(UUID().uuidString.prefix(8))"
            let st: AnyCodable = try await withTimeout(seconds: 25, onTimeout: {
                self.uacStatusWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out checking UAC status"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.uacStatusWaiters[reqId] = cont
                    controller.sendEncrypted(.uacStatusReq(requestId: reqId, includeScreenshot: wantShot))
                }
            }
            return (st, "UAC status inspected")

        case "respond_uac_prompt":
            guard perms.remoteControl, guestCaps.contains("uac") else { throw McpRpcError("UAC response unavailable.") }
            let reqId = "ai-uacr-\(UUID().uuidString.prefix(8))"
            let res: AnyCodable = try await withTimeout(seconds: 25, onTimeout: {
                self.uacRespondWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out responding to UAC"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.uacRespondWaiters[reqId] = cont
                    controller.sendEncrypted(.uacRespondReq(requestId: reqId, action: args["action"]?.stringValue ?? "accept", username: args["username"]?.stringValue, password: args["password"]?.stringValue, allowKeyboardFallback: args["allow_keyboard_fallback"]?.boolValue != false))
                }
            }
            if res["ok"]?.boolValue == false { throw McpRpcError(res["error"]?.stringValue ?? "UAC response failed") }
            return (res, "UAC \(args["action"]?.stringValue ?? "")")

        case "list_services", "manage_service", "query_event_logs", "list_scheduled_tasks",
             "manage_scheduled_task", "list_users_and_groups", "manage_user_account",
             "get_network_config", "manage_firewall", "get_windows_inventory",
             "list_installed_software", "search_files", "manage_software",
             "find_user_data", "backup_user_data":
            guard perms.remoteTerminal else { throw McpRpcError("Guest disabled Remote Terminal.") }
            let script = (isMac ? args["macosCommand"]?.stringValue : args["windowsCommand"]?.stringValue) ?? ""
            guard !script.isEmpty else { throw McpRpcError("Tool \"\(tool)\" is not supported on this Guest OS.") }
            let out = try await execCmd(controller: controller, command: script, shell: isMac ? "bash" : "powershell", cwd: nil, timeoutSec: tool == "backup_user_data" ? 300 : 120)
            let parsed = TechnicianMcpHelpers.parseDeskBridgeJsonOutput(out.stdout)
            if parsed["ok"]?.boolValue == false { throw McpRpcError(parsed["error"]?.stringValue ?? out.stderr) }
            return (parsed, "\(tool) completed")

        case "manage_file":
            if perms.fileTransfer && guestCaps.contains("win_admin") {
                let reqId = "ai-fm-\(UUID().uuidString.prefix(8))"
                let res: AnyCodable = try await withTimeout(seconds: 45, onTimeout: {
                    self.fileManageWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out managing file"))
                }) {
                    try await withCheckedThrowingContinuation { cont in
                        self.fileManageWaiters[reqId] = cont
                        controller.sendEncrypted(.fileManageReq(requestId: reqId, payload: args.objectValue ?? [:]))
                    }
                }
                if res["ok"]?.boolValue == false { throw McpRpcError(res["error"]?.stringValue ?? "File action failed") }
                return (res, summary)
            }
            let script = (isMac ? args["macosCommand"]?.stringValue : args["windowsCommand"]?.stringValue) ?? ""
            let out = try await execCmd(controller: controller, command: script, shell: isMac ? "bash" : "powershell", cwd: nil, timeoutSec: 60)
            return (TechnicianMcpHelpers.parseDeskBridgeJsonOutput(out.stdout), summary)

        case "manage_window":
            guard perms.remoteControl, guestCaps.contains("win_admin") else { throw McpRpcError("manage_window unavailable.") }
            let reqId = "ai-wm-\(UUID().uuidString.prefix(8))"
            let res: AnyCodable = try await withTimeout(seconds: 20, onTimeout: {
                self.windowManageWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out managing window"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.windowManageWaiters[reqId] = cont
                    controller.sendEncrypted(.windowManageReq(requestId: reqId, payload: args.objectValue ?? [:]))
                }
            }
            if res["ok"]?.boolValue == false { throw McpRpcError(res["error"]?.stringValue ?? "Window action failed") }
            return (res, summary)

        case "click_screen":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let x = args["x"]?.doubleValue ?? 0, y = args["y"]?.doubleValue ?? 0
            let btn = args["button"]?.stringValue ?? "left"
            let clicks = args["clicks"]?.intValue == 2 ? 2 : 1
            controller.sendMouseMove(x: x, y: y)
            controller.sendMouseDown(x: x, y: y, button: btn, clicks: 1)
            controller.sendMouseUp(x: x, y: y, button: btn)
            if clicks == 2 {
                controller.sendMouseDown(x: x, y: y, button: btn, clicks: 2)
                controller.sendMouseUp(x: x, y: y, button: btn)
            }
            return (.object(["ok": .bool(true)]), "click (\(String(format: "%.2f", x)), \(String(format: "%.2f", y)))")

        case "hover_screen":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let x = args["x"]?.doubleValue ?? 0, y = args["y"]?.doubleValue ?? 0
            controller.sendMouseMove(x: x, y: y)
            return (.object(["ok": .bool(true)]), "hover")

        case "scroll_screen":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            controller.sendMouseWheel(x: args["x"]?.doubleValue ?? 0.5, y: args["y"]?.doubleValue ?? 0.5, deltaX: args["delta_x"]?.doubleValue ?? 0, deltaY: args["delta_y"]?.doubleValue ?? 0)
            return (.object(["ok": .bool(true)]), "scrolled")

        case "drag_screen":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            controller.sendEncrypted(.mouseDrag(fromX: args["from_x"]?.doubleValue ?? 0, fromY: args["from_y"]?.doubleValue ?? 0, toX: args["to_x"]?.doubleValue ?? 0, toY: args["to_y"]?.doubleValue ?? 0, button: args["button"]?.stringValue, steps: args["steps"]?.intValue, displayId: dispOpt))
            return (.object(["ok": .bool(true)]), "dragged")

        case "select_display":
            guard let id = args["display_id"]?.stringValue else { throw McpRpcError("Missing display_id") }
            controller.selectDisplay(id)
            return (.object(["ok": .bool(true)]), "Switched display \(id)")

        case "type_text":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let txt = args["text"]?.stringValue ?? ""
            controller.sendKeyType(txt)
            return (.object(["ok": .bool(true), "chars": .int(txt.count)]), "Typed \(txt.count) chars")

        case "send_hotkey":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            if let act = args["action"]?.stringValue, !act.isEmpty {
                controller.sendSpecialAction(act)
                return (.object(["ok": .bool(true)]), "Action: \(act)")
            }
            let mods = args["modifiers"]?.arrayValue?.compactMap(\.stringValue) ?? []
            let code = args["code"]?.stringValue ?? ""
            controller.sendKeyCombo(modifiers: mods, code: code)
            return (.object(["ok": .bool(true)]), "\(mods.joined(separator: "+"))+\(code)")

        case "request_elevation":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let isService = args["mode"]?.stringValue == "service"
            if isService {
                if controller.guestInfo?.isSystem == true {
                    return (.object(["ok": .bool(true), "alreadySystem": .bool(true), "canInteractWithUac": .bool(true)]), "Already running as LocalSystem service")
                }
            } else if controller.guestInfo?.isElevated == true {
                return (.object(["ok": .bool(true), "alreadyElevated": .bool(true)]), "Already elevated")
            }
            if controller.guestInfo?.canElevate == false && controller.guestInfo?.isElevated != true {
                throw McpRpcError("Guest is a Standard Windows user (canElevate=false); elevation or Windows Service installation requires an Administrator password. Ask the Guest to handle UAC prompts locally.")
            }
            let action = isService ? (args["enable_unattended"]?.boolValue == true ? "elevate_service_unattended" : "elevate_service") : "elevate_admin"
            controller.sendChat(isService ? "Upgrading to Windows System Service for full UAC control: \(args["reason"]?.stringValue ?? "")" : "Requesting Administrator elevation: \(args["reason"]?.stringValue ?? "")", senderName: "AI Co-Pilot")
            controller.sendSpecialAction(action)
            return (.object(["ok": .bool(true), "requested": .bool(true), "mode": .string(isService ? "service" : "admin")]), "Elevation requested")

        case "power_action":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let act = args["action"]?.stringValue ?? ""
            if act == "lock_input" || act == "unlock_input" {
                controller.inputLocked = (act == "lock_input")
                controller.sendEncrypted(.inputLock(locked: controller.inputLocked))
            } else {
                controller.sendSpecialAction(act)
            }
            return (.object(["ok": .bool(true)]), "Sent \(act)")

        case "kill_process":
            guard perms.remoteControl else { throw McpRpcError("Guest disabled Remote Control.") }
            let pid = args["pid"]?.intValue ?? 0
            let reqId = "ai-kill-\(UUID().uuidString.prefix(8))"
            let (ok, err): (Bool, String?) = try await withTimeout(seconds: 15, onTimeout: {
                self.killWaiters.removeValue(forKey: reqId)?.resume(throwing: McpRpcError("Timed out killing process"))
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.killWaiters[reqId] = cont
                    controller.sendEncrypted(.processKillReq(requestId: reqId, pid: pid))
                }
            }
            if !ok { throw McpRpcError(err ?? "Kill failed") }
            return (.object(["ok": .bool(true), "pid": .int(pid)]), "Killed PID \(pid)")

        case "get_clipboard":
            guard perms.clipboard else { throw McpRpcError("Guest disabled Clipboard.") }
            let text: String = try await withTimeout(seconds: 10, onTimeout: {
                if !self.clipboardWaiters.isEmpty {
                    self.clipboardWaiters.removeFirst().resume(throwing: McpRpcError("Timed out reading clipboard"))
                }
            }) {
                try await withCheckedThrowingContinuation { cont in
                    self.clipboardWaiters.append(cont)
                    controller.sendEncrypted(.clipboardRequest)
                }
            }
            return (.object(["text": .string(text)]), "\(text.count) chars")

        case "set_clipboard":
            guard perms.clipboard else { throw McpRpcError("Guest disabled Clipboard.") }
            let txt = args["text"]?.stringValue ?? ""
            controller.sendEncrypted(.clipboardSync(text: txt))
            return (.object(["ok": .bool(true)]), "Set \(txt.count) chars")

        case "send_chat_message":
            let msg = args["message"]?.stringValue ?? ""
            controller.sendChat(msg, senderName: "AI Co-Pilot")
            return (.object(["ok": .bool(true)]), msg)

        case "download_file_to_technician":
            throw McpRpcError("Use read_file on iOS to inspect remote files directly.")

        default:
            throw McpRpcError("Unsupported bridged tool: \(tool)")
        }
    }
}
