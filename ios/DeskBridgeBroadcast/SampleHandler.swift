import CoreGraphics
import CoreImage
import CoreVideo
import Foundation
import ImageIO
import Network
import ReplayKit
import UniformTypeIdentifiers

/// ReplayKit Broadcast Upload Extension.
/// Captures the full iOS/iPadOS screen (Settings, Home Screen, any app), scales & JPEG-encodes
/// strictly inside an autoreleasepool with zero frame queueing to stay well under iOS's 50 MB Jetsam limit,
/// and streams authenticated binary frames over loopback TCP to the main DeskBridge app.
final class SampleHandler: RPBroadcastSampleHandler {
    private let networkQueue = DispatchQueue(label: "com.kabronkline.deskbridge.broadcast.net", qos: .userInitiated)
    private let ciContext = CIContext(options: [.cacheIntermediates: false])

    private var connection: NWConnection?
    private var stopObserverToken: UUID?
    private var qualityObserverToken: UUID?

    private let stateLock = NSLock()
    private var isEncoding = false
    private var handshakeComplete = false
    private var lastFrameTimestamp: CFTimeInterval = 0
    private var cachedQuality = BroadcastQualitySpec.from(preset: "auto")

    override func broadcastStarted(withSetupInfo setupInfo: [String: NSObject]?) {
        let defaults = BroadcastSharedConfig.sharedDefaults
        defaults?.set(true, forKey: BroadcastSharedConfig.DefaultsKey.broadcastActive)
        defaults?.set(nil, forKey: BroadcastSharedConfig.DefaultsKey.lastError)

        let preset = defaults?.string(forKey: BroadcastSharedConfig.DefaultsKey.qualityPreset) ?? "auto"
        updateQuality(preset)

        stopObserverToken = DarwinNotificationHelper.shared.addObserver(
            for: BroadcastSharedConfig.DarwinNotification.stopRequest
        ) { [weak self] in
            self?.finishWithMessage("Screen sharing ended by DeskBridge.")
        }

        qualityObserverToken = DarwinNotificationHelper.shared.addObserver(
            for: BroadcastSharedConfig.DarwinNotification.qualityChanged
        ) { [weak self] in
            let nextPreset = BroadcastSharedConfig.sharedDefaults?.string(forKey: BroadcastSharedConfig.DefaultsKey.qualityPreset) ?? "auto"
            self?.updateQuality(nextPreset)
        }

        connectToHostApp()
        DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.broadcastStarted)
    }

    override func broadcastPaused() {
        DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.broadcastStopped)
    }

    override func broadcastResumed() {
        DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.broadcastStarted)
    }

    override func broadcastFinished() {
        if let token = stopObserverToken {
            DarwinNotificationHelper.shared.removeObserver(for: BroadcastSharedConfig.DarwinNotification.stopRequest, token: token)
            stopObserverToken = nil
        }
        if let token = qualityObserverToken {
            DarwinNotificationHelper.shared.removeObserver(for: BroadcastSharedConfig.DarwinNotification.qualityChanged, token: token)
            qualityObserverToken = nil
        }
        connection?.cancel()
        connection = nil

        stateLock.lock()
        handshakeComplete = false
        isEncoding = false
        stateLock.unlock()

        BroadcastSharedConfig.sharedDefaults?.set(false, forKey: BroadcastSharedConfig.DefaultsKey.broadcastActive)
        DarwinNotificationHelper.post(BroadcastSharedConfig.DarwinNotification.broadcastStopped)
    }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with sampleBufferType: RPSampleBufferType) {
        guard sampleBufferType == .video else { return }

        let now = CACurrentMediaTime()
        stateLock.lock()
        let ready = handshakeComplete
        let busy = isEncoding
        let quality = cachedQuality
        let elapsed = now - lastFrameTimestamp
        if !ready || busy || elapsed < quality.minFrameInterval {
            stateLock.unlock()
            return
        }
        isEncoding = true
        lastFrameTimestamp = now
        stateLock.unlock()

        var dispatchedSend = false
        autoreleasepool {
            guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else {
                return
            }

            let orientation = extractOrientation(from: sampleBuffer)
            var ciImage = CIImage(cvPixelBuffer: pixelBuffer)
            if orientation != .up {
                ciImage = ciImage.oriented(orientation)
            }

            let nativeWidth = max(1, Int(ciImage.extent.width.rounded()))
            let nativeHeight = max(1, Int(ciImage.extent.height.rounded()))
            let maxSide = max(nativeWidth, nativeHeight)
            let scale = (maxSide > quality.maxDim) ? CGFloat(quality.maxDim) / CGFloat(maxSide) : 1.0

            let scaledImage = (scale < 1.0)
                ? ciImage.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
                : ciImage

            // Ensure origin at (0, 0)
            let normalizedRect = CGRect(
                x: 0,
                y: 0,
                width: max(1, scaledImage.extent.width.rounded()),
                height: max(1, scaledImage.extent.height.rounded())
            )
            let originShift = CGAffineTransform(
                translationX: -scaledImage.extent.origin.x,
                y: -scaledImage.extent.origin.y
            )
            let renderImage = scaledImage.transformed(by: originShift)

            guard let cgImage = ciContext.createCGImage(renderImage, from: normalizedRect) else {
                return
            }

            let encodedW = cgImage.width
            let encodedH = cgImage.height

            guard var jpegData = encodeJPEG(cgImage: cgImage, quality: quality.jpegQuality) else {
                return
            }
            if jpegData.count > BroadcastSharedConfig.targetFramePayloadBytes {
                if let reencoded = encodeJPEG(cgImage: cgImage, quality: 0.35) {
                    jpegData = reencoded
                }
            }
            guard jpegData.count <= BroadcastSharedConfig.maxFramePayloadBytes,
                  let conn = self.connection else {
                return
            }

            let header = BroadcastFrameHeader(
                width: UInt32(encodedW),
                height: UInt32(encodedH),
                nativeWidth: UInt32(nativeWidth),
                nativeHeight: UInt32(nativeHeight),
                payloadLength: UInt32(jpegData.count)
            ).encode()

            var packet = Data(capacity: header.count + jpegData.count)
            packet.append(header)
            packet.append(jpegData)

            dispatchedSend = true
            conn.send(content: packet, completion: .contentProcessed { [weak self] error in
                guard let self else { return }
                self.stateLock.lock()
                self.isEncoding = false
                self.stateLock.unlock()
                if let error {
                    BroadcastSharedConfig.sharedDefaults?.set(error.localizedDescription, forKey: BroadcastSharedConfig.DefaultsKey.lastError)
                }
            })
        }

        if !dispatchedSend {
            stateLock.lock()
            isEncoding = false
            stateLock.unlock()
        }
    }

    private func updateQuality(_ preset: String) {
        stateLock.lock()
        cachedQuality = BroadcastQualitySpec.from(preset: preset)
        stateLock.unlock()
    }

    private func connectToHostApp() {
        guard let defaults = BroadcastSharedConfig.sharedDefaults else {
            finishWithMessage("App Group storage unavailable. Check signing capabilities.")
            return
        }
        let portValue = defaults.integer(forKey: BroadcastSharedConfig.DefaultsKey.ipcPort)
        guard portValue > 0, portValue <= Int(UInt16.max),
              let port = NWEndpoint.Port(rawValue: UInt16(portValue)),
              let tokenHex = defaults.string(forKey: BroadcastSharedConfig.DefaultsKey.ipcAuthTokenHex),
              let token = BroadcastSharedConfig.data(fromHex: tokenHex),
              let handshake = BroadcastHandshake.encode(token: token) else {
            finishWithMessage("Open DeskBridge and join an active support session before starting Screen Share.")
            return
        }

        let conn = NWConnection(host: NWEndpoint.Host.ipv4(.loopback), port: port, using: .tcp)
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                conn.send(content: handshake, completion: .contentProcessed { [weak self] err in
                    guard let self else { return }
                    if let err {
                        self.finishWithMessage("Failed to connect to DeskBridge app: \(err.localizedDescription)")
                        return
                    }
                    self.stateLock.lock()
                    self.handshakeComplete = true
                    self.stateLock.unlock()
                })
            case .failed(let err):
                self.finishWithMessage("Screen share link lost: \(err.localizedDescription)")
            case .cancelled:
                self.stateLock.lock()
                self.handshakeComplete = false
                self.stateLock.unlock()
            default:
                break
            }
        }
        self.connection = conn
        conn.start(queue: networkQueue)
    }

    private func extractOrientation(from sampleBuffer: CMSampleBuffer) -> CGImagePropertyOrientation {
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[CFString: Any]],
              let first = attachments.first,
              let raw = first[RPVideoSampleOrientationKey as CFString] as? UInt32,
              let orientation = CGImagePropertyOrientation(rawValue: raw) else {
            return .up
        }
        return orientation
    }

    private func encodeJPEG(cgImage: CGImage, quality: CGFloat) -> Data? {
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else {
            return nil
        }
        let options: [CFString: Any] = [
            kCGImageDestinationLossyCompressionQuality: quality,
        ]
        CGImageDestinationAddImage(dest, cgImage, options as CFDictionary)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return data as Data
    }

    private func finishWithMessage(_ message: String) {
        BroadcastSharedConfig.sharedDefaults?.set(message, forKey: BroadcastSharedConfig.DefaultsKey.lastError)
        let err = NSError(
            domain: "com.kabronkline.deskbridge.broadcast",
            code: 1,
            userInfo: [NSLocalizedDescriptionKey: message]
        )
        finishBroadcastWithError(err)
    }
}
