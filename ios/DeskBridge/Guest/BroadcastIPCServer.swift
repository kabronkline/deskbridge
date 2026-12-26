import Foundation
import Network

public struct ReceivedBroadcastFrame: Sendable {
    public let jpegData: Data
    public let width: Int
    public let height: Int
    public let nativeWidth: Int
    public let nativeHeight: Int
}

/// Loopback TCP server (127.0.0.1, ephemeral port) receiving authenticated binary JPEG frames
/// from the `DeskBridgeBroadcast` ReplayKit Broadcast Upload Extension.
/// Uses loopback TCP + 128-bit App Group token instead of AF_UNIX to avoid Simulator 104-byte sun_path limits.
public final class BroadcastIPCServer {
    private let queue = DispatchQueue(label: "com.kabronkline.deskbridge.ipc.server", qos: .userInitiated)
    private var listener: NWListener?
    private var activeConnection: NWConnection?
    private var authToken: Data = Data()
    private var buffer = Data()
    private var handshakeVerified = false
    private var startedObserver: UUID?
    private var stoppedObserver: UUID?

    public var onFrame: ((ReceivedBroadcastFrame) -> Void)?
    public var onBroadcastStateChange: ((Bool) -> Void)?

    public init() {}

    public func start() throws {
        stop()

        let token = E2eePeerSession.randomBytes(count: BroadcastSharedConfig.handshakeTokenLength)
        self.authToken = token

        let params = NWParameters.tcp
        params.requiredLocalEndpoint = NWEndpoint.hostPort(
            host: NWEndpoint.Host.ipv4(.loopback),
            port: .any
        )

        let listener = try NWListener(using: params)
        listener.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            if case .ready = state, let port = listener.port {
                let defaults = BroadcastSharedConfig.sharedDefaults
                defaults?.set(Int(port.rawValue), forKey: BroadcastSharedConfig.DefaultsKey.ipcPort)
                defaults?.set(BroadcastSharedConfig.hexString(from: self.authToken), forKey: BroadcastSharedConfig.DefaultsKey.ipcAuthTokenHex)
                defaults?.set(false, forKey: BroadcastSharedConfig.DefaultsKey.broadcastActive)
            }
        }
        listener.newConnectionHandler = { [weak self] conn in
            self?.acceptConnection(conn)
        }
        self.listener = listener
        listener.start(queue: queue)

        startedObserver = DarwinNotificationHelper.shared.addObserver(
            for: BroadcastSharedConfig.DarwinNotification.broadcastStarted
        ) { [weak self] in
            self?.onBroadcastStateChange?(true)
        }
        stoppedObserver = DarwinNotificationHelper.shared.addObserver(
            for: BroadcastSharedConfig.DarwinNotification.broadcastStopped
        ) { [weak self] in
            self?.onBroadcastStateChange?(false)
        }
    }

    public func stop() {
        if let token = startedObserver {
            DarwinNotificationHelper.shared.removeObserver(for: BroadcastSharedConfig.DarwinNotification.broadcastStarted, token: token)
            startedObserver = nil
        }
        if let token = stoppedObserver {
            DarwinNotificationHelper.shared.removeObserver(for: BroadcastSharedConfig.DarwinNotification.broadcastStopped, token: token)
            stoppedObserver = nil
        }
        requestStopBroadcast()
        activeConnection?.cancel()
        activeConnection = nil
        listener?.cancel()
        listener = nil
        queue.async {
            self.buffer.removeAll(keepingCapacity: false)
            self.handshakeVerified = false
        }
        let defaults = BroadcastSharedConfig.sharedDefaults
        defaults?.removeObject(forKey: BroadcastSharedConfig.DefaultsKey.ipcPort)
        defaults?.removeObject(forKey: BroadcastSharedConfig.DefaultsKey.ipcAuthTokenHex)
        defaults?.set(false, forKey: BroadcastSharedConfig.DefaultsKey.broadcastActive)
    }

    public func requestStopBroadcast() {
        DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.stopRequest)
    }

    private func acceptConnection(_ conn: NWConnection) {
        activeConnection?.cancel()
        activeConnection = conn
        buffer.removeAll(keepingCapacity: false)
        handshakeVerified = false

        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                self.receiveNext(from: conn)
            case .failed, .cancelled:
                if self.activeConnection === conn {
                    self.activeConnection = nil
                    self.handshakeVerified = false
                    self.buffer.removeAll(keepingCapacity: false)
                    self.onBroadcastStateChange?(false)
                }
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private func receiveNext(from conn: NWConnection) {
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] data, _, isComplete, error in
            guard let self, self.activeConnection === conn else { return }
            if let data, !data.isEmpty {
                self.buffer.append(data)
                self.drainBuffer(conn)
            }
            if isComplete || error != nil {
                conn.cancel()
                return
            }
            self.receiveNext(from: conn)
        }
    }

    private func drainBuffer(_ conn: NWConnection) {
        if !handshakeVerified {
            guard buffer.count >= BroadcastSharedConfig.handshakePacketSize else { return }
            let hs = buffer.prefix(BroadcastSharedConfig.handshakePacketSize)
            if !BroadcastHandshake.decodeAndValidate(from: Data(hs), expectedToken: authToken) {
                conn.cancel()
                return
            }
            buffer.removeFirst(BroadcastSharedConfig.handshakePacketSize)
            handshakeVerified = true
            onBroadcastStateChange?(true)
        }

        while buffer.count >= BroadcastSharedConfig.frameHeaderSize {
            let headerData = Data(buffer.prefix(BroadcastSharedConfig.frameHeaderSize))
            guard let header = BroadcastFrameHeader.decode(from: headerData) else {
                conn.cancel()
                return
            }
            let totalNeeded = BroadcastSharedConfig.frameHeaderSize + Int(header.payloadLength)
            guard buffer.count >= totalNeeded else { return }

            let payloadStart = buffer.index(buffer.startIndex, offsetBy: BroadcastSharedConfig.frameHeaderSize)
            let payloadEnd = buffer.index(payloadStart, offsetBy: Int(header.payloadLength))
            let jpeg = Data(buffer[payloadStart..<payloadEnd])
            buffer.removeFirst(totalNeeded)

            let frame = ReceivedBroadcastFrame(
                jpegData: jpeg,
                width: Int(header.width),
                height: Int(header.height),
                nativeWidth: Int(header.nativeWidth),
                nativeHeight: Int(header.nativeHeight)
            )
            onFrame?(frame)
        }
    }
}
