//! Canonical Legal Agreement, Liability Release, Zero-Knowledge Disclosure,
//! and Client-Side ECDSA P-521 (SHA-512) Non-Repudiation Signing.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use p521::ecdsa::signature::{Signer, Verifier};
use p521::ecdsa::{Signature, SigningKey, VerifyingKey};
use p521::elliptic_curve::Generate;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::collections::BTreeSet;
use std::time::Duration;

pub const LEGAL_DOCUMENT_VERSION: &str = "2026-12-24.v2";
pub const LEGAL_EFFECTIVE_DATE: &str = "December 24, 2026";
pub const LEGAL_DOCUMENT_SHA512: &str =
    "b3ba7a6437072e0cff6be8c567ba9e933670e746996b8f5a79eddd07f6462c22316f425fd2907ee8cd3645e446e36bc97cb6b18c1a95a38c17a777b78d1eacdc";

pub const LEGAL_REQUIRED_CLAUSES: &[&str] = &[
    "terms_and_eula",
    "authorized_access_representation",
    "no_warranty_as_is",
    "liability_release_and_indemnification",
    "privacy_zero_knowledge",
];

pub struct LegalSectionDef {
    #[allow(dead_code)]
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub paragraphs: &'static [&'static str],
}

pub const LEGAL_SECTIONS: &[LegalSectionDef] = &[
    LegalSectionDef {
        id: "terms_and_eula",
        title: "1. End User License Agreement (EULA) & Terms of Service",
        summary: "Revocable license to use DeskBridge software and edge relay strictly for lawful remote support.",
        paragraphs: &[
            "By accessing support.kabronkline.com, signing in as a Technician, joining a session as a Guest, or installing, running, or connecting the DeskBridge desktop client or services (\"DeskBridge\" or the \"Service\"), you (\"User\") enter into a binding legal agreement with Kabron Kline and the authors, contributors, maintainers, and operators of DeskBridge (\"Authors\").",
            "Subject to full compliance with this Agreement, the Authors grant you a limited, non-exclusive, non-transferable, revocable license to use DeskBridge solely for lawful remote technical support and administration of systems you own or have explicit authorization to access.",
            "Free Technician accounts include up to 10 remote support sessions per calendar month. DeskBridge Pro subscriptions are optional ($10.00 USD/year for unlimited sessions and 1-year searchable metadata history). Features, quotas, and availability may change or terminate at any time without notice.",
        ],
    },
    LegalSectionDef {
        id: "authorized_access_representation",
        title: "2. Authorized Access Representation & Prohibited Conduct",
        summary: "You warrant documented owner authorization for every device accessed and prohibit unlawful use.",
        paragraphs: &[
            "You expressly represent and warrant that: (a) you are the legal owner or authorized administrator of any computer on which you install DeskBridge, enable Unattended Access, or register a DeskBridge Windows System Service, OR you hold explicit, verifiable prior authorization from the computer owner before initiating or consenting to any remote support session; (b) all device passcodes, invite keys, API tokens, and OAuth credentials remain your sole responsibility; and (c) you will not use DeskBridge for unauthorized surveillance, unauthorized system access, malware distribution, extortion, harassment, or any act violating applicable local, state, federal, or international computer-crime statutes.",
            "Unattended Access and Windows Service modes grant elevated, pre-login, lock-screen, and UAC-capable remote access using credentials stored locally on the host computer. Enabling unattended access is exclusively at the device owner/operator election and risk.",
        ],
    },
    LegalSectionDef {
        id: "no_warranty_as_is",
        title: "3. Complete Disclaimer of Warranties (\"AS IS\" & \"AS AVAILABLE\")",
        summary: "Software and relay infrastructure are provided strictly AS-IS with zero express or implied warranties.",
        paragraphs: &[
            "DESKBRIDGE SOFTWARE, SOURCE CODE, WEBSITES, EDGE RELAYS, TURN/P2P TRANSPORT, APIS, AND DOCUMENTATION ARE PROVIDED STRICTLY \"AS IS\" AND \"AS AVAILABLE\", WITH ALL FAULTS AND WITHOUT WARRANTY OF ANY KIND.",
            "TO THE MAXIMUM EXTENT PERMITTED BY APPLICABLE LAW, THE AUTHORS EXPRESSLY DISCLAIM ALL WARRANTIES AND CONDITIONS, WHETHER EXPRESS, IMPLIED, STATUTORY, OR OTHERWISE, INCLUDING WITHOUT LIMITATION ANY IMPLIED WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE, TITLE, NON-INFRINGEMENT, QUIET ENJOYMENT, SYSTEM INTEGRATION, ACCURACY, UNINTERRUPTED SERVICE, DATA INTEGRITY, OR FREEDOM FROM DEFECTS, BUGS, OR VULNERABILITIES.",
            "NO ADVICE OR INFORMATION OBTAINED FROM THE AUTHORS OR THROUGH DESKBRIDGE CREATES ANY WARRANTY NOT EXPRESSLY STATED HEREIN.",
        ],
    },
    LegalSectionDef {
        id: "liability_release_and_indemnification",
        title: "4. Complete Release of Liability, Waiver of Claims & Indemnification",
        summary: "Full release of the Authors from all damages and mandatory user indemnification/hold-harmless obligations.",
        paragraphs: &[
            "A. COMPLETE RELEASE & WAIVER OF LIABILITY: TO THE FULLEST EXTENT PERMITTED BY APPLICABLE LAW, YOU HEREBY IRREVOCABLY RELEASE, WAIVE, DISCHARGE, AND COVENANT NOT TO SUE THE AUTHORS, DEVELOPERS, CONTRIBUTORS, MAINTAINERS, LICENSORS, AND OPERATORS OF DESKBRIDGE FROM ANY AND ALL CLAIMS, DEMANDS, CAUSES OF ACTION, LOSSES, DAMAGES, COSTS, OR LIABILITIES OF ANY NATURE WHATSOEVER (WHETHER IN CONTRACT, TORT, NEGLIGENCE, STRICT LIABILITY, STATUTE, OR EQUITY), INCLUDING ANY DIRECT, INDIRECT, INCIDENTAL, CONSEQUENTIAL, SPECIAL, EXEMPLARY, OR PUNITIVE DAMAGES, LOSS OF DATA, CORRUPTION OF FILES OR OPERATING SYSTEMS, HARDWARE FAILURE, BUSINESS INTERRUPTION, LOST PROFITS, REPUTATIONAL HARM, SECURITY BREACH, OR ANY ACTION OR OMISSION OF ANY TECHNICIAN, GUEST, AI AGENT, OR THIRD PARTY ARISING OUT OF OR RELATING TO YOUR USE OF OR INABILITY TO USE DESKBRIDGE.",
            "B. MAXIMUM AGGREGATE LIABILITY CAP: IN ANY JURISDICTION WHERE A COMPLETE EXCLUSION OF LIABILITY IS NOT LEGALLY ENFORCEABLE, THE AUTHORS TOTAL CUMULATIVE LIABILITY FOR ALL CLAIMS COMBINED SHALL NOT EXCEED THE LESSER OF: (I) ZERO DOLLARS ($0.00 USD) FOR FREE USERS OR GUESTS, OR (II) THE ACTUAL FEES PAID BY YOU TO DESKBRIDGE IN THE TWELVE (12) MONTHS IMMEDIATELY PRECEDING THE EVENT GIVING RISE TO LIABILITY (MAXIMUM $10.00 USD).",
            "C. INDEMNIFICATION & HOLD HARMLESS: YOU AGREE TO DEFEND, INDEMNIFY, AND HOLD HARMLESS KABRON KLINE AND ALL DESKBRIDGE AUTHORS, DEVELOPERS, CONTRIBUTORS, MAINTAINERS, AND SERVICE OPERATORS FROM AND AGAINST ANY AND ALL THIRD-PARTY CLAIMS, LAWSUITS, DEMANDS, REGULATORY INVESTIGATIONS, SUBPOENAS, FINES, PENALTIES, DAMAGES, SETTLEMENTS, LOSSES, AND REASONABLE ATTORNEYS FEES ARISING OUT OF OR RELATING TO: (1) YOUR ACCESS TO OR USE OF DESKBRIDGE; (2) ANY COMMANDS, SCRIPTS, FILE TRANSFERS, SETTINGS CHANGES, OR REMOTE ACTIONS EXECUTED BY YOU OR PERMITTED BY YOU; (3) YOUR BREACH OF THIS AGREEMENT OR ANY REPRESENTATION HEREIN; OR (4) ANY DISPUTE BETWEEN A TECHNICIAN, GUEST, EMPLOYER, CLIENT, OR SYSTEM OWNER.",
        ],
    },
    LegalSectionDef {
        id: "privacy_zero_knowledge",
        title: "5. Zero-Knowledge End-to-End Encryption & Non-Possession Disclosure",
        summary: "Edge relays never capture or hold decrypted session content; such content cannot be produced.",
        paragraphs: &[
            "All interactive remote support session content transmitted through DeskBridge - including screen video frames, mouse and keyboard input events, audio streams, clipboard contents, transferred files, file backup contents, remote terminal commands and output, screen annotations, and chat messages - is encrypted end-to-end directly between the participating Technician and Guest endpoints using hybrid post-quantum ML-KEM-1024 + ephemeral ECDH P-521 key agreement + HKDF-SHA-512 + AES-256-GCM (DeskBridge-E2EE-v2) over encrypted WebRTC DTLS or TLS WebSocket transport.",
            "NON-POSSESSION & TECHNICAL INABILITY TO PRODUCE CONTENT: DeskBridge Cloudflare Workers, Durable Objects, and edge relays act exclusively as blind ciphertext relays. DeskBridge operators never receive ephemeral session decryption keys and never decrypt, inspect, capture, buffer, log, or store session content at the edge or on any server.",
            "Because session content is never captured, held, or retained at the edge or by DeskBridge operators, DeskBridge does not possess and mathematically and technically cannot access, retrieve, decrypt, or produce session content in response to any user request, administrative audit, civil subpoena, discovery order, or law-enforcement demand.",
        ],
    },
    LegalSectionDef {
        id: "operational_metadata",
        title: "6. Operational Metadata, IP Addresses, Admin Oversight & Cryptographic Consent Proof",
        summary: "Transparent disclosure of stored routing metadata, IP logs, and permanent ECDSA P-521 (SHA-512) consent proofs.",
        paragraphs: &[
            "To authenticate Technicians, enforce the 10-session monthly Free tier quota, prevent abuse, establish non-repudiation of this Agreement, and maintain basic service security, DeskBridge records limited non-content operational metadata:",
            "1. Technician Account & IP Metadata: Google or Microsoft account email address, display name, profile image URL, login counts, timestamps, HTTP User-Agent, and observed public connection IP addresses / Cloudflare country codes.",
            "2. Session Routing & Connection Metadata (Zero Content): Temporary 6-digit session codes, timestamps (created, active, ended), session status and end reason, unattended flag/device ID/hostname, Technician IP address, Guest IP address, and Guest client platform/version. Session content (screens, keys, files, terminal output, chat) is never recorded here.",
            "3. Cryptographic Consent Records (Non-Repudiation): Each time you accept this Agreement (account Terms/EULA, Desktop acceptance, Windows Service installation, or per-session Guest consent), your client generates an ECDSA P-521 (SHA-512) digital signature over a canonical consent statement containing the exact SHA-512 hash of this Agreement, your accepted clauses, role, client platform, nonce, and timestamp. The server verifies your ECDSA P-521 signature, records your public key, IP address, country code, timestamps, and attaches a server HMAC-SHA-512 receipt signature. Consent proof records are retained server-side permanently for legal non-repudiation.",
            "4. Configured Administrator Access: Configured service administrators (kabronkline@gmail.com / ADMIN_EMAILS) have access to an Administrative Compliance Dashboard displaying Technician user accounts, observed IP addresses, session routing metadata, and verifiable cryptographic consent records upon administrative review or valid legal process.",
        ],
    },
    LegalSectionDef {
        id: "general_provisions",
        title: "7. Severability, Survival & Updates",
        summary: "Invalid clauses are severed without affecting the rest; liability release and indemnity survive permanently.",
        paragraphs: &[
            "If any provision of this Agreement is held invalid or unenforceable by a court of competent jurisdiction, that provision shall be enforced to the maximum permissible extent and the remaining provisions shall remain in full force and effect. Sections 2, 3, 4, 5, 6, and 7 shall survive termination or expiration of your use of DeskBridge indefinitely.",
            "Material updates to this Agreement increment the version identifier and SHA-512 document hash and require fresh cryptographic consent before continuing Technician sessions or Desktop usage.",
        ],
    },
];

#[allow(dead_code)]
pub fn legal_canonical_text() -> String {
    let mut parts: Vec<String> = vec![
        "DESKBRIDGE LEGAL AGREEMENT, LIABILITY RELEASE & ZERO-KNOWLEDGE PRIVACY DISCLOSURE"
            .to_string(),
        format!("Version: {LEGAL_DOCUMENT_VERSION}"),
        format!("Effective Date: {LEGAL_EFFECTIVE_DATE}"),
        String::new(),
    ];
    for sec in LEGAL_SECTIONS {
        let body = sec.paragraphs.join("\n\n");
        parts.push(format!("{}\n\n{}", sec.title, body));
    }
    parts.join("\n\n")
}

pub fn sha512_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha512::new();
    hasher.update(bytes);
    let out = hasher.finalize();
    let mut hex = String::with_capacity(128);
    for b in out {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn current_platform_str() -> &'static str {
    if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

pub fn is_valid_signing_key_b64(key_b64: &str) -> bool {
    let Ok(bytes) = B64URL.decode(key_b64.trim()) else {
        return false;
    };
    bytes.len() == 66 && SigningKey::from_slice(&bytes).is_ok()
}

pub fn generate_signing_key_b64() -> String {
    let sk = SigningKey::generate();
    B64URL.encode(sk.to_bytes())
}

pub fn generate_nonce_hex() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[derive(Debug, Clone)]
pub struct ConsentStatement {
    pub consent_type: String,
    pub actor_role: String,
    pub actor_email: Option<String>,
    pub device_id: Option<String>,
    pub session_code: Option<String>,
    pub client_timestamp_ms: u64,
    pub nonce: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalConsentPayload<'a> {
    schema: &'static str,
    consent_type: &'a str,
    document_version: &'static str,
    document_hash: &'static str,
    actor_role: &'a str,
    actor_email: Option<String>,
    device_id: Option<String>,
    session_code: Option<String>,
    client_platform: &'static str,
    app_version: Option<&'static str>,
    accepted_clauses: Vec<&'static str>,
    client_timestamp: u64,
    nonce: String,
}

pub fn build_canonical_consent_payload(stmt: &ConsentStatement) -> String {
    let sorted: BTreeSet<&'static str> = LEGAL_REQUIRED_CLAUSES.iter().copied().collect();
    let canonical = CanonicalConsentPayload {
        schema: "deskbridge-consent-v1",
        consent_type: stmt.consent_type.trim(),
        document_version: LEGAL_DOCUMENT_VERSION,
        document_hash: LEGAL_DOCUMENT_SHA512,
        actor_role: stmt.actor_role.trim(),
        actor_email: stmt
            .actor_email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase),
        device_id: stmt
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        session_code: stmt
            .session_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        client_platform: current_platform_str(),
        app_version: Some(env!("CARGO_PKG_VERSION")),
        accepted_clauses: sorted.into_iter().collect(),
        client_timestamp: stmt.client_timestamp_ms,
        nonce: stmt.nonce.trim().to_string(),
    };
    serde_json::to_string(&canonical).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedConsentSubmission {
    pub canonical_payload: String,
    pub algorithm: String,
    pub client_public_key: String,
    pub client_signature: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentReceiptBody {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentReceiptResponse {
    pub ok: bool,
    pub consent: Option<ConsentReceiptBody>,
}

pub fn sign_consent_statement(
    signing_key_b64: &str,
    stmt: &ConsentStatement,
) -> Result<(SignedConsentSubmission, String, String), String> {
    let key_bytes = B64URL
        .decode(signing_key_b64.trim())
        .map_err(|e| format!("Decode signing key: {e}"))?;
    let sk = SigningKey::from_slice(&key_bytes).map_err(|e| format!("Invalid P-521 key: {e}"))?;

    let canonical_payload = build_canonical_consent_payload(stmt);
    let payload_sha512 = sha512_hex(canonical_payload.as_bytes());
    let sig: Signature = sk.sign(canonical_payload.as_bytes());
    let pub_point = sk.verifying_key().to_sec1_point(false);
    let pub_bytes = pub_point.as_bytes();
    let key_fingerprint = sha512_hex(pub_bytes);

    let sub = SignedConsentSubmission {
        canonical_payload,
        algorithm: "ECDSA-P521-SHA512".to_string(),
        client_public_key: B64URL.encode(pub_bytes),
        client_signature: B64URL.encode(sig.to_bytes()),
    };

    Ok((sub, payload_sha512, key_fingerprint))
}

#[allow(dead_code)]
pub fn verify_signed_consent_locally(sub: &SignedConsentSubmission) -> Result<bool, String> {
    if sub.algorithm != "ECDSA-P521-SHA512" {
        return Ok(false);
    }
    let pub_bytes = B64URL
        .decode(sub.client_public_key.trim())
        .map_err(|e| format!("Decode pubkey: {e}"))?;
    let sig_bytes = B64URL
        .decode(sub.client_signature.trim())
        .map_err(|e| format!("Decode signature: {e}"))?;
    let vk = VerifyingKey::from_sec1_bytes(&pub_bytes).map_err(|e| format!("Invalid pubkey: {e}"))?;
    let sig = Signature::from_slice(&sig_bytes).map_err(|e| format!("Invalid sig: {e}"))?;
    Ok(vk.verify(sub.canonical_payload.as_bytes(), &sig).is_ok())
}

pub async fn submit_signed_consent(
    server_url: &str,
    auth_token: Option<&str>,
    submission: &SignedConsentSubmission,
) -> Result<String, String> {
    let url = format!("{}/api/legal/consent", server_url.trim_end_matches('/'));
    let client = crate::tls::build_http_client(Duration::from_secs(12));
    let mut req = client.post(&url).json(submission);
    if let Some(tok) = auth_token {
        let clean = tok.trim();
        if !clean.is_empty() {
            req = req.bearer_auth(clean);
        }
    }
    let res = req.send().await.map_err(|e| format!("Network error: {e}"))?;
    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("Server returned {status}: {body}"));
    }
    let parsed: ConsentReceiptResponse = res
        .json()
        .await
        .map_err(|e| format!("Invalid consent receipt JSON: {e}"))?;
    if !parsed.ok {
        return Err("Server rejected consent receipt".into());
    }
    Ok(parsed
        .consent
        .map(|c| c.id)
        .unwrap_or_else(|| "recorded".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_legal_text_matches_typescript_sha512() {
        let hash = sha512_hex(legal_canonical_text().as_bytes());
        assert_eq!(hash, LEGAL_DOCUMENT_SHA512);
    }

    #[test]
    fn canonical_consent_payload_and_ecdsa_sign_verify_roundtrip() {
        let key_b64 = generate_signing_key_b64();
        assert!(is_valid_signing_key_b64(&key_b64));
        let stmt = ConsentStatement {
            consent_type: "guest_eula".into(),
            actor_role: "guest".into(),
            actor_email: None,
            device_id: Some("419802351".into()),
            session_code: None,
            client_timestamp_ms: 1797545000000,
            nonce: "deadbeefcafebabe1234567890abcdef".into(),
        };
        let (sub, payload_sha, key_fp) = sign_consent_statement(&key_b64, &stmt).expect("sign");
        assert_eq!(payload_sha.len(), 128);
        assert_eq!(key_fp.len(), 128);
        assert_eq!(sub.algorithm, "ECDSA-P521-SHA512");
        assert!(sub.canonical_payload.contains("\"schema\":\"deskbridge-consent-v1\""));
        assert!(sub.canonical_payload.contains("\"actorEmail\":null"));
        assert!(sub.canonical_payload.contains("\"deviceId\":\"419802351\""));
        assert_eq!(verify_signed_consent_locally(&sub).unwrap(), true);

        let mut tampered = sub.clone();
        tampered.canonical_payload = tampered
            .canonical_payload
            .replace("419802351", "999999999");
        assert_eq!(verify_signed_consent_locally(&tampered).unwrap(), false);
    }
}
