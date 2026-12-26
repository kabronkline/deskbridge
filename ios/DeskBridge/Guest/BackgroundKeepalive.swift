import AVFoundation
import Foundation

/// Minimal silent audio keepalive used strictly while a Guest screen-sharing session is active
/// so iOS does not suspend the WebSocket tunnel, loopback IPC server, or PiP guidance HUD
/// when the Guest switches into Settings or another app.
public final class BackgroundKeepalive {
    private var player: AVAudioPlayer?
    private var running = false

    public init() {}

    public func start() {
        guard !running else { return }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .default, options: [.mixWithOthers])
            try session.setActive(true)

            let wav = Self.makeSilentWavData(durationSeconds: 1.0, sampleRate: 8000)
            let player = try AVAudioPlayer(data: wav)
            player.numberOfLoops = -1
            player.volume = 0.0
            player.prepareToPlay()
            player.play()
            self.player = player
            self.running = true
        } catch {
            // Non-fatal on environments without audio output (e.g., headless CI simulators)
        }
    }

    public func stop() {
        guard running else { return }
        player?.stop()
        player = nil
        running = false
        try? AVAudioSession.sharedInstance().setActive(false, options: [.notifyOthersOnDeactivation])
    }

    private static func makeSilentWavData(durationSeconds: Double, sampleRate: UInt32) -> Data {
        let numSamples = Int(Double(sampleRate) * durationSeconds)
        let bytesPerSample: UInt16 = 2
        let numChannels: UInt16 = 1
        let dataSize = UInt32(numSamples * Int(bytesPerSample) * Int(numChannels))
        let byteRate = sampleRate * UInt32(numChannels) * UInt32(bytesPerSample)
        let blockAlign = numChannels * bytesPerSample

        var data = Data()
        data.append(contentsOf: "RIFF".utf8)
        data.appendLE(UInt32(36) + dataSize)
        data.append(contentsOf: "WAVE".utf8)
        data.append(contentsOf: "fmt ".utf8)
        data.appendLE(UInt32(16))
        data.appendLE(UInt16(1)) // PCM
        data.appendLE(numChannels)
        data.appendLE(sampleRate)
        data.appendLE(byteRate)
        data.appendLE(blockAlign)
        data.appendLE(bytesPerSample * 8)
        data.append(contentsOf: "data".utf8)
        data.appendLE(dataSize)
        data.append(Data(count: Int(dataSize)))
        return data
    }
}

private extension Data {
    mutating func appendLE(_ v: UInt32) {
        var le = v.littleEndian
        Swift.withUnsafeBytes(of: &le) { append(contentsOf: $0) }
    }
    mutating func appendLE(_ v: UInt16) {
        var le = v.littleEndian
        Swift.withUnsafeBytes(of: &le) { append(contentsOf: $0) }
    }
}
