import XCTest
@testable import DeskBridge

final class LegalConsentTests: XCTestCase {
    func testCanonicalTextMatchesTypeScriptAndRustSHA512() {
        let digest = LegalConsent.sha512Hex(Data(LegalConsent.canonicalText.utf8))
        XCTAssertEqual(digest, LegalConsent.documentSHA512)
    }

    func testCanonicalPayloadAndEcdsaP521SignVerifyRoundTrip() throws {
        let key = KeychainStore.getOrCreateLegalSigningKey()
        let stmt = LegalConsentStatement(
            consentType: "guest_eula",
            actorRole: "guest",
            actorEmail: nil,
            deviceId: "419802351",
            sessionCode: nil,
            appVersion: "2.0.0",
            clientTimestamp: 1_797_545_000_000,
            nonce: "deadbeefcafebabe1234567890abcdef"
        )
        let sub = try LegalConsent.signConsentStatement(privateKey: key, statement: stmt)
        XCTAssertEqual(sub.algorithm, "ECDSA-P521-SHA512")
        XCTAssertTrue(sub.canonicalPayload.contains("\"schema\":\"deskbridge-consent-v1\""))
        XCTAssertTrue(sub.canonicalPayload.contains("\"documentVersion\":\"\(LegalConsent.documentVersion)\""))
        XCTAssertTrue(sub.canonicalPayload.contains("\"clientPlatform\":\"darwin\""))
        XCTAssertTrue(sub.canonicalPayload.contains("\"actorEmail\":null"))
        XCTAssertTrue(sub.canonicalPayload.contains("\"sessionCode\":null"))
        XCTAssertTrue(sub.canonicalPayload.contains("\"deviceId\":\"419802351\""))

        let pubBytes = try XCTUnwrap(Data(base64URLEncoded: sub.clientPublicKey))
        let sigBytes = try XCTUnwrap(Data(base64URLEncoded: sub.clientSignature))
        XCTAssertEqual(pubBytes.count, 133)
        XCTAssertEqual(pubBytes.first, 0x04)
        XCTAssertEqual(sigBytes.count, 132)

        XCTAssertTrue(LegalConsent.verifySignedConsentLocally(sub))

        let tampered = SignedConsentSubmission(
            canonicalPayload: sub.canonicalPayload.replacingOccurrences(of: "419802351", with: "999999999"),
            algorithm: sub.algorithm,
            clientPublicKey: sub.clientPublicKey,
            clientSignature: sub.clientSignature
        )
        XCTAssertFalse(LegalConsent.verifySignedConsentLocally(tampered))
    }
}
