import CryptoKit
import Foundation

public struct LegalSection: Identifiable, Sendable {
    public let id: String
    public let title: String
    public let summary: String
    public let body: String
}

/// Canonical DeskBridge Legal Agreement & ECDSA P-521 (SHA-512) non-repudiation signing.
/// Text MUST stay byte-for-byte identical to `packages/protocol/src/legal.ts` so the SHA-512 digest matches.
public enum LegalConsent {
    public static let documentVersion = "2026-12-24.v2"
    public static let effectiveDate = "December 24, 2026"
    public static let documentSHA512 = "b3ba7a6437072e0cff6be8c567ba9e933670e746996b8f5a79eddd07f6462c22316f425fd2907ee8cd3645e446e36bc97cb6b18c1a95a38c17a777b78d1eacdc"

    public static let requiredClauses: [String] = [
        "terms_and_eula",
        "authorized_access_representation",
        "no_warranty_as_is",
        "liability_release_and_indemnification",
        "privacy_zero_knowledge",
    ]

    public static let sections: [LegalSection] = [
        LegalSection(
            id: "terms_and_eula",
            title: "1. End User License Agreement (EULA) & Terms of Service",
            summary: "Revocable license to use DeskBridge software and edge relay strictly for lawful remote support.",
            body: [
                "By accessing support.kabronkline.com, signing in as a Technician, joining a session as a Guest, or installing, running, or connecting the DeskBridge desktop client or services (\"DeskBridge\" or the \"Service\"), you (\"User\") enter into a binding legal agreement with Kabron Kline and the authors, contributors, maintainers, and operators of DeskBridge (\"Authors\").",
                "Subject to full compliance with this Agreement, the Authors grant you a limited, non-exclusive, non-transferable, revocable license to use DeskBridge solely for lawful remote technical support and administration of systems you own or have explicit authorization to access.",
                "Free Technician accounts include up to 10 remote support sessions per calendar month. DeskBridge Pro subscriptions are optional ($10.00 USD/year for unlimited sessions and 1-year searchable metadata history). Features, quotas, and availability may change or terminate at any time without notice.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "authorized_access_representation",
            title: "2. Authorized Access Representation & Prohibited Conduct",
            summary: "You warrant documented owner authorization for every device accessed and prohibit unlawful use.",
            body: [
                "You expressly represent and warrant that: (a) you are the legal owner or authorized administrator of any computer on which you install DeskBridge, enable Unattended Access, or register a DeskBridge Windows System Service, OR you hold explicit, verifiable prior authorization from the computer owner before initiating or consenting to any remote support session; (b) all device passcodes, invite keys, API tokens, and OAuth credentials remain your sole responsibility; and (c) you will not use DeskBridge for unauthorized surveillance, unauthorized system access, malware distribution, extortion, harassment, or any act violating applicable local, state, federal, or international computer-crime statutes.",
                "Unattended Access and Windows Service modes grant elevated, pre-login, lock-screen, and UAC-capable remote access using credentials stored locally on the host computer. Enabling unattended access is exclusively at the device owner/operator election and risk.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "no_warranty_as_is",
            title: "3. Complete Disclaimer of Warranties (\"AS IS\" & \"AS AVAILABLE\")",
            summary: "Software and relay infrastructure are provided strictly AS-IS with zero express or implied warranties.",
            body: [
                "DESKBRIDGE SOFTWARE, SOURCE CODE, WEBSITES, EDGE RELAYS, TURN/P2P TRANSPORT, APIS, AND DOCUMENTATION ARE PROVIDED STRICTLY \"AS IS\" AND \"AS AVAILABLE\", WITH ALL FAULTS AND WITHOUT WARRANTY OF ANY KIND.",
                "TO THE MAXIMUM EXTENT PERMITTED BY APPLICABLE LAW, THE AUTHORS EXPRESSLY DISCLAIM ALL WARRANTIES AND CONDITIONS, WHETHER EXPRESS, IMPLIED, STATUTORY, OR OTHERWISE, INCLUDING WITHOUT LIMITATION ANY IMPLIED WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE, TITLE, NON-INFRINGEMENT, QUIET ENJOYMENT, SYSTEM INTEGRATION, ACCURACY, UNINTERRUPTED SERVICE, DATA INTEGRITY, OR FREEDOM FROM DEFECTS, BUGS, OR VULNERABILITIES.",
                "NO ADVICE OR INFORMATION OBTAINED FROM THE AUTHORS OR THROUGH DESKBRIDGE CREATES ANY WARRANTY NOT EXPRESSLY STATED HEREIN.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "liability_release_and_indemnification",
            title: "4. Complete Release of Liability, Waiver of Claims & Indemnification",
            summary: "Full release of the Authors from all damages and mandatory user indemnification/hold-harmless obligations.",
            body: [
                "A. COMPLETE RELEASE & WAIVER OF LIABILITY: TO THE FULLEST EXTENT PERMITTED BY APPLICABLE LAW, YOU HEREBY IRREVOCABLY RELEASE, WAIVE, DISCHARGE, AND COVENANT NOT TO SUE THE AUTHORS, DEVELOPERS, CONTRIBUTORS, MAINTAINERS, LICENSORS, AND OPERATORS OF DESKBRIDGE FROM ANY AND ALL CLAIMS, DEMANDS, CAUSES OF ACTION, LOSSES, DAMAGES, COSTS, OR LIABILITIES OF ANY NATURE WHATSOEVER (WHETHER IN CONTRACT, TORT, NEGLIGENCE, STRICT LIABILITY, STATUTE, OR EQUITY), INCLUDING ANY DIRECT, INDIRECT, INCIDENTAL, CONSEQUENTIAL, SPECIAL, EXEMPLARY, OR PUNITIVE DAMAGES, LOSS OF DATA, CORRUPTION OF FILES OR OPERATING SYSTEMS, HARDWARE FAILURE, BUSINESS INTERRUPTION, LOST PROFITS, REPUTATIONAL HARM, SECURITY BREACH, OR ANY ACTION OR OMISSION OF ANY TECHNICIAN, GUEST, AI AGENT, OR THIRD PARTY ARISING OUT OF OR RELATING TO YOUR USE OF OR INABILITY TO USE DESKBRIDGE.",
                "B. MAXIMUM AGGREGATE LIABILITY CAP: IN ANY JURISDICTION WHERE A COMPLETE EXCLUSION OF LIABILITY IS NOT LEGALLY ENFORCEABLE, THE AUTHORS TOTAL CUMULATIVE LIABILITY FOR ALL CLAIMS COMBINED SHALL NOT EXCEED THE LESSER OF: (I) ZERO DOLLARS ($0.00 USD) FOR FREE USERS OR GUESTS, OR (II) THE ACTUAL FEES PAID BY YOU TO DESKBRIDGE IN THE TWELVE (12) MONTHS IMMEDIATELY PRECEDING THE EVENT GIVING RISE TO LIABILITY (MAXIMUM $10.00 USD).",
                "C. INDEMNIFICATION & HOLD HARMLESS: YOU AGREE TO DEFEND, INDEMNIFY, AND HOLD HARMLESS KABRON KLINE AND ALL DESKBRIDGE AUTHORS, DEVELOPERS, CONTRIBUTORS, MAINTAINERS, AND SERVICE OPERATORS FROM AND AGAINST ANY AND ALL THIRD-PARTY CLAIMS, LAWSUITS, DEMANDS, REGULATORY INVESTIGATIONS, SUBPOENAS, FINES, PENALTIES, DAMAGES, SETTLEMENTS, LOSSES, AND REASONABLE ATTORNEYS FEES ARISING OUT OF OR RELATING TO: (1) YOUR ACCESS TO OR USE OF DESKBRIDGE; (2) ANY COMMANDS, SCRIPTS, FILE TRANSFERS, SETTINGS CHANGES, OR REMOTE ACTIONS EXECUTED BY YOU OR PERMITTED BY YOU; (3) YOUR BREACH OF THIS AGREEMENT OR ANY REPRESENTATION HEREIN; OR (4) ANY DISPUTE BETWEEN A TECHNICIAN, GUEST, EMPLOYER, CLIENT, OR SYSTEM OWNER.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "privacy_zero_knowledge",
            title: "5. Zero-Knowledge End-to-End Encryption & Non-Possession Disclosure",
            summary: "Edge relays never capture or hold decrypted session content; such content cannot be produced.",
            body: [
                "All interactive remote support session content transmitted through DeskBridge - including screen video frames, mouse and keyboard input events, audio streams, clipboard contents, transferred files, file backup contents, remote terminal commands and output, screen annotations, and chat messages - is encrypted end-to-end directly between the participating Technician and Guest endpoints using hybrid post-quantum ML-KEM-1024 + ephemeral ECDH P-521 key agreement + HKDF-SHA-512 + AES-256-GCM (DeskBridge-E2EE-v2) over encrypted WebRTC DTLS or TLS WebSocket transport.",
                "NON-POSSESSION & TECHNICAL INABILITY TO PRODUCE CONTENT: DeskBridge Cloudflare Workers, Durable Objects, and edge relays act exclusively as blind ciphertext relays. DeskBridge operators never receive ephemeral session decryption keys and never decrypt, inspect, capture, buffer, log, or store session content at the edge or on any server.",
                "Because session content is never captured, held, or retained at the edge or by DeskBridge operators, DeskBridge does not possess and mathematically and technically cannot access, retrieve, decrypt, or produce session content in response to any user request, administrative audit, civil subpoena, discovery order, or law-enforcement demand.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "operational_metadata",
            title: "6. Operational Metadata, IP Addresses, Admin Oversight & Cryptographic Consent Proof",
            summary: "Transparent disclosure of stored routing metadata, IP logs, and permanent ECDSA P-521 (SHA-512) consent proofs.",
            body: [
                "To authenticate Technicians, enforce the 10-session monthly Free tier quota, prevent abuse, establish non-repudiation of this Agreement, and maintain basic service security, DeskBridge records limited non-content operational metadata:",
                "1. Technician Account & IP Metadata: Google or Microsoft account email address, display name, profile image URL, login counts, timestamps, HTTP User-Agent, and observed public connection IP addresses / Cloudflare country codes.",
                "2. Session Routing & Connection Metadata (Zero Content): Temporary 6-digit session codes, timestamps (created, active, ended), session status and end reason, unattended flag/device ID/hostname, Technician IP address, Guest IP address, and Guest client platform/version. Session content (screens, keys, files, terminal output, chat) is never recorded here.",
                "3. Cryptographic Consent Records (Non-Repudiation): Each time you accept this Agreement (account Terms/EULA, Desktop acceptance, Windows Service installation, or per-session Guest consent), your client generates an ECDSA P-521 (SHA-512) digital signature over a canonical consent statement containing the exact SHA-512 hash of this Agreement, your accepted clauses, role, client platform, nonce, and timestamp. The server verifies your ECDSA P-521 signature, records your public key, IP address, country code, timestamps, and attaches a server HMAC-SHA-512 receipt signature. Consent proof records are retained server-side permanently for legal non-repudiation.",
                "4. Configured Administrator Access: Configured service administrators (kabronkline@gmail.com / ADMIN_EMAILS) have access to an Administrative Compliance Dashboard displaying Technician user accounts, observed IP addresses, session routing metadata, and verifiable cryptographic consent records upon administrative review or valid legal process.",
            ].joined(separator: "\n\n")
        ),
        LegalSection(
            id: "general_provisions",
            title: "7. Severability, Survival & Updates",
            summary: "Invalid clauses are severed without affecting the rest; liability release and indemnity survive permanently.",
            body: [
                "If any provision of this Agreement is held invalid or unenforceable by a court of competent jurisdiction, that provision shall be enforced to the maximum permissible extent and the remaining provisions shall remain in full force and effect. Sections 2, 3, 4, 5, 6, and 7 shall survive termination or expiration of your use of DeskBridge indefinitely.",
                "Material updates to this Agreement increment the version identifier and SHA-512 document hash and require fresh cryptographic consent before continuing Technician sessions or Desktop usage.",
            ].joined(separator: "\n\n")
        ),
    ]

    public static var canonicalText: String {
        var parts = [
            "DESKBRIDGE LEGAL AGREEMENT, LIABILITY RELEASE & ZERO-KNOWLEDGE PRIVACY DISCLOSURE",
            "Version: \(documentVersion)",
            "Effective Date: \(effectiveDate)",
            "",
        ]
        for s in sections {
            parts.append("\(s.title)\n\n\(s.body)")
        }
        return parts.joined(separator: "\n\n")
    }

    public static func sha512Hex(_ data: Data) -> String {
        SHA512.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public static func generateNonceHex() -> String {
        E2eePeerSession.randomBytes(count: 16).map { String(format: "%02x", $0) }.joined()
    }

    public static func appVersionString() -> String {
        (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "2.0.0"
    }

    public static func buildCanonicalConsentPayload(_ statement: LegalConsentStatement) -> String {
        struct CanonicalPayload: Encodable {
            let schema: String
            let consentType: String
            let documentVersion: String
            let documentHash: String
            let actorRole: String
            let actorEmail: String?
            let deviceId: String?
            let sessionCode: String?
            let clientPlatform: String
            let appVersion: String?
            let acceptedClauses: [String]
            let clientTimestamp: Int64
            let nonce: String

            enum CodingKeys: String, CodingKey {
                case schema, consentType, documentVersion, documentHash, actorRole, actorEmail
                case deviceId, sessionCode, clientPlatform, appVersion, acceptedClauses, clientTimestamp, nonce
            }

            func encode(to encoder: Encoder) throws {
                var c = encoder.container(keyedBy: CodingKeys.self)
                try c.encode(schema, forKey: .schema)
                try c.encode(consentType, forKey: .consentType)
                try c.encode(documentVersion, forKey: .documentVersion)
                try c.encode(documentHash, forKey: .documentHash)
                try c.encode(actorRole, forKey: .actorRole)
                try c.encode(actorEmail, forKey: .actorEmail)
                try c.encode(deviceId, forKey: .deviceId)
                try c.encode(sessionCode, forKey: .sessionCode)
                try c.encode(clientPlatform, forKey: .clientPlatform)
                try c.encode(appVersion, forKey: .appVersion)
                try c.encode(acceptedClauses, forKey: .acceptedClauses)
                try c.encode(clientTimestamp, forKey: .clientTimestamp)
                try c.encode(nonce, forKey: .nonce)
            }
        }

        let sortedClauses = Array(Set(statement.acceptedClauses.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })).sorted()
        let normalizedEmail = statement.actorEmail?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let normalizedDevice = statement.deviceId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedCode = statement.sessionCode?.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedVersion = statement.appVersion?.trimmingCharacters(in: .whitespacesAndNewlines)

        let payload = CanonicalPayload(
            schema: "deskbridge-consent-v1",
            consentType: statement.consentType,
            documentVersion: documentVersion,
            documentHash: documentSHA512,
            actorRole: statement.actorRole,
            actorEmail: (normalizedEmail?.isEmpty == false) ? normalizedEmail : nil,
            deviceId: (normalizedDevice?.isEmpty == false) ? normalizedDevice : nil,
            sessionCode: (normalizedCode?.isEmpty == false) ? normalizedCode : nil,
            clientPlatform: "darwin", // Live backend validates against ['web', 'win32', 'darwin', 'linux']
            appVersion: (normalizedVersion?.isEmpty == false) ? normalizedVersion : nil,
            acceptedClauses: sortedClauses,
            clientTimestamp: statement.clientTimestamp,
            nonce: statement.nonce.trimmingCharacters(in: .whitespacesAndNewlines)
        )

        let enc = JSONEncoder()
        enc.outputFormatting = [.withoutEscapingSlashes]
        guard let data = try? enc.encode(payload), let str = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return str
    }

    public static func signConsentStatement(
        privateKey: P521.Signing.PrivateKey,
        statement: LegalConsentStatement
    ) throws -> SignedConsentSubmission {
        let canonicalPayload = buildCanonicalConsentPayload(statement)
        let signature = try privateKey.signature(for: Data(canonicalPayload.utf8))
        let pubBytes = privateKey.publicKey.x963Representation // 133 bytes uncompressed (0x04 || X(66) || Y(66))
        let sigBytes = signature.rawRepresentation // 132 bytes IEEE P1363 (r(66) || s(66))
        return SignedConsentSubmission(
            canonicalPayload: canonicalPayload,
            algorithm: "ECDSA-P521-SHA512",
            clientPublicKey: pubBytes.base64URLEncodedString(),
            clientSignature: sigBytes.base64URLEncodedString()
        )
    }

    public static func verifySignedConsentLocally(_ submission: SignedConsentSubmission) -> Bool {
        guard submission.algorithm == "ECDSA-P521-SHA512",
              let pubBytes = Data(base64URLEncoded: submission.clientPublicKey),
              let sigBytes = Data(base64URLEncoded: submission.clientSignature),
              pubBytes.count == 133,
              pubBytes.first == 0x04,
              sigBytes.count == 132 else {
            return false
        }
        guard let pubKey = try? P521.Signing.PublicKey(x963Representation: pubBytes),
              let sig = try? P521.Signing.ECDSASignature(rawRepresentation: sigBytes) else {
            return false
        }
        return pubKey.isValidSignature(sig, for: Data(submission.canonicalPayload.utf8))
    }
}

public struct LegalConsentStatement: Sendable {
    public let consentType: String // "technician_tos" | "guest_eula" | "session_consent" | "unattended_service_consent"
    public let actorRole: String   // "technician" | "guest"
    public let actorEmail: String?
    public let deviceId: String?
    public let sessionCode: String?
    public let appVersion: String?
    public let acceptedClauses: [String]
    public let clientTimestamp: Int64
    public let nonce: String

    public init(
        consentType: String,
        actorRole: String,
        actorEmail: String? = nil,
        deviceId: String? = nil,
        sessionCode: String? = nil,
        appVersion: String? = LegalConsent.appVersionString(),
        acceptedClauses: [String] = LegalConsent.requiredClauses,
        clientTimestamp: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        nonce: String = LegalConsent.generateNonceHex()
    ) {
        self.consentType = consentType
        self.actorRole = actorRole
        self.actorEmail = actorEmail
        self.deviceId = deviceId
        self.sessionCode = sessionCode
        self.appVersion = appVersion
        self.acceptedClauses = acceptedClauses
        self.clientTimestamp = clientTimestamp
        self.nonce = nonce
    }
}

public struct SignedConsentSubmission: Codable, Equatable, Sendable {
    public let canonicalPayload: String
    public let algorithm: String
    public let clientPublicKey: String
    public let clientSignature: String
}
