import CryptoKit
import Foundation
import Security

public enum E2eeErrorCode: Equatable, Sendable {
    case pskMismatch
    case invalidHello
    case awaitingKem
    case decryptFailed
    case replayDetected
    case notReady
}

public struct E2eeError: Error, LocalizedError, Equatable, Sendable {
    public let code: E2eeErrorCode
    public let message: String

    public init(code: E2eeErrorCode, message: String) {
        self.code = code
        self.message = message
    }

    public var errorDescription: String? { message }
}

public struct E2eeVerifiedState: Equatable, Sendable {
    public let suite: String
    public let pskBound: Bool
    public let sasCode: String
    public let sasEmojis: [String]
    public let sasLabels: [String]
    public let fingerprintHex: String
    public let peerEpoch: Int64
    public let localEpoch: Int64
    public let replyHello: E2eeHelloMessage?

    public var sasDisplayLine: String {
        sasEmojis.joined(separator: " ") + "  ·  " + sasCode
    }
}

/// Stateful peer-to-peer hybrid post-quantum E2EE engine implementing exact DeskBridge-E2EE-v2 parity
/// (`ML-KEM-1024 + ECDH P-521 + HKDF-SHA-512 + AES-256-GCM`) with `packages/protocol/src/e2ee.ts`
/// and `desktop/src/e2ee.rs`.
public final class E2eePeerSession {
    public static let protocolVersion = 2
    public static let suiteId = "ML-KEM-1024+ECDH-P521+HKDF-SHA512+AES-256-GCM"
    public static let replayWindowSize: Int64 = 1024
    private static let replayWindowWords = Int(replayWindowSize) / 32

    private static let crockford32: [Character] = Array("23456789ABCDEFGHJKLMNPQRSTUVWXYZ")
    private static let sasSymbols: [(emoji: String, label: String)] = [
        ("🦊", "Fox"),
        ("🧭", "Compass"),
        ("🌲", "Pine"),
        ("🔑", "Key"),
        ("🦅", "Eagle"),
        ("🌊", "Wave"),
        ("🔥", "Flame"),
        ("⭐", "Star"),
        ("🐳", "Whale"),
        ("🍀", "Clover"),
        ("⚡", "Bolt"),
        ("🌙", "Moon"),
        ("🛡️", "Shield"),
        ("🐢", "Turtle"),
        ("🏔️", "Peak"),
        ("🦉", "Owl"),
        ("🌸", "Bloom"),
        ("🚀", "Rocket"),
        ("🔔", "Bell"),
        ("💎", "Gem"),
        ("🐙", "Octopus"),
        ("🌻", "Sun"),
        ("⚓", "Anchor"),
        ("🦋", "Moth"),
        ("🌵", "Cactus"),
        ("🐝", "Bee"),
        ("🎵", "Note"),
        ("🍄", "Shroom"),
        ("🦁", "Lion"),
        ("⛄", "Snow"),
        ("🪶", "Feather"),
        ("🌀", "Spiral"),
    ]

    public let code: String
    public let role: String
    public let epoch: Int64

    private let pskBytes: Data?
    private var privateKey: P521.KeyAgreement.PrivateKey?
    private var pqSecretKey: Data?
    private var localHello: E2eeHelloMessage?
    private var peerEpoch: Int64 = 0
    private var sendKey: SymmetricKey?
    private var recvKey: SymmetricKey?
    private var sendIvPrefix: [UInt8] = [0, 0, 0, 0]
    private var recvIvPrefix: [UInt8] = [0, 0, 0, 0]
    private var verifiedState: E2eeVerifiedState?
    private var sendSeq: Int64 = 0
    private var highestRecvSeq: Int64 = 0
    private var recvBitmap = [UInt32](repeating: 0, count: replayWindowWords)
    private var completedPeerKeys = Set<String>()
    private var ready = false

    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    public init(code: String, role: String, psk: String? = nil, epoch: Int64) {
        self.code = CodeUtils.normalizeSessionCode(code)
        self.role = role
        self.epoch = epoch
        if let psk, Self.isValidSessionPsk(psk) {
            self.pskBytes = Data(base64URLEncoded: psk.trimmingCharacters(in: .whitespacesAndNewlines))
        } else {
            self.pskBytes = nil
        }
    }

    public var hasPsk: Bool { pskBytes != nil }
    public var isReady: Bool { ready }
    public var currentPeerEpoch: Int64 { peerEpoch }
    public var currentVerifiedState: E2eeVerifiedState? { verifiedState }

    // MARK: - Static Utilities

    public static func generateInitialEpoch() -> Int64 {
        let ms = Int64(Date().timeIntervalSince1970 * 1000)
        return (ms % 1_000_000_000) + 1000
    }

    public static func randomBytes(count: Int) -> Data {
        var bytes = [UInt8](repeating: 0, count: count)
        let status = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
        precondition(status == errSecSuccess, "SecRandomCopyBytes failed with status \(status)")
        return Data(bytes)
    }

    public static func generateSessionPsk() -> String {
        randomBytes(count: 32).base64URLEncodedString()
    }

    public static func isValidSessionPsk(_ raw: String?) -> Bool {
        guard let raw else { return false }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (22...86).contains(trimmed.count) else { return false }
        let allowed = trimmed.utf8.allSatisfy { b in
            (b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122) || b == 95 || b == 45
        }
        guard allowed, let bytes = Data(base64URLEncoded: trimmed) else { return false }
        return (16...64).contains(bytes.count)
    }

    public static func deriveUnattendedAuthSecret(deviceId: String, passcode: String) -> String {
        let cleanId = CodeUtils.normalizeDeviceId(deviceId)
        let payload = Data("DeskBridge-DeviceAuth-v2|\(cleanId)|\(passcode)".utf8)
        let digest = SHA512.hash(data: payload)
        return Data(digest).base64URLEncodedString()
    }

    public static func deriveUnattendedE2eePsk(deviceId: String, passcode: String) -> String {
        let cleanId = CodeUtils.normalizeDeviceId(deviceId)
        let payload = Data("DeskBridge-DeviceE2EE-v2|\(cleanId)|\(passcode)".utf8)
        let digest = SHA512.hash(data: payload)
        return Data(digest).base64URLEncodedString()
    }

    // MARK: - Handshake

    public func createHello() -> E2eeHelloMessage {
        let priv = P521.KeyAgreement.PrivateKey()
        let pubBytes = priv.publicKey.x963Representation // 133 bytes uncompressed (0x04 || X(66) || Y(66))
        let nonceBytes = Self.randomBytes(count: 16)

        var pqPubB64: String? = nil
        if role == "guest" {
            let kp = MLKem1024.generateKeyPair()
            self.pqSecretKey = kp.secretKey
            pqPubB64 = kp.publicKey.base64URLEncodedString()
        } else {
            self.pqSecretKey = nil
        }

        let hello = E2eeHelloMessage(
            version: Self.protocolVersion,
            suite: Self.suiteId,
            role: role,
            publicKey: pubBytes.base64URLEncodedString(),
            pqPublicKey: pqPubB64,
            nonce: nonceBytes.base64URLEncodedString(),
            hasPsk: pskBytes != nil,
            epoch: epoch
        )
        self.privateKey = priv
        self.localHello = hello
        return hello
    }

    /// Deterministic test hook for cross-language Node/Rust vector verification.
    internal func createHelloForTesting(
        privateScalarBase64URL: String,
        pqSeedBase64URL: String? = nil,
        nonceBase64URL: String
    ) throws -> E2eeHelloMessage {
        guard let rawD = Data(base64URLEncoded: privateScalarBase64URL) else {
            throw E2eeError(code: .invalidHello, message: "Invalid test P-521 private scalar")
        }
        let priv = try P521.KeyAgreement.PrivateKey(rawRepresentation: rawD)
        let pubBytes = priv.publicKey.x963Representation

        var pqPubB64: String? = nil
        if role == "guest" {
            let kp: MLKem1024.KeyPair
            if let pqSeedBase64URL {
                guard let seed = Data(base64URLEncoded: pqSeedBase64URL) else {
                    throw E2eeError(code: .invalidHello, message: "Invalid test ML-KEM-1024 seed")
                }
                kp = try MLKem1024.generateKeyPair(seed: seed)
            } else {
                kp = MLKem1024.generateKeyPair()
            }
            self.pqSecretKey = kp.secretKey
            pqPubB64 = kp.publicKey.base64URLEncodedString()
        } else {
            self.pqSecretKey = nil
        }

        let hello = E2eeHelloMessage(
            version: Self.protocolVersion,
            suite: Self.suiteId,
            role: role,
            publicKey: pubBytes.base64URLEncodedString(),
            pqPublicKey: pqPubB64,
            nonce: nonceBase64URL,
            hasPsk: pskBytes != nil,
            epoch: epoch
        )
        self.privateKey = priv
        self.localHello = hello
        return hello
    }

    @discardableResult
    public func completeHandshake(_ peerHello: E2eeHelloMessage) throws -> E2eeVerifiedState {
        if ready {
            throw E2eeError(
                code: .invalidHello,
                message: "Handshake already completed; use rekeyForPeerHello for peer key rotation"
            )
        }
        return try deriveSessionKeys(peerHello)
    }

    @discardableResult
    public func rekeyForPeerHello(_ peerHello: E2eeHelloMessage) throws -> E2eeVerifiedState {
        try deriveSessionKeys(peerHello)
    }

    private func deriveSessionKeys(_ peerHello: E2eeHelloMessage) throws -> E2eeVerifiedState {
        guard let priv = privateKey, let local = localHello else {
            throw E2eeError(code: .notReady, message: "Local E2EE hello must be created before completing handshake")
        }

        let expectedPeerRole = (role == "technician") ? "guest" : "technician"
        guard peerHello.version == Self.protocolVersion,
              peerHello.role == expectedPeerRole,
              peerHello.epoch >= 1 else {
            throw E2eeError(code: .invalidHello, message: "Unsupported or malformed peer E2EE handshake (DeskBridge-E2EE-v2 required)")
        }
        if let suite = peerHello.suite, suite != Self.suiteId {
            throw E2eeError(code: .invalidHello, message: "Unsupported peer E2EE suite: \(suite)")
        }
        if peerHello.publicKey == local.publicKey {
            throw E2eeError(code: .invalidHello, message: "Reflected local E2EE public key rejected")
        }

        guard let peerPubBytes = Data(base64URLEncoded: peerHello.publicKey),
              let peerNonceBytes = Data(base64URLEncoded: peerHello.nonce) else {
            throw E2eeError(code: .invalidHello, message: "Invalid Base64URL encoding in peer E2EE hello")
        }

        guard peerPubBytes.count == 133, peerPubBytes.first == 0x04, peerNonceBytes.count == 16 else {
            throw E2eeError(code: .invalidHello, message: "Invalid ECDH P-521 public key or nonce size")
        }

        let localHasPsk = (pskBytes != nil)
        if localHasPsk != peerHello.hasPsk {
            throw E2eeError(
                code: .pskMismatch,
                message: localHasPsk
                    ? "Peer connected without the link security key (#k=). Refusing silent downgrade."
                    : "Technician link requires a security key (#k=). Use the full invite link or switch to SAS verification."
            )
        }

        if role == "guest" {
            let targetsMe = peerHello.pqCiphertext != nil
                && peerHello.pqTargetEpoch == epoch
                && peerHello.pqTargetPublicKey == local.publicKey
            if !targetsMe {
                throw E2eeError(
                    code: .awaitingKem,
                    message: "Awaiting Technician ML-KEM-1024 encapsulation for current Guest epoch"
                )
            }
        }

        let replayId: String
        if role == "technician" {
            replayId = "\(peerHello.publicKey)|\(peerHello.pqPublicKey ?? "")"
        } else {
            replayId = "\(peerHello.publicKey)|\(peerHello.pqCiphertext ?? "")"
        }
        if completedPeerKeys.contains(replayId) {
            throw E2eeError(code: .invalidHello, message: "Replayed peer E2EE handshake rejected")
        }

        let peerPub: P521.KeyAgreement.PublicKey
        do {
            peerPub = try P521.KeyAgreement.PublicKey(x963Representation: peerPubBytes)
        } catch {
            throw E2eeError(code: .invalidHello, message: "Rejected invalid ECDH P-521 curve point")
        }

        var pqSharedSecret: Data
        let pqPublicKeyB64: String
        let pqCiphertextB64: String
        var replyHello: E2eeHelloMessage? = nil

        if role == "technician" {
            guard let guestPqPubB64 = peerHello.pqPublicKey,
                  let guestPqPubBytes = Data(base64URLEncoded: guestPqPubB64),
                  guestPqPubBytes.count == MLKem1024.publicKeyBytes else {
                throw E2eeError(code: .invalidHello, message: "Guest hello missing or invalid ML-KEM-1024 public key")
            }
            let encap: MLKem1024.EncapsulationResult
            do {
                encap = try MLKem1024.encapsulate(publicKey: guestPqPubBytes)
            } catch {
                throw E2eeError(code: .invalidHello, message: "Rejected invalid ML-KEM-1024 public key")
            }
            pqSharedSecret = encap.sharedSecret
            pqPublicKeyB64 = guestPqPubB64
            pqCiphertextB64 = encap.ciphertext.base64URLEncodedString()
            replyHello = E2eeHelloMessage(
                version: local.version,
                suite: local.suite,
                role: local.role,
                publicKey: local.publicKey,
                pqPublicKey: nil,
                pqCiphertext: pqCiphertextB64,
                pqTargetEpoch: peerHello.epoch,
                pqTargetPublicKey: peerHello.publicKey,
                nonce: local.nonce,
                hasPsk: local.hasPsk,
                epoch: local.epoch
            )
        } else {
            guard let dk = pqSecretKey, let localPqPub = local.pqPublicKey else {
                throw E2eeError(code: .notReady, message: "Guest ML-KEM-1024 decapsulation key missing")
            }
            guard let ctB64 = peerHello.pqCiphertext,
                  let ctBytes = Data(base64URLEncoded: ctB64),
                  ctBytes.count == MLKem1024.ciphertextBytes else {
                throw E2eeError(code: .invalidHello, message: "Technician hello has invalid ML-KEM-1024 ciphertext")
            }
            do {
                pqSharedSecret = try MLKem1024.decapsulate(ciphertext: ctBytes, secretKey: dk)
            } catch {
                throw E2eeError(code: .invalidHello, message: "ML-KEM-1024 decapsulation failed")
            }
            pqPublicKeyB64 = localPqPub
            pqCiphertextB64 = ctB64
        }

        let sharedSecret = try priv.sharedSecretFromKeyAgreement(with: peerPub)
        var ecdhBytes = sharedSecret.withUnsafeBytes { Data($0) }

        let (techHello, guestHello) = (role == "technician") ? (local, peerHello) : (peerHello, local)
        let transcript = [
            "DeskBridge-E2EE-v2",
            Self.suiteId,
            code,
            techHello.publicKey,
            techHello.nonce,
            String(techHello.epoch),
            guestHello.publicKey,
            pqPublicKeyB64,
            guestHello.nonce,
            String(guestHello.epoch),
            pqCiphertextB64,
            localHasPsk ? "psk" : "sas",
        ].joined(separator: "|")

        let transcriptHash = Data(SHA512.hash(data: Data(transcript.utf8)))

        var ikm = Data(capacity: pqSharedSecret.count + ecdhBytes.count + (pskBytes?.count ?? 0))
        ikm.append(pqSharedSecret)
        ikm.append(ecdhBytes)
        if let pskBytes {
            ikm.append(pskBytes)
        }

        let inputKey = SymmetricKey(data: ikm)
        let techToGuestKey = HKDF<SHA512>.deriveKey(
            inputKeyMaterial: inputKey,
            salt: transcriptHash,
            info: Data("DeskBridge-v2|key|tech-to-guest".utf8),
            outputByteCount: 32
        )
        let guestToTechKey = HKDF<SHA512>.deriveKey(
            inputKeyMaterial: inputKey,
            salt: transcriptHash,
            info: Data("DeskBridge-v2|key|guest-to-tech".utf8),
            outputByteCount: 32
        )
        let ivPrefixesKey = HKDF<SHA512>.deriveKey(
            inputKeyMaterial: inputKey,
            salt: transcriptHash,
            info: Data("DeskBridge-v2|iv-prefixes".utf8),
            outputByteCount: 8
        )
        let sasKey = HKDF<SHA512>.deriveKey(
            inputKeyMaterial: inputKey,
            salt: transcriptHash,
            info: Data("DeskBridge-v2|sas".utf8),
            outputByteCount: 16
        )

        // Zero raw secret buffers
        pqSharedSecret.resetBytes(in: 0..<pqSharedSecret.count)
        ecdhBytes.resetBytes(in: 0..<ecdhBytes.count)
        ikm.resetBytes(in: 0..<ikm.count)

        let ivPrefixes = ivPrefixesKey.withUnsafeBytes { Array($0) }
        let techIv = Array(ivPrefixes[0..<4])
        let guestIv = Array(ivPrefixes[4..<8])
        let sasBytes = sasKey.withUnsafeBytes { Array($0) }

        if role == "technician" {
            sendKey = techToGuestKey
            recvKey = guestToTechKey
            sendIvPrefix = techIv
            recvIvPrefix = guestIv
        } else {
            sendKey = guestToTechKey
            recvKey = techToGuestKey
            sendIvPrefix = guestIv
            recvIvPrefix = techIv
        }

        peerEpoch = peerHello.epoch
        sendSeq = 0
        highestRecvSeq = 0
        recvBitmap = [UInt32](repeating: 0, count: Self.replayWindowWords)
        completedPeerKeys.insert(replayId)
        ready = true

        let state = Self.buildSas(
            sasBytes: sasBytes,
            transcriptHash: transcriptHash,
            pskBound: localHasPsk,
            peerEpoch: peerHello.epoch,
            localEpoch: epoch,
            replyHello: replyHello
        )
        verifiedState = state
        return state
    }

    private static func buildSas(
        sasBytes: [UInt8],
        transcriptHash: Data,
        pskBound: Bool,
        peerEpoch: Int64,
        localEpoch: Int64,
        replyHello: E2eeHelloMessage?
    ) -> E2eeVerifiedState {
        let val32: UInt32 =
            (UInt32(sasBytes[0]) << 24) |
            (UInt32(sasBytes[1]) << 16) |
            (UInt32(sasBytes[2]) << 8) |
            UInt32(sasBytes[3])

        var codeChars = ""
        codeChars.reserveCapacity(6)
        for i in 0..<6 {
            let idx = Int((val32 >> UInt32(i * 5)) & 0x1f)
            codeChars.append(crockford32[idx])
        }
        let split = codeChars.index(codeChars.startIndex, offsetBy: 3)
        let sasCode = "\(codeChars[..<split])-\(codeChars[split...])"

        let sym32: UInt32 =
            (UInt32(sasBytes[4]) << 24) |
            (UInt32(sasBytes[5]) << 16) |
            (UInt32(sasBytes[6]) << 8) |
            UInt32(sasBytes[7])

        var emojis: [String] = []
        var labels: [String] = []
        for i in 0..<4 {
            let entry = sasSymbols[Int((sym32 >> UInt32(i * 5)) & 0x1f)]
            emojis.append(entry.emoji)
            labels.append(entry.label)
        }

        let fpHex = transcriptHash.prefix(8).map { String(format: "%02X", $0) }.joined()
        return E2eeVerifiedState(
            suite: Self.suiteId,
            pskBound: pskBound,
            sasCode: sasCode,
            sasEmojis: emojis,
            sasLabels: labels,
            fingerprintHex: fpHex,
            peerEpoch: peerEpoch,
            localEpoch: localEpoch,
            replyHello: replyHello
        )
    }

    // MARK: - Encryption / Decryption

    public func encrypt(_ msg: WireMessage) throws -> E2eeFrameMessage {
        guard ready, let key = sendKey else {
            throw E2eeError(code: .notReady, message: "Cannot encrypt before E2EE handshake completes")
        }
        sendSeq += 1
        let seq = sendSeq
        let iv = Self.makeNonceBytes(prefix: sendIvPrefix, seq: UInt64(seq))
        let nonce = try AES.GCM.Nonce(data: iv)
        let aad = Data("DeskBridge-v2|\(code)|\(role)|\(epoch)|\(peerEpoch)|\(seq)".utf8)
        let plaintext = try encoder.encode(msg)
        let sealed = try AES.GCM.seal(plaintext, using: key, nonce: nonce, authenticating: aad)
        var combined = Data(capacity: sealed.ciphertext.count + sealed.tag.count)
        combined.append(sealed.ciphertext)
        combined.append(sealed.tag)
        return E2eeFrameMessage(
            epoch: epoch,
            peerEpoch: peerEpoch,
            seq: seq,
            ct: combined.base64URLEncodedString()
        )
    }

    public func decrypt(_ frame: E2eeFrameMessage) throws -> WireMessage {
        guard ready, let key = recvKey else {
            throw E2eeError(code: .notReady, message: "Cannot decrypt before E2EE handshake completes")
        }
        guard frame.epoch == peerEpoch, frame.peerEpoch == epoch, frame.seq >= 1 else {
            throw E2eeError(code: .decryptFailed, message: "Invalid E2EE frame header or epoch mismatch")
        }
        if isReplay(seq: frame.seq) {
            throw E2eeError(
                code: .replayDetected,
                message: "Rejected replayed or expired E2EE frame seq=\(frame.seq) (highest=\(highestRecvSeq))"
            )
        }
        guard let combined = Data(base64URLEncoded: frame.ct), combined.count >= 16 else {
            throw E2eeError(code: .decryptFailed, message: "Invalid Base64URL ciphertext in E2EE frame")
        }

        let peerRole = (role == "technician") ? "guest" : "technician"
        let iv = Self.makeNonceBytes(prefix: recvIvPrefix, seq: UInt64(frame.seq))
        let aad = Data("DeskBridge-v2|\(code)|\(peerRole)|\(peerEpoch)|\(epoch)|\(frame.seq)".utf8)

        let ctSlice = combined.prefix(combined.count - 16)
        let tagSlice = combined.suffix(16)

        let plaintext: Data
        do {
            let box = try AES.GCM.SealedBox(
                nonce: AES.GCM.Nonce(data: iv),
                ciphertext: ctSlice,
                tag: tagSlice
            )
            plaintext = try AES.GCM.open(box, using: key, authenticating: aad)
        } catch {
            throw E2eeError(
                code: .decryptFailed,
                message: "E2EE authentication tag verification failed (tampered frame or wrong security key)"
            )
        }

        markReceived(seq: frame.seq)
        do {
            return try decoder.decode(WireMessage.self, from: plaintext)
        } catch {
            throw E2eeError(code: .decryptFailed, message: "Invalid decrypted JSON payload: \(error.localizedDescription)")
        }
    }

    private static func makeNonceBytes(prefix: [UInt8], seq: UInt64) -> [UInt8] {
        var iv = [UInt8](repeating: 0, count: 12)
        for i in 0..<4 { iv[i] = prefix[i] }
        var be = seq.bigEndian
        withUnsafeBytes(of: &be) { ptr in
            for i in 0..<8 { iv[4 + i] = ptr[i] }
        }
        return iv
    }

    private func isReplay(seq: Int64) -> Bool {
        if seq > highestRecvSeq { return false }
        let diff = highestRecvSeq - seq
        if diff >= Self.replayWindowSize { return true }
        let wordIdx = Int(diff >> 5)
        let bitIdx = UInt32(diff & 31)
        return (recvBitmap[wordIdx] & (UInt32(1) << bitIdx)) != 0
    }

    private func markReceived(seq: Int64) {
        if seq > highestRecvSeq {
            let shift = seq - highestRecvSeq
            if shift >= Self.replayWindowSize {
                recvBitmap = [UInt32](repeating: 0, count: Self.replayWindowWords)
            } else {
                let wordShift = Int(shift >> 5)
                let bitShift = UInt32(shift & 31)
                for w in stride(from: Self.replayWindowWords - 1, through: 0, by: -1) {
                    if w < wordShift {
                        recvBitmap[w] = 0
                    } else {
                        let src = w - wordShift
                        if bitShift == 0 {
                            recvBitmap[w] = recvBitmap[src]
                        } else {
                            let carry: UInt32 = src > 0 ? (recvBitmap[src - 1] >> (32 - bitShift)) : 0
                            recvBitmap[w] = (recvBitmap[src] << bitShift) | carry
                        }
                    }
                }
            }
            highestRecvSeq = seq
            recvBitmap[0] |= 1
            return
        }

        let diff = highestRecvSeq - seq
        if diff < Self.replayWindowSize {
            let wordIdx = Int(diff >> 5)
            let bitIdx = UInt32(diff & 31)
            recvBitmap[wordIdx] |= (UInt32(1) << bitIdx)
        }
    }
}
