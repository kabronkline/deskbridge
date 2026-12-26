use crate::protocol::{normalize_session_code, E2eeFrameMessage, E2eeHelloMessage, WireMessage};
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine as _};
use hkdf::Hkdf;
use ml_kem::{
    kem::{Decapsulate, Encapsulate, Kem, KeyExport, TryKeyInit},
    Ciphertext, DecapsulationKey, EncapsulationKey, MlKem1024,
};
use p521::{
    ecdh::diffie_hellman,
    elliptic_curve::Generate,
    PublicKey, Sec1Point, SecretKey,
};
use rand::RngCore;
use sha2::{Digest, Sha512};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

pub const E2EE_PROTOCOL_VERSION: u8 = 2;
pub const E2EE_SUITE: &str = "ML-KEM-1024+ECDH-P521+HKDF-SHA512+AES-256-GCM";
const P521_RAW_PUBKEY_BYTES: usize = 133; // 0x04 || X(66) || Y(66)
const MLKEM1024_PUBKEY_BYTES: usize = 1568;
const MLKEM1024_CIPHERTEXT_BYTES: usize = 1568;

pub const E2EE_REPLAY_WINDOW_SIZE: u64 = 1024;
const REPLAY_WINDOW_WORDS: usize = (E2EE_REPLAY_WINDOW_SIZE as usize) / 32;

const CROCKFORD_32: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

const SAS_SYMBOLS: [(&str, &str); 32] = [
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
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum E2eeErrorCode {
    PskMismatch,
    InvalidHello,
    AwaitingKem,
    DecryptFailed,
    ReplayDetected,
    NotReady,
}

#[derive(Debug, Clone)]
pub struct E2eeError {
    pub code: E2eeErrorCode,
    pub message: String,
}

impl E2eeError {
    fn new(code: E2eeErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for E2eeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for E2eeError {}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct E2eeVerifiedState {
    pub suite: String,
    pub psk_bound: bool,
    pub sas_code: String,
    pub sas_emojis: Vec<String>,
    pub sas_labels: Vec<String>,
    pub fingerprint_hex: String,
    pub peer_epoch: u64,
    pub local_epoch: u64,
    /// Populated for Technician after encapsulating to Guest's ML-KEM-1024 public key.
    /// Must be transmitted to Guest before sending encrypted `E2eeFrame` payloads.
    pub reply_hello: Option<E2eeHelloMessage>,
}

pub fn initial_epoch_seed() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    (ms % 1_000_000_000).saturating_add(1000)
}

pub fn to_base64_url(bytes: &[u8]) -> String {
    B64URL.encode(bytes)
}

pub fn generate_session_psk() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    to_base64_url(&bytes)
}

pub fn from_base64_url(s: &str) -> Result<Vec<u8>, String> {
    B64URL
        .decode(s.trim().trim_end_matches('='))
        .map_err(|e| format!("Invalid Base64URL: {e}"))
}

pub fn is_valid_session_psk(raw: Option<&str>) -> bool {
    let Some(raw_str) = raw else { return false };
    let trimmed = raw_str.trim();
    if !(22..=86).contains(&trimmed.len()) {
        return false;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return false;
    }
    match from_base64_url(trimmed) {
        Ok(bytes) => (16..=64).contains(&bytes.len()),
        Err(_) => false,
    }
}

pub fn derive_unattended_auth_secret(device_id: &str, passcode: &str) -> String {
    let clean_id: String = device_id
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(9)
        .collect();
    let payload = format!("DeskBridge-DeviceAuth-v2|{clean_id}|{passcode}");
    let digest = Sha512::digest(payload.as_bytes());
    to_base64_url(&digest)
}

pub fn derive_unattended_e2ee_psk(device_id: &str, passcode: &str) -> String {
    let clean_id: String = device_id
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(9)
        .collect();
    let payload = format!("DeskBridge-DeviceE2EE-v2|{clean_id}|{passcode}");
    let digest = Sha512::digest(payload.as_bytes());
    to_base64_url(&digest)
}

fn to_hex_upper(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02X}"));
    }
    out
}

fn build_sas_from_bytes(
    sas_bytes: &[u8; 16],
    transcript_hash: &[u8; 64],
    psk_bound: bool,
    peer_epoch: u64,
    local_epoch: u64,
    reply_hello: Option<E2eeHelloMessage>,
) -> E2eeVerifiedState {
    let val32 = u32::from_be_bytes([sas_bytes[0], sas_bytes[1], sas_bytes[2], sas_bytes[3]]);
    let mut code_chars = String::with_capacity(6);
    for i in 0..6 {
        let idx = ((val32 >> (i * 5)) & 0x1f) as usize;
        code_chars.push(CROCKFORD_32[idx] as char);
    }
    let sas_code = format!("{}-{}", &code_chars[..3], &code_chars[3..6]);

    let sym32 = u32::from_be_bytes([sas_bytes[4], sas_bytes[5], sas_bytes[6], sas_bytes[7]]);
    let mut sas_emojis = Vec::with_capacity(4);
    let mut sas_labels = Vec::with_capacity(4);
    for i in 0..4 {
        let (emoji, label) = SAS_SYMBOLS[((sym32 >> (i * 5)) & 0x1f) as usize];
        sas_emojis.push(emoji.to_string());
        sas_labels.push(label.to_string());
    }

    E2eeVerifiedState {
        suite: E2EE_SUITE.to_string(),
        psk_bound,
        sas_code,
        sas_emojis,
        sas_labels,
        fingerprint_hex: to_hex_upper(&transcript_hash[..8]),
        peer_epoch,
        local_epoch,
        reply_hello,
    }
}

pub struct E2eePeerSession {
    pub code: String,
    pub role: String,
    pub epoch: u64,
    psk_bytes: Option<Vec<u8>>,
    secret: Option<SecretKey>,
    pq_dk: Option<DecapsulationKey<MlKem1024>>,
    local_hello: Option<E2eeHelloMessage>,
    peer_epoch: u64,
    send_cipher: Option<Aes256Gcm>,
    recv_cipher: Option<Aes256Gcm>,
    send_iv_prefix: [u8; 4],
    recv_iv_prefix: [u8; 4],
    verified_state: Option<E2eeVerifiedState>,
    send_seq: u64,
    highest_recv_seq: u64,
    recv_bitmap: [u32; REPLAY_WINDOW_WORDS],
    completed_peer_keys: std::collections::HashSet<String>,
    ready: bool,
}

impl E2eePeerSession {
    pub fn new(code: &str, role: &str, psk: Option<&str>, epoch: u64) -> Self {
        let psk_bytes = if is_valid_session_psk(psk) {
            psk.and_then(|s| from_base64_url(s).ok())
        } else {
            None
        };
        Self {
            code: normalize_session_code(code),
            role: role.to_string(),
            epoch,
            psk_bytes,
            secret: None,
            pq_dk: None,
            local_hello: None,
            peer_epoch: 0,
            send_cipher: None,
            recv_cipher: None,
            send_iv_prefix: [0u8; 4],
            recv_iv_prefix: [0u8; 4],
            verified_state: None,
            send_seq: 0,
            highest_recv_seq: 0,
            recv_bitmap: [0u32; REPLAY_WINDOW_WORDS],
            completed_peer_keys: std::collections::HashSet::new(),
            ready: false,
        }
    }

    #[allow(dead_code)]
    pub fn has_psk(&self) -> bool {
        self.psk_bytes.is_some()
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn peer_epoch(&self) -> u64 {
        self.peer_epoch
    }

    #[allow(dead_code)]
    pub fn verified_state(&self) -> Option<&E2eeVerifiedState> {
        self.verified_state.as_ref()
    }

    fn public_uncompressed(sk: &SecretKey) -> [u8; P521_RAW_PUBKEY_BYTES] {
        let encoded = Sec1Point::from(sk.public_key());
        let mut out = [0u8; P521_RAW_PUBKEY_BYTES];
        out.copy_from_slice(encoded.as_bytes());
        out
    }

    pub fn create_hello(&mut self) -> E2eeHelloMessage {
        let secret = SecretKey::generate();
        let mut nonce_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
        let raw_pub = Self::public_uncompressed(&secret);

        let (pq_dk, pq_public_key) = if self.role == "guest" {
            let (dk, ek) = MlKem1024::generate_keypair();
            let ek_bytes = ek.to_bytes();
            (Some(dk), Some(to_base64_url(ek_bytes.as_slice())))
        } else {
            (None, None)
        };

        let hello = E2eeHelloMessage {
            version: E2EE_PROTOCOL_VERSION,
            suite: E2EE_SUITE.to_string(),
            role: self.role.clone(),
            public_key: to_base64_url(&raw_pub),
            pq_public_key,
            pq_ciphertext: None,
            pq_target_epoch: None,
            pq_target_public_key: None,
            nonce: to_base64_url(&nonce_bytes),
            has_psk: self.psk_bytes.is_some(),
            epoch: self.epoch,
        };
        self.secret = Some(secret);
        self.pq_dk = pq_dk;
        self.local_hello = Some(hello.clone());
        hello
    }

    #[cfg(test)]
    fn create_hello_with_static_for_test(
        &mut self,
        priv_scalar_b64url: &str,
        pq_seed_b64url: Option<&str>,
        nonce_b64url: &str,
    ) -> E2eeHelloMessage {
        let d_bytes = from_base64_url(priv_scalar_b64url).unwrap();
        let sk = SecretKey::from_slice(&d_bytes).unwrap();
        let raw_pub = Self::public_uncompressed(&sk);
        let (pq_dk, pq_public_key) = if let Some(seed_b64) = pq_seed_b64url {
            let seed_vec = from_base64_url(seed_b64).unwrap();
            let seed_arr: [u8; 64] = seed_vec.try_into().expect("64-byte ML-KEM seed");
            let dk = DecapsulationKey::<MlKem1024>::from_seed(seed_arr.into());
            let ek_bytes = dk.encapsulation_key().to_bytes();
            (Some(dk), Some(to_base64_url(ek_bytes.as_slice())))
        } else {
            (None, None)
        };
        let hello = E2eeHelloMessage {
            version: E2EE_PROTOCOL_VERSION,
            suite: E2EE_SUITE.to_string(),
            role: self.role.clone(),
            public_key: to_base64_url(&raw_pub),
            pq_public_key,
            pq_ciphertext: None,
            pq_target_epoch: None,
            pq_target_public_key: None,
            nonce: nonce_b64url.to_string(),
            has_psk: self.psk_bytes.is_some(),
            epoch: self.epoch,
        };
        self.secret = Some(sk);
        self.pq_dk = pq_dk;
        self.local_hello = Some(hello.clone());
        hello
    }

    pub fn complete_handshake(
        &mut self,
        peer_hello: &E2eeHelloMessage,
    ) -> Result<E2eeVerifiedState, E2eeError> {
        self.derive_and_install_keys(peer_hello)
    }

    /// Re-derive session keys when an already-ready peer sends a fresh ephemeral hello
    /// (e.g. after reconnect/reload). Keeps local keypair and epoch unchanged so neither
    /// side bounces an unsolicited rotation back.
    pub fn rekey_for_peer_hello(
        &mut self,
        peer_hello: &E2eeHelloMessage,
    ) -> Result<E2eeVerifiedState, E2eeError> {
        self.derive_and_install_keys(peer_hello)
    }

    fn derive_and_install_keys(
        &mut self,
        peer_hello: &E2eeHelloMessage,
    ) -> Result<E2eeVerifiedState, E2eeError> {
        let secret = self.secret.as_ref().ok_or_else(|| {
            E2eeError::new(
                E2eeErrorCode::NotReady,
                "Local E2EE hello must be created before completing handshake",
            )
        })?;
        let local_hello = self.local_hello.clone().ok_or_else(|| {
            E2eeError::new(
                E2eeErrorCode::NotReady,
                "Local E2EE hello missing before completing handshake",
            )
        })?;

        let expected_peer_role = if self.role == "technician" {
            "guest"
        } else {
            "technician"
        };
        if peer_hello.version != E2EE_PROTOCOL_VERSION
            || peer_hello.suite != E2EE_SUITE
            || peer_hello.role != expected_peer_role
            || peer_hello.epoch < 1
        {
            return Err(E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Unsupported or malformed peer E2EE handshake (requires DeskBridge-E2EE-v2 ML-KEM-1024 + P-521 + SHA-512)",
            ));
        }

        let peer_pub_bytes = from_base64_url(&peer_hello.public_key).map_err(|_| {
            E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Invalid Base64URL encoding in peer E2EE public key",
            )
        })?;
        let peer_nonce_bytes = from_base64_url(&peer_hello.nonce).map_err(|_| {
            E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Invalid Base64URL encoding in peer E2EE nonce",
            )
        })?;

        if peer_pub_bytes.len() != P521_RAW_PUBKEY_BYTES
            || peer_pub_bytes[0] != 0x04
            || peer_nonce_bytes.len() != 16
        {
            return Err(E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Invalid ECDH P-521 public key or nonce size",
            ));
        }

        if peer_hello.public_key == local_hello.public_key {
            return Err(E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Duplicate local/peer E2EE public key rejected",
            ));
        }

        let local_has_psk = self.psk_bytes.is_some();
        if local_has_psk != peer_hello.has_psk {
            return Err(E2eeError::new(
                E2eeErrorCode::PskMismatch,
                if local_has_psk {
                    "Peer connected without the link security key (#k=). Refusing silent downgrade."
                } else {
                    "Technician link requires a security key (#k=). Ask Technician for the full invite link or switch to SAS mode."
                },
            ));
        }

        let replay_id = if self.role == "technician" {
            format!(
                "{}|{}",
                peer_hello.public_key,
                peer_hello.pq_public_key.as_deref().unwrap_or("")
            )
        } else {
            format!(
                "{}|{}",
                peer_hello.public_key,
                peer_hello.pq_ciphertext.as_deref().unwrap_or("")
            )
        };

        if self.role == "guest" {
            let targets_me = peer_hello.pq_ciphertext.is_some()
                && peer_hello.pq_target_epoch == Some(self.epoch)
                && peer_hello.pq_target_public_key.as_deref()
                    == Some(local_hello.public_key.as_str());
            if !targets_me {
                return Err(E2eeError::new(
                    E2eeErrorCode::AwaitingKem,
                    "Awaiting Technician ML-KEM-1024 encapsulation for current Guest epoch",
                ));
            }
        }

        if self.completed_peer_keys.contains(&replay_id) {
            return Err(E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Replayed peer E2EE handshake rejected",
            ));
        }

        let peer_public_key = PublicKey::from_sec1_bytes(&peer_pub_bytes).map_err(|_| {
            E2eeError::new(
                E2eeErrorCode::InvalidHello,
                "Rejected invalid ECDH P-521 curve point",
            )
        })?;

        let (mut pq_shared_secret, pq_public_key_b64, pq_ciphertext_b64, reply_hello) =
            if self.role == "technician" {
                let pq_pub_b64 = peer_hello.pq_public_key.as_deref().ok_or_else(|| {
                    E2eeError::new(
                        E2eeErrorCode::InvalidHello,
                        "Guest hello missing ML-KEM-1024 public key",
                    )
                })?;
                let pq_pub_bytes = from_base64_url(pq_pub_b64).map_err(|_| {
                    E2eeError::new(
                        E2eeErrorCode::InvalidHello,
                        "Invalid Base64URL ML-KEM-1024 public key",
                    )
                })?;
                if pq_pub_bytes.len() != MLKEM1024_PUBKEY_BYTES {
                    return Err(E2eeError::new(
                        E2eeErrorCode::InvalidHello,
                        "Invalid ML-KEM-1024 public key length",
                    ));
                }
                let ek = EncapsulationKey::<MlKem1024>::new_from_slice(&pq_pub_bytes).map_err(
                    |_| {
                        E2eeError::new(
                            E2eeErrorCode::InvalidHello,
                            "Rejected invalid ML-KEM-1024 public key",
                        )
                    },
                )?;
                let (ct, ss) = ek.encapsulate();
                let mut ss_arr = [0u8; 32];
                ss_arr.copy_from_slice(ss.as_slice());
                let ct_b64 = to_base64_url(ct.as_slice());
                let mut reply = local_hello.clone();
                reply.pq_ciphertext = Some(ct_b64.clone());
                reply.pq_target_epoch = Some(peer_hello.epoch);
                reply.pq_target_public_key = Some(peer_hello.public_key.clone());
                (ss_arr, pq_pub_b64.to_string(), ct_b64, Some(reply))
            } else {
                let dk = self.pq_dk.as_ref().ok_or_else(|| {
                    E2eeError::new(
                        E2eeErrorCode::NotReady,
                        "Guest ML-KEM-1024 decapsulation key missing",
                    )
                })?;
                let local_pq_pub = local_hello.pq_public_key.clone().ok_or_else(|| {
                    E2eeError::new(
                        E2eeErrorCode::NotReady,
                        "Guest ML-KEM-1024 public key missing",
                    )
                })?;
                let ct_b64 = peer_hello.pq_ciphertext.as_deref().ok_or_else(|| {
                    E2eeError::new(
                        E2eeErrorCode::AwaitingKem,
                        "Technician hello missing ML-KEM-1024 ciphertext",
                    )
                })?;
                let ct_bytes = from_base64_url(ct_b64).map_err(|_| {
                    E2eeError::new(
                        E2eeErrorCode::InvalidHello,
                        "Invalid Base64URL ML-KEM-1024 ciphertext",
                    )
                })?;
                if ct_bytes.len() != MLKEM1024_CIPHERTEXT_BYTES {
                    return Err(E2eeError::new(
                        E2eeErrorCode::InvalidHello,
                        "Invalid ML-KEM-1024 ciphertext length",
                    ));
                }
                let ct_arr: Ciphertext<MlKem1024> = ct_bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| {
                        E2eeError::new(
                            E2eeErrorCode::InvalidHello,
                            "Invalid ML-KEM-1024 ciphertext size",
                        )
                    })?;
                let ss = dk.decapsulate(&ct_arr);
                let mut ss_arr = [0u8; 32];
                ss_arr.copy_from_slice(ss.as_slice());
                (ss_arr, local_pq_pub, ct_b64.to_string(), None)
            };

        let shared = diffie_hellman(secret.to_nonzero_scalar(), peer_public_key.as_affine());
        let mut ecdh_bits = [0u8; 66];
        ecdh_bits.copy_from_slice(shared.raw_secret_bytes());

        let (tech_hello, guest_hello) = if self.role == "technician" {
            (&local_hello, peer_hello)
        } else {
            (peer_hello, &local_hello)
        };

        let transcript_str = format!(
            "DeskBridge-E2EE-v2|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            E2EE_SUITE,
            self.code,
            tech_hello.public_key,
            tech_hello.nonce,
            tech_hello.epoch,
            guest_hello.public_key,
            pq_public_key_b64,
            guest_hello.nonce,
            guest_hello.epoch,
            pq_ciphertext_b64,
            if local_has_psk { "psk" } else { "sas" }
        );
        let transcript_hash_digest = Sha512::digest(transcript_str.as_bytes());
        let mut transcript_hash = [0u8; 64];
        transcript_hash.copy_from_slice(&transcript_hash_digest);

        // Hybrid combiner: ML-KEM-1024 shared secret (32B) || ECDH P-521 shared secret (66B) || optional PSK
        let mut ikm = Vec::with_capacity(32 + 66 + 64);
        ikm.extend_from_slice(&pq_shared_secret);
        ikm.extend_from_slice(&ecdh_bits);
        if let Some(psk) = &self.psk_bytes {
            ikm.extend_from_slice(psk);
        }

        let hk = Hkdf::<Sha512>::new(Some(&transcript_hash), &ikm);

        let mut tech_to_guest_key = [0u8; 32];
        let mut guest_to_tech_key = [0u8; 32];
        let mut iv_prefixes = [0u8; 8];
        let mut sas_buf = [0u8; 16];

        hk.expand(b"DeskBridge-v2|key|tech-to-guest", &mut tech_to_guest_key)
            .map_err(|_| E2eeError::new(E2eeErrorCode::InvalidHello, "HKDF-SHA512 expand failed"))?;
        hk.expand(b"DeskBridge-v2|key|guest-to-tech", &mut guest_to_tech_key)
            .map_err(|_| E2eeError::new(E2eeErrorCode::InvalidHello, "HKDF-SHA512 expand failed"))?;
        hk.expand(b"DeskBridge-v2|iv-prefixes", &mut iv_prefixes)
            .map_err(|_| E2eeError::new(E2eeErrorCode::InvalidHello, "HKDF-SHA512 expand failed"))?;
        hk.expand(b"DeskBridge-v2|sas", &mut sas_buf)
            .map_err(|_| E2eeError::new(E2eeErrorCode::InvalidHello, "HKDF-SHA512 expand failed"))?;

        pq_shared_secret.fill(0);
        ecdh_bits.fill(0);
        ikm.fill(0);

        let tech_to_guest_iv = [
            iv_prefixes[0],
            iv_prefixes[1],
            iv_prefixes[2],
            iv_prefixes[3],
        ];
        let guest_to_tech_iv = [
            iv_prefixes[4],
            iv_prefixes[5],
            iv_prefixes[6],
            iv_prefixes[7],
        ];

        let (send_raw, recv_raw, send_iv, recv_iv) = if self.role == "technician" {
            (
                tech_to_guest_key,
                guest_to_tech_key,
                tech_to_guest_iv,
                guest_to_tech_iv,
            )
        } else {
            (
                guest_to_tech_key,
                tech_to_guest_key,
                guest_to_tech_iv,
                tech_to_guest_iv,
            )
        };

        self.send_cipher = Some(Aes256Gcm::new_from_slice(&send_raw).expect("32-byte AES key"));
        self.recv_cipher = Some(Aes256Gcm::new_from_slice(&recv_raw).expect("32-byte AES key"));
        self.send_iv_prefix = send_iv;
        self.recv_iv_prefix = recv_iv;
        self.peer_epoch = peer_hello.epoch;
        self.send_seq = 0;
        self.highest_recv_seq = 0;
        self.recv_bitmap = [0u32; REPLAY_WINDOW_WORDS];
        self.completed_peer_keys.insert(replay_id);
        self.ready = true;

        let verified = build_sas_from_bytes(
            &sas_buf,
            &transcript_hash,
            local_has_psk,
            peer_hello.epoch,
            self.epoch,
            reply_hello,
        );
        self.verified_state = Some(verified.clone());
        Ok(verified)
    }

    pub fn encrypt(&mut self, msg: &WireMessage) -> Result<E2eeFrameMessage, E2eeError> {
        if !self.ready {
            return Err(E2eeError::new(
                E2eeErrorCode::NotReady,
                "Cannot encrypt before E2EE handshake completes",
            ));
        }
        let cipher = self.send_cipher.as_ref().ok_or_else(|| {
            E2eeError::new(E2eeErrorCode::NotReady, "Send cipher uninitialized")
        })?;
        self.send_seq += 1;
        let seq = self.send_seq;

        let mut iv = [0u8; 12];
        iv[..4].copy_from_slice(&self.send_iv_prefix);
        iv[4..].copy_from_slice(&seq.to_be_bytes());

        let aad = format!(
            "DeskBridge-v2|{}|{}|{}|{}|{}",
            self.code, self.role, self.epoch, self.peer_epoch, seq
        );
        let plaintext = serde_json::to_vec(msg).map_err(|e| {
            E2eeError::new(
                E2eeErrorCode::DecryptFailed,
                format!("Failed to serialize E2EE payload: {e}"),
            )
        })?;

        let ct = cipher
            .encrypt(
                &Nonce::from(iv),
                Payload {
                    msg: &plaintext,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| {
                E2eeError::new(E2eeErrorCode::DecryptFailed, "AES-GCM encryption failed")
            })?;

        Ok(E2eeFrameMessage {
            epoch: self.epoch,
            peer_epoch: self.peer_epoch,
            seq,
            ct: to_base64_url(&ct),
        })
    }

    fn is_replay(&self, seq: u64) -> bool {
        if seq > self.highest_recv_seq {
            return false;
        }
        let diff = self.highest_recv_seq - seq;
        if diff >= E2EE_REPLAY_WINDOW_SIZE {
            return true;
        }
        let word_idx = (diff >> 5) as usize;
        let bit_idx = (diff & 31) as u32;
        (self.recv_bitmap[word_idx] & (1u32 << bit_idx)) != 0
    }

    fn mark_received(&mut self, seq: u64) {
        if seq > self.highest_recv_seq {
            let shift = seq - self.highest_recv_seq;
            if shift >= E2EE_REPLAY_WINDOW_SIZE {
                self.recv_bitmap = [0u32; REPLAY_WINDOW_WORDS];
            } else {
                let word_shift = (shift >> 5) as usize;
                let bit_shift = (shift & 31) as u32;
                for w in (0..REPLAY_WINDOW_WORDS).rev() {
                    if w < word_shift {
                        self.recv_bitmap[w] = 0;
                    } else {
                        let src = w - word_shift;
                        if bit_shift == 0 {
                            self.recv_bitmap[w] = self.recv_bitmap[src];
                        } else {
                            let carry = if src > 0 {
                                self.recv_bitmap[src - 1] >> (32 - bit_shift)
                            } else {
                                0
                            };
                            self.recv_bitmap[w] = (self.recv_bitmap[src] << bit_shift) | carry;
                        }
                    }
                }
            }
            self.highest_recv_seq = seq;
            self.recv_bitmap[0] |= 1;
            return;
        }

        let diff = self.highest_recv_seq - seq;
        if diff < E2EE_REPLAY_WINDOW_SIZE {
            let word_idx = (diff >> 5) as usize;
            let bit_idx = (diff & 31) as u32;
            self.recv_bitmap[word_idx] |= 1u32 << bit_idx;
        }
    }

    pub fn decrypt(&mut self, frame: &E2eeFrameMessage) -> Result<WireMessage, E2eeError> {
        if !self.ready {
            return Err(E2eeError::new(
                E2eeErrorCode::NotReady,
                "Cannot decrypt before E2EE handshake completes",
            ));
        }
        if frame.epoch != self.peer_epoch || frame.peer_epoch != self.epoch || frame.seq < 1 {
            return Err(E2eeError::new(
                E2eeErrorCode::DecryptFailed,
                "Invalid E2EE frame header or epoch mismatch",
            ));
        }
        if self.is_replay(frame.seq) {
            return Err(E2eeError::new(
                E2eeErrorCode::ReplayDetected,
                format!(
                    "Rejected replayed or expired E2EE frame seq={} (highest={})",
                    frame.seq, self.highest_recv_seq
                ),
            ));
        }

        let cipher = self.recv_cipher.as_ref().ok_or_else(|| {
            E2eeError::new(E2eeErrorCode::NotReady, "Receive cipher uninitialized")
        })?;
        let ct_bytes = from_base64_url(&frame.ct).map_err(|_| {
            E2eeError::new(
                E2eeErrorCode::DecryptFailed,
                "Invalid Base64URL in E2EE ciphertext",
            )
        })?;

        let peer_role = if self.role == "technician" {
            "guest"
        } else {
            "technician"
        };
        let mut iv = [0u8; 12];
        iv[..4].copy_from_slice(&self.recv_iv_prefix);
        iv[4..].copy_from_slice(&frame.seq.to_be_bytes());

        let aad = format!(
            "DeskBridge-v2|{}|{}|{}|{}|{}",
            self.code, peer_role, self.peer_epoch, self.epoch, frame.seq
        );

        let pt = cipher
            .decrypt(
                &Nonce::from(iv),
                Payload {
                    msg: &ct_bytes,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| {
                E2eeError::new(
                    E2eeErrorCode::DecryptFailed,
                    "E2EE authentication tag verification failed (tampered frame or wrong security key)",
                )
            })?;

        self.mark_received(frame.seq);
        serde_json::from_slice::<WireMessage>(&pt).map_err(|e| {
            E2eeError::new(
                E2eeErrorCode::DecryptFailed,
                format!("Invalid decrypted JSON payload: {e}"),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interop_with_node_webcrypto_e2ee() {
        // Real vector generated by packages/protocol/src/e2ee.ts on Node WebCrypto + @noble/post-quantum ML-KEM-1024
        let psk = "BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y";
        let guest_priv_d = "AWFY4EojXR0IjNdWOImk5F5tToetLDjYAI-LxqcERejsN0ZP9BoXJTBP0OeYkm7fsUqQRBGqKVQkBtSKX9O35lgB";
        let pq_seed = "DRQbIikwNz5FTFNaYWhvdn2Ei5KZoKeutbzDytHY3-bt9PsCCRAXHiUsMzpBSE9WXWRrcnmAh46VnKOqsbi_xg";
        let guest_nonce = "ZHN5_gIxZhj-5Q1iXAySQw";
        let expected_guest_pub = "BAHvKy0Et_3CmpV9gKRX8AJ_Vmuq_-1ZlJsHeXIfjnKtdD9IgbKtnjyPxHXS0zJO60VTDG9baPToqfvURZVbpj2bdQHBLzh7-oqxkv1M0nM1cBSPnA0JwliTDpexwipYWM2YlTUEfAnF0T50oGOsFXxc8ziSspX-7ntjdv3ShNjTCi6jhQ";
        let expected_pq_pub = "AhMItIwNijl2eRqq6kSihmNjOjVJ6OazWwXPsoQC2AdmjlQqefRDwBNvUkhZ2vAdTddGpAGnFCyXVEgWLQGWkYUl64IfTZHHx5pPfok1KduGQeJGrspji8hnA5cZRIi_fNW7YRDA67EAEKlkcQhxSPnEmohSi7EHIVtR0OIVsQKP88qEx0Qwc_jL5FOsR4Ay2TG-AxcSx4imH-qY_AcwdcyLgFQGE0s3Cedix2Er6MtDOal9oKSZdjiLJbOPe2yV3xbDtJSrbohd7CgXOpyfpaAvxvItHpBeVdM6k5IalRhts3ugiPi8TmiUE1Gwqsq8C3U_zHx_10jDZ-i7vpWJ0hnN_nyky7iaUkFPu0A640wu0wSy82KLCekkwQO2Bbw7M_EOEPiPZmc6qXomPLN3AeSJFFBczPWvBdFan6XI1TI4CEs3h9ZweqRJz6sy8IkOfzl-aOp8jBBoR8ucC_G1V9KOlgW6iaDG_zA5InBtT4dExFJnuHe89PcxqVE8elGHDsaBwVCFrxwpTYqLDAoe8RW7U-VPUKJm8xt8M0cxi0ymt1R_sjw3U3M8bgx7iqhvIDFdc1FW7JouuzJAPXNeuBEzPPYNcws-WgY6CsXFT5sQUsEvKjwbFRgN-CFqr2KAJuaBNKDFakB6VJFr7wpKQ8ZFSyAzK-hBGsfHAdkjTicpVAKV1AdKC7hw0BV3Zwa2vqgukzGFafHK5qSKP8KohfCuu3bOJMex3ZKKhyFPYQBk8kMRLuIZxLwxybyDhCgLJENsMpeaoos40WrHAHW8TQDBx8yBDEWD6qeHzzyGKzyiTHShPyN8BPwdqLUTWsAd5TF72ciwFqoqLncU_BkBV3bLcnBfXpRExyJsx_ao3DYqGcPFHsoUYlgVAFNIZENLBoYPeQl2I7to4uNaNtYWLtYPk4Z-6oYCoLOdJOlTPNpx6Iy7nCeSvCFr3lec_bYJEDZge_Icx5scBQlm9ohqifdivitq_RILEzUY9ZV_rQeTn7yO3WlDdCfOIKCM7IjOXybM2NEUiEiBqfm_fmB28WGDR6cDeBjCuANQU-fOeessX-QWrHQ_9yigSQSOC5TDJMCVW6JD6RZWEKYAaLgpSzEfwGtK0FWEouC7lWJm_YCD0OBM8BhWx8G62klW_lyVFnoVhpM9rEEZVuc4fdaFoZRqmpxFvWVYebit0XhnH5mdKaeAtElftUCvyKUa7KpLffcABNiI9QCNtGpBsddkyWkWwJALN1HMg5moI-qoF8u2Y4OD4RqMVOR4pHEApCTNjAGNgqaD0zg9CqHLe5wzc6QPAosN0IYjMRK25pNrxHdp1vaqBEeuj6c9DNdAOmwJJse30gBK_MgbGriM7dNsLaufV5MVFwW_gcClmEyN8ao4vLBvL3aaEIk9oMiV0ER2vAldvOCpLVktyUWf7vCdEroPfSlRxuNBXjE9L-l3cCCyKAgApjI7NcwerNYtkruaGdYYs9yntnoFGLksVbl4eZQfUctq3_wvJfdQP7oOmAQ_dCA34zKGc3dSAmQKp9gamoEbhpHEtvvJ7KiGmaB_IcZG04AmtabEibKxMLiSP2sPF5ozYmiT-rytpYGv2QdPCbMXUxJgjwTGwFu363R4Pxu5AvesOrJdBhFapkeQajOFwxAelvyufklyvfdv8iWlHGx3p1sDLWE7qRXL7aVWBAeFk3pFkXgZabHET5u39LAf3lSAtGNMEWrHuxfECoo05ddVYvTPZ3BiNaO5ovSy8wChsbE6bjW6Yimv0LQ0U-p4grNV5NMkxJgWLomr3hSAKsMngAKkcnSTTjVqaqBLiyWAeYmfjxdvQwQvprFE-HKQzRA9nYjGerZb6rNmfiFuyPd4OEMr9aIl3Hxm3tuSFddabqKIOqPBjUNN2rg1ONY3uaYLnty-Y_c3G1dS-gbEmop9UFwVrDdoN4Y5X7QcnxfEvfkkr4x4VrGxE9HOuyJbf6i7wzkwhKGwz5aHj6gd-cDGzLqs5Whe0thNJMqDoOqkrNOuQhMRijKF8uB2FuckwnZ4geceixezKIVu6BgoWWuXGq81xnHadWneeF_BqDR1zJfGOqvPoQnDj6jbG6o";

        let tech_hello = E2eeHelloMessage {
            version: 2,
            suite: E2EE_SUITE.into(),
            role: "technician".into(),
            public_key: "BAFUA5TtYhN7UKE2AFKC5kjNNtPZ7pEBoWY7xqFBXBqc4a4xIWtx26b8ErOIxhoYef2nXdLm9QqjMwx74iViUOum2QATEyxQQSHfGxHSX65ocE_jGOlzDlCIq9D93zIIjnCiN8m8t50igm9e49jKvZpo6bdvNTXHhNPNGNfF_7qG-PAkBg".into(),
            pq_public_key: None,
            pq_ciphertext: Some("6YXWeIHyLB3de2IXMUPHOESV3pD3J8QOt0Ph3gxaOv4jed7mWukwx0uRAJADJIRBBxsV75uaOaLHMbc8t0c5xDsUlttbLuN9qpBvsDg1vevQdT82BI3Upc06oa9errTgAmaswwh_bFP60zMHVSNNGohXAeZbbz8IRLNuSk9_FtGS4CnjyzO5PGP9aaP37hbTrARrWZymOyycrofF3EvtGl8rxVUiQ-zM7swsPaMPf9eYKp0pM8do3MrPqwFvlfxvsKwzbFTsDq9PT6VKfBrml-jtRuVT9Oc7SuiOEqt3q3bVQjfek0k7Ly5HMDZTq_Mi72LVeqASRqgOhj-jz8NPO3LpPloUf0gpa3w7-c_W4Mg7dTqHkXGuYOgWX-NCYKcwA90Yjyr070hnPOcH3IcaDoGfK8u8sLKTm__i0zu6ZIYsyKHTkFZAsin6LOoau93fwCO1C6QIEbLE4vGApOp-AJS9Rf02BWbRSTzSpupLd46NqRdpKiiJ17lGw-zKMo-PBUMz5sSERyB3eXBfnhcE4nRp3Nr6N9S7DQ8L2ZLTgtnR-duew6YYm-3T-KGCiONxUwSafsu7XmaXlpEBMIGeiel8UD23gehELQH_joxl203xMi4FoE8vIM1Ksfl30x1uLKsAih-Z3Q9JJhdN5ob5eJJPUczfgaD-PutChNfOdA-0rECZvI5yN50BiimXf7_qQjKCjDoIZW8qhlaPUg52LmfGf7Hz07Rpjdl9kNgI4DibC0CUtSH4K0ya0oOomSwbrqd7-Fl9hO82S0MFX2XhN0oN8b1VJNwaM-oKbYy1H5XZG2bgS9UztuXijLtDWaR5p3gQL8rAI2-S6uT3jO-GBM-VEXf6CvS1Y3cZsG8LqiVYB3cgiwYNi-rYGv4ZZdEODT0s6X2CEL8lor7Y7Y_JDrhY91WP8dFxTni9OKOZgDyzU0k4p1GdTXJKHu1F8kuOyR8TskatQF3cetliZFRtuztT-w7EaITR9tzbo6Tk__ZIQSVJlkcWbzOW5HQ46HbAqx1czTc20ervYi3KlFCFDBDXloo2nj8K0XLDtzBTAXmBmEPTM11qofVGGPG7J8mESJp4qHS4MVbdGViybnfXjGs1LOWgEyWJzyzgaC9YdqcXTvhj_2rvK5dG6UecMpAkQK0AAHKk-bk5lBREOizV32goC8L7H4ubtJrufZXbUZdwM1B-8xH6qA1wDukeISkWQeeYeIw0B_vNfm1vtqp--ILjbuYdvoEqzGfXhny-CUmuSCfMRhpC267n_ApGpD4n5FD5068-29InYHhfACyQhs9ZcFalYFnENJ5CCX7SI-_DHKPBzcl2BtYmTbm8Yr4pP4y1TETeIBhNQaDFL5Yjkl3nucUtD0oB2XWPLFle7RlnOlR0GEXhYKb6R0RUg5AD_i-TqsKLgJk-amX13Tjd5WXcgwGRBPBDcHykPMyDZ0xmvLc0tRF8dmbI_9cLHi76JVS6O7qym5PjcqPxXpQ3vb4t-Alz_MvM_fs7ip1-N_Rji9UiCCSV7kgds6ZukilAHR9zbnQ5Pm6eCbcnlc_r5bIMY6QSqcJb6PlJ5N05B6bLrLHC6yba2YVVjTszu7f_Hli6VU4ekyInTbXkwdUQZwEEsjMXSuxWj1F4ExL1NVtd2nMKLprWv9KF9Tkja46vJqH80OtbmcUjDiemir6eP7BdXy6Zxnn0APzG3f0zAGnaYVmRXF0lQHQlswNCrwkX6-i7p0yTIBcW6xmTQTOgr7Qw03_gl2jS2tKDSG5L-kKUTiPI6U1DPFrI90q2JBbQU5S_8njxR7ctJVtRGXkuZEjTocPE31luUV0SLGwyStWz2pBnaGUtXvAFpRwsWpT455wwVoS602SwqvIDFGdEA5lYYItcvEKKGNwJmY6qX1YdNcstGF86aC55yICj3aqiJcI-o5oCi6FTHqo8_qUmRVbqiK3qIyD0-c-uM4Qbgemmvy9OjKCiaa_VWNzcPANu-5BFraUQhyOpkeIKMESbEyr1aUdmihhdhkimRCWstVs_FStjbix_g9KA1ct1mpkewDDzV7Rin1Io61TEwT1vpowna3EpibLSFf7jbH8Qw6I".into()),
            pq_target_epoch: Some(2),
            pq_target_public_key: Some(expected_guest_pub.into()),
            nonce: "xii21bw6hCYAic9X8KjoSg".into(),
            has_psk: true,
            epoch: 1,
        };

        let mut guest = E2eePeerSession::new("842-915", "guest", Some(psk), 2);
        let guest_hello =
            guest.create_hello_with_static_for_test(guest_priv_d, Some(pq_seed), guest_nonce);
        assert_eq!(guest_hello.public_key, expected_guest_pub);
        assert_eq!(guest_hello.pq_public_key.as_deref(), Some(expected_pq_pub));

        let verified = guest.complete_handshake(&tech_hello).unwrap();
        assert!(verified.psk_bound);
        assert_eq!(verified.sas_code, "YUM-VWX");
        assert_eq!(verified.sas_labels, vec!["Sun", "Clover", "Bell", "Spiral"]);
        assert_eq!(verified.sas_emojis, vec!["🌻", "🍀", "🔔", "🌀"]);
        assert_eq!(verified.fingerprint_hex, "180F6EBD1C78C54B");

        // Decrypt real frame encrypted by Node technician using ML-KEM-1024 + ECDH P-521 + HKDF-SHA-512
        let frame1 = E2eeFrameMessage {
            epoch: 1,
            peer_epoch: 2,
            seq: 1,
            ct: "UuPsDeWTK_HhANSshm2qIKaw3PCsBfTMBVKiAZr2ycaCjOgN7f21r2H_pirgyOHEGlJUkf99PREU9Tk8bRaux9jF5SzNIg".into(),
        };
        match guest.decrypt(&frame1).unwrap() {
            WireMessage::MouseMove { x, y, display_id } => {
                assert_eq!(x, 0.5);
                assert_eq!(y, 0.25);
                assert_eq!(display_id.as_deref(), Some("1"));
            }
            other => panic!("Expected MouseMove, got {other:?}"),
        }

        // Unattended SHA-512 auth & E2EE derivation parity with TypeScript
        assert_eq!(
            derive_unattended_auth_secret("419-802-351", "ABCD1234"),
            "PxAGiQ8DtIKhLsoJQdswgXFQKi7s8JBq_g3pj0oXwRSek5LtzAx6gmrV8G46HYeesfW4_yHg_hpzZoyz8cFeng"
        );
        assert_eq!(
            derive_unattended_e2ee_psk("419-802-351", "ABCD1234"),
            "sZa9ifIXoV5vB9MNb-rZTB81fdbHpy1LUGjnQCT3dC2ffi8kbxrtLAMCOY1kT-1nBCTuZJu6E-9rMamCfrahTw"
        );
    }

    #[test]
    fn replay_window_and_psk_downgrade_protection() {
        let mut tech = E2eePeerSession::new(
            "123456",
            "technician",
            Some("BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y"),
            1,
        );
        let mut guest = E2eePeerSession::new("123456", "guest", None, 1);
        let _th = tech.create_hello();
        let gh = guest.create_hello();
        let err = tech.complete_handshake(&gh).unwrap_err();
        assert_eq!(err.code, E2eeErrorCode::PskMismatch);

        // Full hybrid SAS handshake + out-of-order 1024-frame replay window
        let mut tech_sas = E2eePeerSession::new("123456", "technician", None, 1);
        let mut guest_sas = E2eePeerSession::new("123456", "guest", None, 1);
        let th2 = tech_sas.create_hello();
        let gh2 = guest_sas.create_hello();
        assert_eq!(
            guest_sas.complete_handshake(&th2).unwrap_err().code,
            E2eeErrorCode::AwaitingKem
        );
        let v_t = tech_sas.complete_handshake(&gh2).unwrap();
        let th_encap = v_t.reply_hello.clone().expect("tech reply_hello");
        let v_g = guest_sas.complete_handshake(&th_encap).unwrap();
        assert_eq!(v_t.sas_code, v_g.sas_code);
        assert_eq!(v_t.sas_labels, v_g.sas_labels);

        let f1 = tech_sas.encrypt(&WireMessage::Ping { ts: 1 }).unwrap();
        let f2 = tech_sas.encrypt(&WireMessage::Ping { ts: 2 }).unwrap();
        assert!(matches!(guest_sas.decrypt(&f2).unwrap(), WireMessage::Ping { ts: 2 }));
        assert!(matches!(guest_sas.decrypt(&f1).unwrap(), WireMessage::Ping { ts: 1 }));
        assert_eq!(
            guest_sas.decrypt(&f1).unwrap_err().code,
            E2eeErrorCode::ReplayDetected
        );
    }

    #[test]
    fn sas_renegotiation_after_psk_mismatch() {
        let psk = "BE6gZkiH5ifZv_ttLe97VZwEbFNHPCOzU3awNFCe16Y";
        let mut tech1 = E2eePeerSession::new("901-272", "technician", Some(psk), 1);
        let mut guest = E2eePeerSession::new("901-272", "guest", None, 1);

        let th1 = tech1.create_hello();
        let gh = guest.create_hello();

        assert_eq!(
            tech1.complete_handshake(&gh).unwrap_err().code,
            E2eeErrorCode::PskMismatch
        );
        assert_eq!(
            guest.complete_handshake(&th1).unwrap_err().code,
            E2eeErrorCode::PskMismatch
        );

        let mut tech2 = E2eePeerSession::new("901-272", "technician", None, 2);
        let _th2 = tech2.create_hello();
        let v_t = tech2.complete_handshake(&gh).unwrap();
        let v_g = guest
            .complete_handshake(v_t.reply_hello.as_ref().unwrap())
            .unwrap();

        assert_eq!(v_t.sas_code, v_g.sas_code);
        assert_eq!(v_t.sas_labels, v_g.sas_labels);

        let ping = tech2.encrypt(&WireMessage::Ping { ts: 42 }).unwrap();
        assert!(matches!(guest.decrypt(&ping).unwrap(), WireMessage::Ping { ts: 42 }));
        let pong = guest.encrypt(&WireMessage::Pong { ts: 42 }).unwrap();
        assert!(matches!(tech2.decrypt(&pong).unwrap(), WireMessage::Pong { ts: 42 }));
    }

    #[test]
    fn rejects_second_complete_handshake_on_ready_session() {
        let mut tech = E2eePeerSession::new("111222", "technician", None, 1);
        let mut guest = E2eePeerSession::new("111222", "guest", None, 1);
        let _th = tech.create_hello();
        let gh = guest.create_hello();
        let v_t = tech.complete_handshake(&gh).unwrap();
        let _ = guest
            .complete_handshake(v_t.reply_hello.as_ref().unwrap())
            .unwrap();
        assert_eq!(
            tech.complete_handshake(&gh).unwrap_err().code,
            E2eeErrorCode::InvalidHello
        );
        assert_eq!(
            guest
                .complete_handshake(v_t.reply_hello.as_ref().unwrap())
                .unwrap_err()
                .code,
            E2eeErrorCode::InvalidHello
        );
    }

    #[test]
    fn rekey_for_peer_hello_converges_without_ping_pong_and_rejects_replay() {
        let e1 = initial_epoch_seed();
        let mut tech = E2eePeerSession::new("555444", "technician", None, e1);
        let mut guest1 = E2eePeerSession::new("555444", "guest", None, e1);
        let _th = tech.create_hello();
        let gh1 = guest1.create_hello();
        let v_t1 = tech.complete_handshake(&gh1).unwrap();
        let _ = guest1
            .complete_handshake(v_t1.reply_hello.as_ref().unwrap())
            .unwrap();

        let mut guest2 = E2eePeerSession::new("555444", "guest", None, 1);
        let gh2 = guest2.create_hello();

        let v_t2 = tech.rekey_for_peer_hello(&gh2).unwrap();
        let v_g2 = guest2
            .complete_handshake(v_t2.reply_hello.as_ref().unwrap())
            .unwrap();
        assert_eq!(tech.epoch, e1);
        assert_eq!(v_t2.sas_code, v_g2.sas_code);

        let f_tech = tech.encrypt(&WireMessage::Ping { ts: 99 }).unwrap();
        assert_eq!(f_tech.seq, 1);
        assert!(matches!(guest2.decrypt(&f_tech).unwrap(), WireMessage::Ping { ts: 99 }));

        assert_eq!(
            tech.rekey_for_peer_hello(&gh1).unwrap_err().code,
            E2eeErrorCode::InvalidHello
        );
        assert_eq!(
            tech.rekey_for_peer_hello(&gh2).unwrap_err().code,
            E2eeErrorCode::InvalidHello
        );
    }
}
