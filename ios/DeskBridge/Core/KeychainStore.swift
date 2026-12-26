import CryptoKit
import Foundation
import Security

public enum KeychainStore {
    private static let service = "com.kabronkline.deskbridge.keychain"

    public enum Key: String {
        case technicianToken = "technician_token"
        case legalSigningKeyRaw = "legal_signing_key_raw"
        case guestDeviceId = "guest_device_id"
    }

    public static func getData(for key: Key) -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else { return nil }
        return result as? Data
    }

    @discardableResult
    public static func setData(_ data: Data, for key: Key) -> Bool {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue,
        ]
        let attributes: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        let updateStatus = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if updateStatus == errSecSuccess {
            return true
        }
        var addQuery = query
        attributes.forEach { addQuery[$0.key] = $0.value }
        return SecItemAdd(addQuery as CFDictionary, nil) == errSecSuccess
    }

    public static func remove(_ key: Key) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue,
        ]
        SecItemDelete(query as CFDictionary)
    }

    public static func getString(for key: Key) -> String? {
        guard let data = getData(for: key) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    @discardableResult
    public static func setString(_ value: String, for key: Key) -> Bool {
        setData(Data(value.utf8), for: key)
    }

    /// Persistent ECDSA P-521 (SHA-512) signing key for cryptographic non-repudiation consent proofs.
    /// Automatically rotates legacy 32-byte P-256 keys to a fresh 66-byte P-521 key.
    public static func getOrCreateLegalSigningKey() -> P521.Signing.PrivateKey {
        if let raw = getData(for: .legalSigningKeyRaw),
           raw.count == 66,
           let existing = try? P521.Signing.PrivateKey(rawRepresentation: raw) {
            return existing
        }
        let fresh = P521.Signing.PrivateKey()
        setData(fresh.rawRepresentation, for: .legalSigningKeyRaw)
        return fresh
    }

    /// Persistent random 9-digit identifier for this iOS/iPadOS device.
    public static func getOrCreateGuestDeviceId() -> String {
        if let existing = getString(for: .guestDeviceId),
           CodeUtils.normalizeDeviceId(existing).count == 9 {
            return CodeUtils.normalizeDeviceId(existing)
        }
        let bytes = E2eePeerSession.randomBytes(count: 8)
        let num = bytes.withUnsafeBytes { $0.load(as: UInt64.self) }
        let nineDigits = String(100_000_000 + (num % 900_000_000))
        setString(nineDigits, for: .guestDeviceId)
        return nineDigits
    }
}
