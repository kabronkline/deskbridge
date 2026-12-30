use crate::protocol::IceServerConfig;
use crate::turn_client::{
    allocate_turn_relays, TurnAllocationHandle, TurnInboundPacket, TurnOutboundPacket,
};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

pub const DC_CTL_LABEL: &str = "deskbridge-ctl";
pub const DC_MEDIA_LABEL: &str = "deskbridge-media";

pub const DC_CHUNK_MAGIC: [u8; 4] = *b"DBCH";
pub const DC_CHUNK_HEADER_BYTES: usize = 12;
pub const DC_MAX_PAYLOAD_BYTES: usize = 44 * 1024;
pub const DC_MAX_CHUNKS: u16 = 512;
pub const DC_REASSEMBLY_TTL: Duration = Duration::from_secs(5);
pub const DC_MAX_INFLIGHT: usize = 16;

const ICE_CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const P2P_STARTUP_WS_GRACE: Duration = Duration::from_millis(2500);
const STUN_GATHER_TIMEOUT: Duration = Duration::from_millis(800);
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const MEDIA_MAX_BUFFERED_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportPath {
    CloudflareRelay,
    DirectP2p,
    TurnRelay,
}

impl Default for TransportPath {
    fn default() -> Self {
        Self::CloudflareRelay
    }
}

impl TransportPath {
    pub fn label(self) -> &'static str {
        match self {
            Self::CloudflareRelay => "Cloudflare Relay (HTTPS)",
            Self::DirectP2p => "Direct P2P (UDP)",
            Self::TurnRelay => "Cloudflare TURN (UDP)",
        }
    }
}

pub enum P2pCmd {
    SetRemoteAnswer(String),
    AddRemoteIce(String),
    SendControl(String),
    Shutdown,
}

#[derive(Debug)]
pub enum P2pEvent {
    LocalOffer(String),
    LocalAnswer(String),
    Connected { path: TransportPath },
    MediaReady,
    PathChanged(TransportPath),
    InboundFrame { json: String },
    Disconnected { reason: String },
}

#[derive(Clone)]
pub struct P2pHandle {
    cmd_tx: mpsc::Sender<P2pCmd>,
    media_tx: mpsc::Sender<String>,
    ctl_ready: Arc<AtomicBool>,
    media_ready: Arc<AtomicBool>,
    started_at: Instant,
}

impl P2pHandle {
    pub fn is_ctl_ready(&self) -> bool {
        self.ctl_ready.load(Ordering::Acquire)
    }

    pub fn is_media_ready(&self) -> bool {
        self.media_ready.load(Ordering::Acquire)
    }

    pub fn is_in_startup_grace(&self) -> bool {
        !self.is_media_ready() && self.started_at.elapsed() < P2P_STARTUP_WS_GRACE
    }

    pub fn set_remote_answer(&self, sdp: String) {
        let _ = self.cmd_tx.try_send(P2pCmd::SetRemoteAnswer(sdp));
    }

    pub fn add_remote_ice(&self, candidate: String) {
        let _ = self.cmd_tx.try_send(P2pCmd::AddRemoteIce(candidate));
    }

    pub fn try_send_control(&self, json: String) -> bool {
        if !self.is_ctl_ready() {
            return false;
        }
        self.cmd_tx.try_send(P2pCmd::SendControl(json)).is_ok()
    }

    pub fn try_send_media(&self, json: String) -> bool {
        if !self.is_media_ready() {
            return false;
        }
        self.media_tx.try_send(json).is_ok()
    }

    pub fn shutdown(&self) {
        self.ctl_ready.store(false, Ordering::Release);
        self.media_ready.store(false, Ordering::Release);
        let _ = self.cmd_tx.try_send(P2pCmd::Shutdown);
    }
}

/// Encodes a UTF-8 wire payload for a WebRTC DataChannel.
/// Payloads <= 44 KB are sent verbatim as UTF-8 text; larger payloads are
/// split into binary `DBCH` chunks matching `packages/protocol/src/dcChunk.ts`.
pub fn encode_dc_chunks(json: &str, msg_id_counter: &mut u32) -> Vec<(bool, Vec<u8>)> {
    let raw = json.as_bytes();
    if raw.len() <= DC_MAX_PAYLOAD_BYTES {
        return vec![(false, raw.to_vec())];
    }

    let total_chunks = raw.len().div_ceil(DC_MAX_PAYLOAD_BYTES);
    if total_chunks > DC_MAX_CHUNKS as usize {
        return Vec::new();
    }

    *msg_id_counter = msg_id_counter.wrapping_add(1);
    let msg_id = *msg_id_counter;
    let total_u16 = total_chunks as u16;

    raw.chunks(DC_MAX_PAYLOAD_BYTES)
        .enumerate()
        .map(|(idx, slice)| {
            let mut pkt = Vec::with_capacity(DC_CHUNK_HEADER_BYTES + slice.len());
            pkt.extend_from_slice(&DC_CHUNK_MAGIC);
            pkt.extend_from_slice(&msg_id.to_be_bytes());
            pkt.extend_from_slice(&(idx as u16).to_be_bytes());
            pkt.extend_from_slice(&total_u16.to_be_bytes());
            pkt.extend_from_slice(slice);
            (true, pkt)
        })
        .collect()
}

struct InflightChunk {
    total_chunks: usize,
    chunks: Vec<Option<Vec<u8>>>,
    received: usize,
    total_bytes: usize,
    created_at: Instant,
}

#[derive(Default)]
pub struct DcReassembler {
    inflight: HashMap<u32, InflightChunk>,
    order: Vec<u32>,
}

impl DcReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, binary: bool, data: &[u8]) -> Option<String> {
        self.push_at(binary, data, Instant::now())
    }

    fn push_at(&mut self, binary: bool, data: &[u8], now: Instant) -> Option<String> {
        if !binary {
            return std::str::from_utf8(data).ok().map(str::to_string);
        }
        if data.len() < DC_CHUNK_HEADER_BYTES || data[..4] != DC_CHUNK_MAGIC {
            return None;
        }

        let msg_id = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        let chunk_idx = u16::from_be_bytes([data[8], data[9]]) as usize;
        let total_chunks = u16::from_be_bytes([data[10], data[11]]) as usize;

        if total_chunks == 0 || total_chunks > DC_MAX_CHUNKS as usize || chunk_idx >= total_chunks {
            return None;
        }

        // Evict expired inflight assemblies
        let expired: Vec<u32> = self
            .inflight
            .iter()
            .filter_map(|(id, item)| {
                if now.saturating_duration_since(item.created_at) > DC_REASSEMBLY_TTL {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect();
        for id in expired {
            self.remove_entry(id);
        }

        if let Some(existing) = self.inflight.get(&msg_id) {
            if existing.total_chunks != total_chunks {
                self.remove_entry(msg_id);
            }
        }

        if !self.inflight.contains_key(&msg_id) {
            while self.inflight.len() >= DC_MAX_INFLIGHT {
                if let Some(oldest) = self.order.first().copied() {
                    self.remove_entry(oldest);
                } else {
                    break;
                }
            }
            self.order.push(msg_id);
            self.inflight.insert(
                msg_id,
                InflightChunk {
                    total_chunks,
                    chunks: vec![None; total_chunks],
                    received: 0,
                    total_bytes: 0,
                    created_at: now,
                },
            );
        }

        let entry = self.inflight.get_mut(&msg_id)?;
        if entry.chunks[chunk_idx].is_none() {
            let slice = data[DC_CHUNK_HEADER_BYTES..].to_vec();
            entry.total_bytes += slice.len();
            entry.chunks[chunk_idx] = Some(slice);
            entry.received += 1;
        }

        if entry.received < entry.total_chunks {
            return None;
        }

        let completed = self.remove_entry(msg_id)?;
        let mut combined = Vec::with_capacity(completed.total_bytes);
        for part in completed.chunks.into_iter().flatten() {
            combined.extend_from_slice(&part);
        }
        String::from_utf8(combined).ok()
    }

    fn remove_entry(&mut self, msg_id: u32) -> Option<InflightChunk> {
        self.order.retain(|id| *id != msg_id);
        self.inflight.remove(&msg_id)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.inflight.len()
    }
}

pub fn build_stun_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0..2].copy_from_slice(&0x0001u16.to_be_bytes()); // Binding Request
    pkt[2..4].copy_from_slice(&0u16.to_be_bytes()); // Length = 0
    pkt[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    pkt[8..20].copy_from_slice(&tx_id);
    pkt
}

pub fn parse_stun_binding_response(buf: &[u8], expected_tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([buf[0], buf[1]]);
    let msg_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let cookie = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if msg_type != 0x0101 || cookie != STUN_MAGIC_COOKIE || &buf[8..20] != expected_tx_id {
        return None;
    }
    let attrs_end = 20usize.checked_add(msg_len)?.min(buf.len());
    let mut pos = 20usize;
    let mut fallback_mapped: Option<SocketAddr> = None;

    while pos + 4 <= attrs_end {
        let attr_type = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let attr_len = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > attrs_end {
            break;
        }
        let val = &buf[pos..pos + attr_len];
        match attr_type {
            // XOR-MAPPED-ADDRESS (RFC 5389 15.2)
            0x0020 if val.len() >= 8 && val[1] == 0x01 => {
                let port = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
                let raw_ip = u32::from_be_bytes([val[4], val[5], val[6], val[7]]);
                let ip = Ipv4Addr::from(raw_ip ^ STUN_MAGIC_COOKIE);
                return Some(SocketAddr::new(IpAddr::V4(ip), port));
            }
            0x0020 if val.len() >= 20 && val[1] == 0x02 => {
                let port = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
                let mut xor_mask = [0u8; 16];
                xor_mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                xor_mask[4..16].copy_from_slice(expected_tx_id);
                let mut ip_bytes = [0u8; 16];
                for i in 0..16 {
                    ip_bytes[i] = val[4 + i] ^ xor_mask[i];
                }
                let ip = Ipv6Addr::from(ip_bytes);
                return Some(SocketAddr::new(IpAddr::V6(ip), port));
            }
            // MAPPED-ADDRESS fallback
            0x0001 if val.len() >= 8 && val[1] == 0x01 && fallback_mapped.is_none() => {
                let port = u16::from_be_bytes([val[2], val[3]]);
                let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
                fallback_mapped = Some(SocketAddr::new(IpAddr::V4(ip), port));
            }
            _ => {}
        }
        let padded = (attr_len + 3) & !3;
        pos += padded;
    }

    fallback_mapped
}

fn discover_local_ipv4_addrs() -> Vec<Ipv4Addr> {
    let mut addrs = Vec::new();
    let mut seen = HashSet::new();

    // Primary outbound route IPv4 (no packets transmitted on UDP connect)
    if let Ok(probe) = StdUdpSocket::bind("0.0.0.0:0") {
        if probe.connect("1.1.1.1:80").is_ok() {
            if let Ok(SocketAddr::V4(v4)) = probe.local_addr() {
                let ip = *v4.ip();
                if !ip.is_unspecified() && !ip.is_loopback() && seen.insert(ip) {
                    addrs.push(ip);
                }
            }
        }
    }

    // Secondary interfaces discovered from OS network adapters
    let networks = sysinfo::Networks::new_with_refreshed_list();
    for (_name, data) in networks.list() {
        for net in data.ip_networks() {
            if let IpAddr::V4(ip) = net.addr {
                if !ip.is_unspecified()
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && seen.insert(ip)
                {
                    addrs.push(ip);
                }
            }
        }
    }

    if !seen.contains(&Ipv4Addr::LOCALHOST) {
        addrs.push(Ipv4Addr::LOCALHOST);
    }

    addrs
}

fn is_usable_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    let seg0 = ip.segments()[0];
    // Reject link-local fe80::/10
    (seg0 & 0xffc0) != 0xfe80
}

fn discover_local_ipv6_addrs() -> Vec<Ipv6Addr> {
    let mut addrs = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(probe) = StdUdpSocket::bind("[::]:0") {
        if probe.connect("[2606:4700:4700::1111]:80").is_ok() {
            if let Ok(SocketAddr::V6(v6)) = probe.local_addr() {
                let ip = *v6.ip();
                if is_usable_ipv6(ip) && seen.insert(ip) {
                    addrs.push(ip);
                }
            }
        }
    }

    let networks = sysinfo::Networks::new_with_refreshed_list();
    for (_name, data) in networks.list() {
        for net in data.ip_networks() {
            if let IpAddr::V6(ip) = net.addr {
                if is_usable_ipv6(ip) && seen.insert(ip) {
                    addrs.push(ip);
                }
            }
        }
    }

    addrs
}

async fn recv_optional_v6(
    sock: &Option<UdpSocket>,
    buf: &mut [u8],
) -> Option<std::io::Result<(usize, SocketAddr)>> {
    match sock {
        Some(s) => Some(s.recv_from(buf).await),
        None => std::future::pending().await,
    }
}

fn extract_stun_endpoints(ice_servers: &[IceServerConfig]) -> Vec<String> {
    let mut endpoints = Vec::new();
    let mut seen = HashSet::new();

    for srv in ice_servers {
        for raw_url in srv.urls_vec() {
            if let Some(rest) = raw_url.trim().strip_prefix("stun:") {
                let host_port = rest.split('?').next().unwrap_or(rest).trim();
                if !host_port.is_empty() {
                    let normalized = if host_port.contains(':') {
                        host_port.to_string()
                    } else {
                        format!("{host_port}:3478")
                    };
                    if seen.insert(normalized.clone()) {
                        endpoints.push(normalized);
                    }
                }
            }
        }
    }

    for default_stun in ["stun.cloudflare.com:3478", "stun.l.google.com:19302"] {
        if seen.insert(default_stun.to_string()) {
            endpoints.push(default_stun.to_string());
        }
    }

    endpoints
}

async fn gather_srflx_candidates(
    sock_v4: &UdpSocket,
    sock_v6: Option<&UdpSocket>,
    ice_servers: &[IceServerConfig],
) -> Vec<SocketAddr> {
    let endpoints = extract_stun_endpoints(ice_servers);
    let mut sent_txs: Vec<[u8; 12]> = Vec::new();

    for ep in endpoints.into_iter().take(4) {
        if let Ok(resolved) = tokio::net::lookup_host(ep.as_str()).await {
            let resolved_list: Vec<SocketAddr> = resolved.collect();
            if let Some(target_v4) = resolved_list.iter().find(|a| a.is_ipv4()).copied() {
                let tx_id: [u8; 12] = rand::thread_rng().gen();
                let req = build_stun_binding_request(tx_id);
                if sock_v4.send_to(&req, target_v4).await.is_ok() {
                    sent_txs.push(tx_id);
                }
            }
            if let (Some(s6), Some(target_v6)) =
                (sock_v6, resolved_list.iter().find(|a| a.is_ipv6()).copied())
            {
                let tx_id: [u8; 12] = rand::thread_rng().gen();
                let req = build_stun_binding_request(tx_id);
                if s6.send_to(&req, target_v6).await.is_ok() {
                    sent_txs.push(tx_id);
                }
            }
        }
    }

    if sent_txs.is_empty() {
        return Vec::new();
    }

    let mut public_addrs = Vec::new();
    let mut seen = HashSet::new();
    let mut buf4 = [0u8; 1500];
    let mut buf6 = [0u8; 1500];
    let sock_v6_opt = sock_v6.is_some();
    let deadline = tokio::time::Instant::now() + STUN_GATHER_TIMEOUT;

    while public_addrs.len() < 4 {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let remain = deadline - now;
        tokio::select! {
            _ = tokio::time::sleep(remain) => break,
            r4 = sock_v4.recv_from(&mut buf4) => {
                if let Ok((n, _src)) = r4 {
                    for tx_id in &sent_txs {
                        if let Some(mapped) = parse_stun_binding_response(&buf4[..n], tx_id) {
                            if seen.insert(mapped) {
                                public_addrs.push(mapped);
                            }
                        }
                    }
                }
            }
            r6 = async {
                match sock_v6 {
                    Some(s6) if sock_v6_opt => s6.recv_from(&mut buf6).await,
                    _ => std::future::pending().await,
                }
            } => {
                if let Ok((n, _src)) = r6 {
                    for tx_id in &sent_txs {
                        if let Some(mapped) = parse_stun_binding_response(&buf6[..n], tx_id) {
                            if seen.insert(mapped) {
                                public_addrs.push(mapped);
                            }
                        }
                    }
                }
            }
        }
    }

    public_addrs
}

fn is_transient_udp_recv_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::NetworkUnreachable
            | std::io::ErrorKind::HostUnreachable
    ) || matches!(err.raw_os_error(), Some(10054 | 10052 | 10040 | 10051 | 10065))
}

fn is_mdns_candidate(cand_str: &str) -> bool {
    cand_str
        .split_whitespace()
        .any(|tok| tok.ends_with(".local"))
}

fn normalize_remote_candidate_line(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_mdns_candidate(trimmed) {
        return None;
    }
    let stripped = trimmed.strip_prefix("a=").unwrap_or(trimmed).trim();
    if stripped.starts_with("candidate:") {
        Some(stripped.to_string())
    } else {
        None
    }
}

pub fn spawn_p2p_session(
    ice_servers: Vec<IceServerConfig>,
    event_tx: mpsc::UnboundedSender<P2pEvent>,
) -> P2pHandle {
    spawn_p2p_role(None, ice_servers, event_tx)
}

pub fn spawn_p2p_answerer(
    offer_sdp: String,
    ice_servers: Vec<IceServerConfig>,
    event_tx: mpsc::UnboundedSender<P2pEvent>,
) -> P2pHandle {
    spawn_p2p_role(Some(offer_sdp), ice_servers, event_tx)
}

fn spawn_p2p_role(
    remote_offer_sdp: Option<String>,
    ice_servers: Vec<IceServerConfig>,
    event_tx: mpsc::UnboundedSender<P2pEvent>,
) -> P2pHandle {
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<P2pCmd>(64);
    let (media_tx, mut media_rx) = mpsc::channel::<String>(4);
    let ctl_ready = Arc::new(AtomicBool::new(false));
    let media_ready = Arc::new(AtomicBool::new(false));
    let path = Arc::new(Mutex::new(TransportPath::CloudflareRelay));

    let ctl_ready_task = Arc::clone(&ctl_ready);
    let media_ready_task = Arc::clone(&media_ready);
    let path_task = Arc::clone(&path);

    tokio::spawn(async move {
        let socket_v4 = match UdpSocket::bind("0.0.0.0:0").await {
            Ok(s) => s,
            Err(err) => {
                let _ = event_tx.send(P2pEvent::Disconnected {
                    reason: format!("UDP socket bind failed: {err}"),
                });
                return;
            }
        };
        let local_v4_port = match socket_v4.local_addr() {
            Ok(a) => a.port(),
            Err(err) => {
                let _ = event_tx.send(P2pEvent::Disconnected {
                    reason: format!("UDP local addr unavailable: {err}"),
                });
                return;
            }
        };
        let socket_v6 = UdpSocket::bind("[::]:0").await.ok();
        let local_v6_port = socket_v6
            .as_ref()
            .and_then(|s| s.local_addr().ok())
            .map(|a| a.port())
            .unwrap_or(0);

        let local_v4_ips = discover_local_ipv4_addrs();
        let primary_v4_ip = *local_v4_ips.first().unwrap_or(&Ipv4Addr::LOCALHOST);
        let primary_v4_addr = SocketAddr::new(IpAddr::V4(primary_v4_ip), local_v4_port);
        let loopback_v4_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_v4_port);

        let local_v6_ips = if socket_v6.is_some() {
            discover_local_ipv6_addrs()
        } else {
            Vec::new()
        };
        let primary_v6_addr = local_v6_ips
            .first()
            .map(|ip| SocketAddr::new(IpAddr::V6(*ip), local_v6_port))
            .unwrap_or_else(|| SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), local_v6_port));
        let loopback_v6_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), local_v6_port);

        let (turn_in_tx, mut turn_in_rx) = mpsc::unbounded_channel::<TurnInboundPacket>();
        let (srflx_addrs, turn_relays): (Vec<SocketAddr>, Vec<TurnAllocationHandle>) = tokio::join!(
            gather_srflx_candidates(&socket_v4, socket_v6.as_ref(), &ice_servers),
            allocate_turn_relays(&ice_servers, turn_in_tx),
        );

        let mut rtc = Rtc::builder()
            .set_sctp_max_buffered_amount(1024 * 1024)
            .set_sctp_max_message_size(256 * 1024)
            .set_stats_interval(Some(Duration::from_secs(2)))
            .build(Instant::now());

        for ip in &local_v4_ips {
            let addr = SocketAddr::new(IpAddr::V4(*ip), local_v4_port);
            if let Ok(cand) = Candidate::host(addr, "udp") {
                rtc.add_local_candidate(cand);
            }
        }
        for ip in &local_v6_ips {
            let addr = SocketAddr::new(IpAddr::V6(*ip), local_v6_port);
            if let Ok(cand) = Candidate::host(addr, "udp") {
                rtc.add_local_candidate(cand);
            }
        }
        for pub_addr in &srflx_addrs {
            let local_base = if pub_addr.is_ipv6() {
                if local_v6_ips.is_empty() {
                    continue;
                }
                primary_v6_addr
            } else {
                primary_v4_addr
            };
            if let Ok(cand) = Candidate::server_reflexive(*pub_addr, local_base, "udp") {
                rtc.add_local_candidate(cand);
            }
        }

        let mut relay_map: HashMap<SocketAddr, mpsc::Sender<TurnOutboundPacket>> = HashMap::new();
        let mut relay_local_addrs: HashSet<SocketAddr> = HashSet::new();
        for rel in turn_relays {
            let cand_proto = "udp";
            if let Ok(cand) = Candidate::relayed(rel.relayed_addr, rel.local_base_addr, cand_proto) {
                rtc.add_local_candidate(cand);
                relay_local_addrs.insert(rel.relayed_addr);
                relay_map.insert(rel.relayed_addr, rel.outbound_tx);
            }
        }

        let mut pending_offer: Option<SdpPendingOffer> = None;
        if let Some(offer_sdp) = remote_offer_sdp {
            let parsed = match SdpOffer::from_sdp_string(&offer_sdp) {
                Ok(o) => o,
                Err(err) => {
                    let _ = event_tx.send(P2pEvent::Disconnected {
                        reason: format!("Invalid remote SDP offer: {err}"),
                    });
                    return;
                }
            };
            match rtc.sdp_api().accept_offer(parsed) {
                Ok(answer) => {
                    if event_tx
                        .send(P2pEvent::LocalAnswer(answer.to_sdp_string()))
                        .is_err()
                    {
                        return;
                    }
                }
                Err(err) => {
                    let _ = event_tx.send(P2pEvent::Disconnected {
                        reason: format!("Rejected remote SDP offer: {err}"),
                    });
                    return;
                }
            }
        } else {
            let (offer, pending) = {
                let mut changes = rtc.sdp_api();
                changes.add_channel(DC_CTL_LABEL.to_string());
                changes.add_channel_with_config(ChannelConfig {
                    label: DC_MEDIA_LABEL.to_string(),
                    ordered: true,
                    reliability: Reliability::Reliable,
                    ..Default::default()
                });
                match changes.apply() {
                    Some((o, p)) => (o, p),
                    None => {
                        let _ = event_tx.send(P2pEvent::Disconnected {
                            reason: "Failed to build WebRTC SDP offer".into(),
                        });
                        return;
                    }
                }
            };
            pending_offer = Some(pending);
            if event_tx
                .send(P2pEvent::LocalOffer(offer.to_sdp_string()))
                .is_err()
            {
                return;
            }
        }

        let mut ctl_cid: Option<ChannelId> = None;
        let mut media_cid: Option<ChannelId> = None;
        let mut msg_id_counter: u32 = rand::thread_rng().gen();
        let mut ctl_reassembler = DcReassembler::new();
        let mut media_reassembler = DcReassembler::new();
        let mut relay_remote_addrs: HashSet<SocketAddr> = HashSet::new();
        let mut disconnected_reason: Option<String> = None;
        let startup_deadline = tokio::time::Instant::now() + ICE_CONNECT_TIMEOUT;
        let mut recv_buf = vec![0u8; 4096];
        let mut recv_buf_v6 = vec![0u8; 4096];

        loop {
            // Drain str0m poll_output until Output::Timeout
            let next_timeout = loop {
                if !rtc.is_alive() {
                    if disconnected_reason.is_none() {
                        disconnected_reason = Some("WebRTC connection closed".into());
                    }
                    break Instant::now() + Duration::from_secs(60);
                }
                match rtc.poll_output() {
                    Ok(Output::Timeout(t)) => break t,
                    Ok(Output::Transmit(t)) => {
                        if let Some(turn_tx) = relay_map.get(&t.source) {
                            let _ = turn_tx.try_send(TurnOutboundPacket {
                                peer_addr: t.destination,
                                payload: t.contents.to_vec(),
                            });
                        } else if t.destination.is_ipv6() {
                            if let Some(s6) = &socket_v6 {
                                let _ = s6.send_to(&t.contents, t.destination).await;
                            }
                        } else {
                            let _ = socket_v4.send_to(&t.contents, t.destination).await;
                        }
                    }
                    Ok(Output::Event(ev)) => match ev {
                        Event::IceConnectionStateChange(state) => {
                            if state == IceConnectionState::Disconnected {
                                disconnected_reason = Some("ICE connection lost".into());
                                break Instant::now() + Duration::from_secs(60);
                            }
                        }
                        Event::PeerStats(stats) => {
                            if let Some(pair) = stats.selected_candidate_pair {
                                let via_turn = relay_remote_addrs.contains(&pair.remote.addr)
                                    || relay_local_addrs.contains(&pair.local.addr)
                                    || relay_remote_addrs.contains(&pair.local.addr);
                                let next_path = if via_turn {
                                    TransportPath::TurnRelay
                                } else {
                                    TransportPath::DirectP2p
                                };
                                let changed = {
                                    let mut guard = path_task.lock().expect("p2p path lock");
                                    if *guard != next_path {
                                        *guard = next_path;
                                        true
                                    } else {
                                        false
                                    }
                                };
                                if changed && ctl_cid.is_some() {
                                    let _ = event_tx.send(P2pEvent::PathChanged(next_path));
                                }
                            }
                        }
                        Event::ChannelOpen(cid, label) => {
                            if label == DC_CTL_LABEL {
                                ctl_cid = Some(cid);
                                ctl_ready_task.store(true, Ordering::Release);
                                let detected = {
                                    let mut guard = path_task.lock().expect("p2p path lock");
                                    if *guard == TransportPath::CloudflareRelay {
                                        *guard = TransportPath::DirectP2p;
                                    }
                                    *guard
                                };
                                let _ = event_tx.send(P2pEvent::Connected { path: detected });
                            } else if label == DC_MEDIA_LABEL {
                                media_cid = Some(cid);
                                media_ready_task.store(true, Ordering::Release);
                                let _ = event_tx.send(P2pEvent::MediaReady);
                            }
                        }
                        Event::ChannelData(cd) => {
                            let maybe_json = if Some(cd.id) == media_cid {
                                media_reassembler.push(cd.binary, &cd.data)
                            } else {
                                ctl_reassembler.push(cd.binary, &cd.data)
                            };
                            if let Some(json) = maybe_json {
                                let _ = event_tx.send(P2pEvent::InboundFrame { json });
                            }
                        }
                        Event::ChannelClose(cid) => {
                            if Some(cid) == ctl_cid {
                                ctl_cid = None;
                                ctl_ready_task.store(false, Ordering::Release);
                                disconnected_reason = Some("DataChannel closed".into());
                                break Instant::now() + Duration::from_secs(60);
                            } else if Some(cid) == media_cid {
                                media_cid = None;
                                media_ready_task.store(false, Ordering::Release);
                            }
                        }
                        Event::Closed => {
                            disconnected_reason = Some("DTLS/SCTP closed".into());
                            break Instant::now() + Duration::from_secs(60);
                        }
                        _ => {}
                    },
                    Err(err) => {
                        disconnected_reason = Some(format!("WebRTC engine error: {err}"));
                        break Instant::now() + Duration::from_secs(60);
                    }
                }
            };

            if disconnected_reason.is_some() {
                break;
            }

            let clamped_timeout = next_timeout.min(Instant::now() + Duration::from_secs(30));
            let rtc_tokio = tokio::time::Instant::from_std(clamped_timeout);
            let wait_instant = if ctl_cid.is_none() {
                rtc_tokio.min(startup_deadline)
            } else {
                rtc_tokio
            };

            tokio::select! {
                _ = tokio::time::sleep_until(wait_instant) => {
                    if ctl_cid.is_none() && tokio::time::Instant::now() >= startup_deadline {
                        disconnected_reason = Some("ICE negotiation timed out — using Cloudflare Edge WebSocket".into());
                        break;
                    }
                    let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                }

                recv_res = socket_v4.recv_from(&mut recv_buf) => {
                    match recv_res {
                        Ok((n, source)) => {
                            let destination = if source.ip().is_loopback() {
                                loopback_v4_addr
                            } else {
                                primary_v4_addr
                            };
                            if let Ok(parsed) = Receive::new(Protocol::Udp, source, destination, &recv_buf[..n]) {
                                let _ = rtc.handle_input(Input::Receive(Instant::now(), parsed));
                            }
                        }
                        Err(e) if is_transient_udp_recv_error(&e) => continue,
                        Err(e) => {
                            disconnected_reason = Some(format!("UDP socket receive failed: {e}"));
                            break;
                        }
                    }
                }

                Some(recv6_res) = recv_optional_v6(&socket_v6, &mut recv_buf_v6) => {
                    match recv6_res {
                        Ok((n, source)) => {
                            let destination = if source.ip().is_loopback() {
                                loopback_v6_addr
                            } else {
                                primary_v6_addr
                            };
                            if let Ok(parsed) = Receive::new(Protocol::Udp, source, destination, &recv_buf_v6[..n]) {
                                let _ = rtc.handle_input(Input::Receive(Instant::now(), parsed));
                            }
                        }
                        Err(e) if is_transient_udp_recv_error(&e) => continue,
                        Err(_) => {}
                    }
                }

                Some(turn_pkt) = turn_in_rx.recv() => {
                    if let Ok(parsed) = Receive::new(
                        Protocol::Udp,
                        turn_pkt.peer_addr,
                        turn_pkt.relayed_addr,
                        &turn_pkt.payload,
                    ) {
                        let _ = rtc.handle_input(Input::Receive(Instant::now(), parsed));
                    }
                }

                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    match cmd {
                        P2pCmd::SetRemoteAnswer(sdp) => {
                            if let Some(pending) = pending_offer.take() {
                                match SdpAnswer::from_sdp_string(&sdp) {
                                    Ok(answer) => {
                                        if let Err(err) = rtc.sdp_api().accept_answer(pending, answer) {
                                            disconnected_reason = Some(format!("SDP answer rejected: {err}"));
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        disconnected_reason = Some(format!("Invalid SDP answer: {err}"));
                                        break;
                                    }
                                }
                            }
                        }
                        P2pCmd::AddRemoteIce(raw_cand) => {
                            if let Some(line) = normalize_remote_candidate_line(&raw_cand) {
                                if let Ok(cand) = Candidate::from_sdp_string(&line) {
                                    if line.contains(" typ relay") {
                                        relay_remote_addrs.insert(cand.addr());
                                    }
                                    rtc.add_remote_candidate(cand);
                                }
                            }
                        }
                        P2pCmd::SendControl(json) => {
                            if let Some(cid) = ctl_cid {
                                write_json_to_channel(&mut rtc, cid, &json, &mut msg_id_counter, false);
                            }
                        }
                        P2pCmd::Shutdown => {
                            disconnected_reason = None;
                            let _ = rtc.close();
                            break;
                        }
                    }
                }

                Some(media_json) = media_rx.recv(), if media_cid.is_some() => {
                    if let Some(cid) = media_cid {
                        write_json_to_channel(&mut rtc, cid, &media_json, &mut msg_id_counter, true);
                    }
                }
            }
        }

        ctl_ready_task.store(false, Ordering::Release);
        media_ready_task.store(false, Ordering::Release);
        *path_task.lock().expect("p2p path lock") = TransportPath::CloudflareRelay;
        if let Some(reason) = disconnected_reason {
            let _ = event_tx.send(P2pEvent::Disconnected { reason });
        }
    });

    P2pHandle {
        cmd_tx,
        media_tx,
        ctl_ready,
        media_ready,
        started_at: Instant::now(),
    }
}

fn write_json_to_channel(
    rtc: &mut Rtc,
    cid: ChannelId,
    json: &str,
    msg_id_counter: &mut u32,
    check_backpressure: bool,
) -> bool {
    let chunks = encode_dc_chunks(json, msg_id_counter);
    if chunks.is_empty() {
        return false;
    }
    let Some(mut ch) = rtc.channel(cid) else {
        return false;
    };
    if check_backpressure && ch.buffered_amount() > MEDIA_MAX_BUFFERED_BYTES {
        return false;
    }
    for (binary, payload) in chunks {
        match ch.write(binary, &payload) {
            Ok(true) => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use str0m::change::SdpOffer;

    #[test]
    fn stun_binding_request_and_xor_mapped_ipv4_roundtrip() {
        let tx_id = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let req = build_stun_binding_request(tx_id);
        assert_eq!(req.len(), 20);
        assert_eq!(&req[0..2], &[0x00, 0x01]);
        assert_eq!(&req[4..8], &STUN_MAGIC_COOKIE.to_be_bytes());
        assert_eq!(&req[8..20], &tx_id);

        // Craft STUN Binding Success Response with XOR-MAPPED-ADDRESS = 203.0.113.45:54321
        let expected_ip = Ipv4Addr::new(203, 0, 113, 45);
        let expected_port: u16 = 54321;
        let xport = expected_port ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        let xip = u32::from(expected_ip) ^ STUN_MAGIC_COOKIE;

        let mut resp = Vec::new();
        resp.extend_from_slice(&0x0101u16.to_be_bytes()); // Binding Success
        resp.extend_from_slice(&12u16.to_be_bytes()); // 12 bytes of attributes
        resp.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp.extend_from_slice(&tx_id);
        // XOR-MAPPED-ADDRESS attribute (0x0020, len 8)
        resp.extend_from_slice(&0x0020u16.to_be_bytes());
        resp.extend_from_slice(&8u16.to_be_bytes());
        resp.push(0x00);
        resp.push(0x01); // IPv4 family
        resp.extend_from_slice(&xport.to_be_bytes());
        resp.extend_from_slice(&xip.to_be_bytes());

        let parsed = parse_stun_binding_response(&resp, &tx_id).expect("parsed mapped addr");
        assert_eq!(parsed, SocketAddr::new(IpAddr::V4(expected_ip), expected_port));

        // Wrong transaction ID must be rejected
        let wrong_tx = [9u8; 12];
        assert!(parse_stun_binding_response(&resp, &wrong_tx).is_none());
    }

    #[test]
    fn dc_chunker_small_and_large_out_of_order_roundtrip() {
        let mut msg_id = 0u32;
        let small = r#"{"type":"mouse_move","x":0.5,"y":0.5}"#;
        let small_pkts = encode_dc_chunks(small, &mut msg_id);
        assert_eq!(small_pkts.len(), 1);
        assert!(!small_pkts[0].0);
        assert_eq!(msg_id, 0);

        let mut reassembler = DcReassembler::new();
        assert_eq!(
            reassembler.push(small_pkts[0].0, &small_pkts[0].1).as_deref(),
            Some(small)
        );
        assert_eq!(reassembler.len(), 0);

        // Large payload (> 180 KB)
        let large = "DeskBridge-Tile-UDP-✓-".repeat(9000);
        assert!(large.len() > 180 * 1024);
        let large_pkts = encode_dc_chunks(&large, &mut msg_id);
        assert!(large_pkts.len() >= 5);
        assert_eq!(msg_id, 1);

        // Deliver in reverse order + duplicate packet
        let mut reversed: Vec<_> = large_pkts.into_iter().rev().collect();
        reversed.insert(1, reversed[0].clone());

        let mut assembled = None;
        for (bin, pkt) in reversed {
            assert!(bin);
            if let Some(done) = reassembler.push(bin, &pkt) {
                assert!(assembled.is_none());
                assembled = Some(done);
            }
        }
        assert_eq!(assembled.as_deref(), Some(large.as_str()));
        assert_eq!(reassembler.len(), 0);

        // Invalid magic / out-of-range header rejected cleanly
        assert!(reassembler.push(true, b"BAD!00000000rest").is_none());
        let mut bad_idx = Vec::from(&DC_CHUNK_MAGIC[..]);
        bad_idx.extend_from_slice(&7u32.to_be_bytes());
        bad_idx.extend_from_slice(&3u16.to_be_bytes()); // idx = 3
        bad_idx.extend_from_slice(&2u16.to_be_bytes()); // total = 2
        bad_idx.extend_from_slice(b"hi");
        assert!(reassembler.push(true, &bad_idx).is_none());
        assert_eq!(reassembler.len(), 0);
    }

    #[tokio::test]
    async fn str0m_loopback_direct_udp_p2p_handshake_and_channels() {
        let sock_a = StdUdpSocket::bind("127.0.0.1:0").expect("bind A");
        let sock_b = StdUdpSocket::bind("127.0.0.1:0").expect("bind B");
        sock_a.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
        sock_b.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
        let addr_a = sock_a.local_addr().unwrap();
        let addr_b = sock_b.local_addr().unwrap();

        let now = Instant::now();
        let mut rtc_a = Rtc::builder()
            .set_sctp_max_buffered_amount(1024 * 1024)
            .set_sctp_max_message_size(256 * 1024)
            .build(now);
        let mut rtc_b = Rtc::builder()
            .set_sctp_max_buffered_amount(1024 * 1024)
            .set_sctp_max_message_size(256 * 1024)
            .build(now);

        rtc_a.add_local_candidate(Candidate::host(addr_a, "udp").unwrap());
        rtc_b.add_local_candidate(Candidate::host(addr_b, "udp").unwrap());

        let mut changes = rtc_a.sdp_api();
        changes.add_channel(DC_CTL_LABEL.to_string());
        changes.add_channel_with_config(ChannelConfig {
            label: DC_MEDIA_LABEL.to_string(),
            ordered: false,
            reliability: Reliability::Reliable,
            ..Default::default()
        });
        let (offer, pending) = changes.apply().unwrap();
        let offer = SdpOffer::from_sdp_string(&offer.to_sdp_string()).unwrap();
        let answer = rtc_b.sdp_api().accept_offer(offer).unwrap();
        let answer = SdpAnswer::from_sdp_string(&answer.to_sdp_string()).unwrap();
        rtc_a.sdp_api().accept_answer(pending, answer).unwrap();

        let mut a_ctl: Option<ChannelId> = None;
        let mut a_media: Option<ChannelId> = None;
        let mut b_ctl: Option<ChannelId> = None;
        let mut b_media: Option<ChannelId> = None;
        let mut sent_test_payloads = false;
        let mut got_ctl = None;
        let mut got_media = None;
        let mut msg_id = 0u32;
        let mut reassembler_b = DcReassembler::new();
        let large_media = "JPEG-TILE-".repeat(12_500); // ~125 KB

        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && (got_ctl.is_none() || got_media.is_none()) {
            // Drain A
            loop {
                match rtc_a.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(t) => {
                        let _ = sock_a.send_to(&t.contents, t.destination);
                    }
                    Output::Event(Event::ChannelOpen(cid, label)) => {
                        if label == DC_CTL_LABEL {
                            a_ctl = Some(cid);
                        } else if label == DC_MEDIA_LABEL {
                            a_media = Some(cid);
                        }
                    }
                    _ => {}
                }
            }
            // Drain B
            loop {
                match rtc_b.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(t) => {
                        let _ = sock_b.send_to(&t.contents, t.destination);
                    }
                    Output::Event(Event::ChannelOpen(cid, label)) => {
                        if label == DC_CTL_LABEL {
                            b_ctl = Some(cid);
                        } else if label == DC_MEDIA_LABEL {
                            b_media = Some(cid);
                        }
                    }
                    Output::Event(Event::ChannelData(cd)) => {
                        if Some(cd.id) == b_ctl {
                            got_ctl = reassembler_b.push(cd.binary, &cd.data);
                        } else if Some(cd.id) == b_media {
                            if let Some(full) = reassembler_b.push(cd.binary, &cd.data) {
                                got_media = Some(full);
                            }
                        }
                    }
                    _ => {}
                }
            }

            if !sent_test_payloads && a_ctl.is_some() && a_media.is_some() {
                assert!(write_json_to_channel(
                    &mut rtc_a,
                    a_ctl.unwrap(),
                    r#"{"type":"ping","ts":123}"#,
                    &mut msg_id,
                    false
                ));
                assert!(write_json_to_channel(
                    &mut rtc_a,
                    a_media.unwrap(),
                    &large_media,
                    &mut msg_id,
                    true
                ));
                sent_test_payloads = true;
            }

            if let Ok((n, src)) = sock_a.recv_from(&mut buf) {
                if let Ok(rx) = Receive::new(Protocol::Udp, src, addr_a, &buf[..n]) {
                    let _ = rtc_a.handle_input(Input::Receive(Instant::now(), rx));
                }
            } else {
                let _ = rtc_a.handle_input(Input::Timeout(Instant::now()));
            }
            if let Ok((n, src)) = sock_b.recv_from(&mut buf) {
                if let Ok(rx) = Receive::new(Protocol::Udp, src, addr_b, &buf[..n]) {
                    let _ = rtc_b.handle_input(Input::Receive(Instant::now(), rx));
                }
            } else {
                let _ = rtc_b.handle_input(Input::Timeout(Instant::now()));
            }
        }

        assert_eq!(got_ctl.as_deref(), Some(r#"{"type":"ping","ts":123}"#));
        assert_eq!(got_media.as_deref(), Some(large_media.as_str()));
    }

    #[tokio::test]
    async fn spawn_p2p_session_and_answerer_loopback_roundtrip() {
        let (off_tx, mut off_rx) = mpsc::unbounded_channel();
        let (ans_ev_tx, mut ans_ev_rx) = mpsc::unbounded_channel();

        let offerer = spawn_p2p_session(Vec::new(), off_tx);
        let offer_sdp = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match off_rx.recv().await.expect("offerer event") {
                    P2pEvent::LocalOffer(sdp) => return sdp,
                    other => panic!("Unexpected offerer event before offer: {other:?}"),
                }
            }
        })
        .await
        .expect("offer timeout");

        let answerer = spawn_p2p_answerer(offer_sdp, Vec::new(), ans_ev_tx);
        let answer_sdp = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match ans_ev_rx.recv().await.expect("answerer event") {
                    P2pEvent::LocalAnswer(sdp) => return sdp,
                    other => panic!("Unexpected answerer event before answer: {other:?}"),
                }
            }
        })
        .await
        .expect("answer timeout");

        offerer.set_remote_answer(answer_sdp);

        let got_ctl = tokio::time::timeout(Duration::from_secs(8), async {
            let mut off_media_ready = false;
            let mut ans_ctl_ready = false;
            let mut sent = false;
            loop {
                tokio::select! {
                    Some(ev) = off_rx.recv() => {
                        if matches!(ev, P2pEvent::MediaReady) {
                            off_media_ready = true;
                        }
                    }
                    Some(ev) = ans_ev_rx.recv() => {
                        match ev {
                            P2pEvent::Connected { .. } => {
                                ans_ctl_ready = true;
                            }
                            P2pEvent::InboundFrame { json } => {
                                return json;
                            }
                            _ => {}
                        }
                    }
                }
                if off_media_ready && ans_ctl_ready && !sent {
                    assert!(offerer.try_send_media(r#"{"type":"ping","ts":777}"#.to_string()));
                    sent = true;
                }
            }
        })
        .await
        .expect("loopback frame timeout");

        assert_eq!(got_ctl, r#"{"type":"ping","ts":777}"#);
        offerer.shutdown();
        answerer.shutdown();
    }

    #[test]
    fn classifies_windows_udp_connreset_as_transient() {
        let win_connreset = std::io::Error::from_raw_os_error(10054);
        assert!(is_transient_udp_recv_error(&win_connreset));
        let kind_reset = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "icmp unreachable");
        assert!(is_transient_udp_recv_error(&kind_reset));
    }

    #[test]
    fn stun_binding_response_decodes_ipv6_xor_mapped_address() {
        let tx_id = [0x22u8; 12];
        let mut resp = vec![0x01, 0x01, 0x00, 24];
        resp.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        resp.extend_from_slice(&tx_id);
        let ip: Ipv6Addr = "2001:db8:85a3::8a2e:370:7334".parse().unwrap();
        let port: u16 = 54321;
        resp.extend_from_slice(&0x0020u16.to_be_bytes());
        resp.extend_from_slice(&20u16.to_be_bytes());
        resp.push(0);
        resp.push(0x02);
        let xor_port = port ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        resp.extend_from_slice(&xor_port.to_be_bytes());
        let mut mask = [0u8; 16];
        mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        mask[4..16].copy_from_slice(&tx_id);
        for (i, b) in ip.octets().iter().enumerate() {
            resp.push(b ^ mask[i]);
        }
        let parsed = parse_stun_binding_response(&resp, &tx_id).expect("parsed ipv6 srflx");
        assert_eq!(parsed, SocketAddr::new(IpAddr::V6(ip), port));
    }
}
