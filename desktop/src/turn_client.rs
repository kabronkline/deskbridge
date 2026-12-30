//! Native RFC 5766 / RFC 8656 TURN Client (UDP + TLS-over-TCP) for DeskBridge P2P.
//!
//! Used by `p2p.rs` so Desktop-to-Desktop sessions traverse strict NATs and UDP-blocking
//! corporate firewalls via the Technician's linked Cloudflare Realtime TURN server before
//! falling back to the signaling Worker WebSocket relay.

use crate::protocol::{IceServerConfig, IceUrls};
use crate::tls::shared_tls_config;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha1::Sha1;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

type HmacSha1 = Hmac<Sha1>;

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const ALLOCATE_TIMEOUT: Duration = Duration::from_millis(2200);
const REFRESH_INTERVAL: Duration = Duration::from_secs(240);

// STUN / TURN Message Types
const MSG_ALLOCATE_REQ: u16 = 0x0003;
const MSG_ALLOCATE_OK: u16 = 0x0103;
const MSG_ALLOCATE_ERR: u16 = 0x0113;
const MSG_REFRESH_REQ: u16 = 0x0004;
const MSG_CREATE_PERM_REQ: u16 = 0x0008;
const MSG_CHANNEL_BIND_REQ: u16 = 0x0009;
const MSG_CHANNEL_BIND_OK: u16 = 0x0109;
const MSG_SEND_INDICATION: u16 = 0x0016;
const MSG_DATA_INDICATION: u16 = 0x0017;

// STUN / TURN Attributes
const ATTR_USERNAME: u16 = 0x0006;
const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const ATTR_ERROR_CODE: u16 = 0x0009;
const ATTR_CHANNEL_NUMBER: u16 = 0x000C;
const ATTR_LIFETIME: u16 = 0x000D;
const ATTR_XOR_PEER_ADDRESS: u16 = 0x0012;
const ATTR_DATA: u16 = 0x0013;
const ATTR_REALM: u16 = 0x0014;
const ATTR_NONCE: u16 = 0x0015;
const ATTR_XOR_RELAYED_ADDRESS: u16 = 0x0016;
const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TurnTransport {
    Udp,
    Tcp,
    Tls,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TurnEndpoint {
    pub host: String,
    pub port: u16,
    pub transport: TurnTransport,
    pub username: String,
    pub credential: String,
}

#[derive(Debug, Clone)]
pub struct TurnOutboundPacket {
    pub peer_addr: SocketAddr,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct TurnInboundPacket {
    pub relayed_addr: SocketAddr,
    pub peer_addr: SocketAddr,
    pub payload: Vec<u8>,
}

pub struct TurnAllocationHandle {
    pub relayed_addr: SocketAddr,
    pub local_base_addr: SocketAddr,
    pub transport: TurnTransport,
    pub outbound_tx: mpsc::Sender<TurnOutboundPacket>,
}

/// Parses `turn:` and `turns:` ICE server entries with valid ephemeral credentials.
pub fn extract_turn_endpoints(ice_servers: &[IceServerConfig]) -> Vec<TurnEndpoint> {
    let mut endpoints = Vec::new();
    let mut seen = HashSet::new();

    for srv in ice_servers {
        let Some(user) = srv.username.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(cred) = srv
            .credential
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        for raw_url in srv.urls_vec() {
            if let Some(ep) = parse_turn_url(raw_url.trim(), user, cred) {
                let key = (ep.transport, ep.host.clone(), ep.port, ep.username.clone());
                if seen.insert(key) {
                    endpoints.push(ep);
                }
            }
        }
    }

    // Prioritize 1 UDP TURN (lowest overhead) and 1 TLS-over-TCP (firewall bypass), then backups
    endpoints.sort_by_key(|ep| match ep.transport {
        TurnTransport::Udp => 0u8,
        TurnTransport::Tls => 1u8,
        TurnTransport::Tcp => 2u8,
    });
    endpoints
}

fn parse_turn_url(raw: &str, username: &str, credential: &str) -> Option<TurnEndpoint> {
    let (is_turns, after_scheme) = if let Some(rest) = raw.strip_prefix("turns:") {
        (true, rest)
    } else if let Some(rest) = raw.strip_prefix("turn:") {
        (false, rest)
    } else {
        return None;
    };

    let (host_port_raw, query) = match after_scheme.split_once('?') {
        Some((hp, q)) => (hp.trim(), q.trim()),
        None => (after_scheme.trim(), ""),
    };
    if host_port_raw.is_empty() {
        return None;
    }

    let mut query_transport: Option<&str> = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case("transport") {
                query_transport = Some(v.trim());
            }
        }
    }

    let transport = if is_turns {
        TurnTransport::Tls
    } else if query_transport.is_some_and(|t| t.eq_ignore_ascii_case("tcp")) {
        TurnTransport::Tcp
    } else {
        TurnTransport::Udp
    };

    let default_port = if is_turns { 5349 } else { 3478 };
    let (host, port) = split_host_and_port(host_port_raw, default_port)?;

    Some(TurnEndpoint {
        host,
        port,
        transport,
        username: username.to_string(),
        credential: credential.to_string(),
    })
}

fn split_host_and_port(raw: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(rest) = raw.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        if let Some(p_str) = after.strip_prefix(':') {
            let port = p_str.parse::<u16>().ok()?;
            return Some((host.to_string(), port));
        }
        return Some((host.to_string(), default_port));
    }
    if let Some((h, p_str)) = raw.rsplit_once(':') {
        if !h.contains(':') {
            let port = p_str.parse::<u16>().ok()?;
            return Some((h.to_string(), port));
        }
    }
    Some((raw.to_string(), default_port))
}

/// Allocates up to 1 UDP TURN relay and 1 TLS-over-TCP TURN relay in parallel.
pub async fn allocate_turn_relays(
    ice_servers: &[IceServerConfig],
    inbound_tx: mpsc::UnboundedSender<TurnInboundPacket>,
) -> Vec<TurnAllocationHandle> {
    let endpoints = extract_turn_endpoints(ice_servers);
    if endpoints.is_empty() {
        return Vec::new();
    }

    let udp_ep = endpoints
        .iter()
        .find(|e| e.transport == TurnTransport::Udp)
        .cloned();
    let tls_ep = endpoints
        .iter()
        .find(|e| e.transport == TurnTransport::Tls)
        .cloned()
        .or_else(|| {
            endpoints
                .iter()
                .find(|e| e.transport == TurnTransport::Tcp)
                .cloned()
        });

    let mut handles = Vec::new();
    let (r_udp, r_tls) = tokio::join!(
        async {
            match udp_ep {
                Some(ep) => tokio::time::timeout(
                    ALLOCATE_TIMEOUT,
                    allocate_single(ep, inbound_tx.clone()),
                )
                .await
                .ok()
                .and_then(|r| r.ok()),
                None => None,
            }
        },
        async {
            match tls_ep {
                Some(ep) => tokio::time::timeout(
                    ALLOCATE_TIMEOUT,
                    allocate_single(ep, inbound_tx.clone()),
                )
                .await
                .ok()
                .and_then(|r| r.ok()),
                None => None,
            }
        }
    );

    if let Some(h) = r_udp {
        handles.push(h);
    }
    if let Some(h) = r_tls {
        handles.push(h);
    }
    handles
}

enum TurnTransportIo {
    Udp(Arc<UdpSocket>, SocketAddr),
    Tcp(tokio::io::ReadHalf<TcpStream>, tokio::io::WriteHalf<TcpStream>),
    Tls(
        tokio::io::ReadHalf<tokio_rustls::client::TlsStream<TcpStream>>,
        tokio::io::WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>,
    ),
}

async fn connect_transport(ep: &TurnEndpoint) -> Result<(TurnTransportIo, SocketAddr), String> {
    let resolved = tokio::net::lookup_host((ep.host.as_str(), ep.port))
        .await
        .map_err(|e| format!("DNS lookup failed for {}:{}: {e}", ep.host, ep.port))?
        .collect::<Vec<_>>();

    let server_addr = resolved
        .iter()
        .find(|a| a.is_ipv4())
        .or_else(|| resolved.first())
        .copied()
        .ok_or_else(|| format!("No IP resolved for {}:{}", ep.host, ep.port))?;

    match ep.transport {
        TurnTransport::Udp => {
            let bind_addr = if server_addr.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            };
            let sock = UdpSocket::bind(bind_addr)
                .await
                .map_err(|e| format!("TURN UDP bind failed: {e}"))?;
            sock.connect(server_addr)
                .await
                .map_err(|e| format!("TURN UDP connect failed: {e}"))?;
            let local_addr = sock
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
            Ok((TurnTransportIo::Udp(Arc::new(sock), server_addr), local_addr))
        }
        TurnTransport::Tcp => {
            let stream = TcpStream::connect(server_addr)
                .await
                .map_err(|e| format!("TURN TCP connect failed: {e}"))?;
            let _ = stream.set_nodelay(true);
            let local_addr = stream
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
            let (r, w) = tokio::io::split(stream);
            Ok((TurnTransportIo::Tcp(r, w), local_addr))
        }
        TurnTransport::Tls => {
            let stream = TcpStream::connect(server_addr)
                .await
                .map_err(|e| format!("TURN TLS TCP connect failed: {e}"))?;
            let _ = stream.set_nodelay(true);
            let local_addr = stream
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
            let sni = rustls::pki_types::ServerName::try_from(ep.host.clone())
                .map_err(|e| format!("Invalid TURN TLS host {}: {e}", ep.host))?;
            let connector = TlsConnector::from(shared_tls_config());
            let tls_stream = connector
                .connect(sni, stream)
                .await
                .map_err(|e| format!("TURN TLS handshake failed: {e}"))?;
            let (r, w) = tokio::io::split(tls_stream);
            Ok((TurnTransportIo::Tls(r, w), local_addr))
        }
    }
}

async fn send_raw(io: &mut TurnTransportIo, data: &[u8]) -> Result<(), String> {
    match io {
        TurnTransportIo::Udp(sock, _) => sock
            .send(data)
            .await
            .map(|_| ())
            .map_err(|e| format!("TURN UDP send failed: {e}")),
        TurnTransportIo::Tcp(_, w) => w
            .write_all(data)
            .await
            .map_err(|e| format!("TURN TCP send failed: {e}")),
        TurnTransportIo::Tls(_, w) => w
            .write_all(data)
            .await
            .map_err(|e| format!("TURN TLS send failed: {e}")),
    }
}

async fn recv_framed_message(io: &mut TurnTransportIo) -> Result<Vec<u8>, String> {
    match io {
        TurnTransportIo::Udp(sock, _) => {
            let mut buf = vec![0u8; 4096];
            let n = sock
                .recv(&mut buf)
                .await
                .map_err(|e| format!("TURN UDP recv failed: {e}"))?;
            buf.truncate(n);
            Ok(buf)
        }
        TurnTransportIo::Tcp(r, _) => recv_stream_packet(r).await,
        TurnTransportIo::Tls(r, _) => recv_stream_packet(r).await,
    }
}

async fn recv_stream_packet<R: AsyncRead + Unpin>(r: &mut R) -> Result<Vec<u8>, String> {
    let mut hdr = [0u8; 4];
    r.read_exact(&mut hdr)
        .await
        .map_err(|e| format!("TURN stream header EOF/err: {e}"))?;
    let payload_len = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
    if payload_len > 65535 {
        return Err("Oversized TURN stream packet".into());
    }
    let prefix_bits = hdr[0] & 0xC0;
    let total_body = if prefix_bits == 0x00 {
        // STUN message: 16 bytes remain in 20-byte header + STUN payload
        16usize + payload_len
    } else if prefix_bits == 0x40 {
        // RFC 5766 ChannelData over TCP/TLS: 4-byte padded after payload
        let pad = (4 - (payload_len % 4)) % 4;
        payload_len + pad
    } else {
        return Err(format!("Unexpected TURN stream framing byte 0x{:02x}", hdr[0]));
    };

    let mut pkt = vec![0u8; 4 + total_body];
    pkt[..4].copy_from_slice(&hdr);
    if total_body > 0 {
        r.read_exact(&mut pkt[4..])
            .await
            .map_err(|e| format!("TURN stream body EOF/err: {e}"))?;
    }
    // Trim ChannelData stream padding cleanly while keeping raw header + payload_len
    if prefix_bits == 0x40 {
        pkt.truncate(4 + payload_len);
    }
    Ok(pkt)
}

async fn allocate_single(
    ep: TurnEndpoint,
    inbound_tx: mpsc::UnboundedSender<TurnInboundPacket>,
) -> Result<TurnAllocationHandle, String> {
    let (mut io, local_base_addr) = connect_transport(&ep).await?;

    // Unauthenticated Allocate to obtain REALM + NONCE
    let tx1: [u8; 12] = rand::thread_rng().gen();
    let req1 = build_allocate_request(tx1, None, None, None, None, 600);
    send_raw(&mut io, &req1).await?;

    let mut realm = String::new();
    let mut nonce = String::new();
    let mut relayed_addr: Option<SocketAddr> = None;

    for _ in 0..8 {
        let pkt = recv_framed_message(&mut io).await?;
        let Some(msg) = parse_stun_message(&pkt) else {
            continue;
        };
        if msg.tx_id != tx1 {
            continue;
        }
        if msg.msg_type == MSG_ALLOCATE_OK {
            relayed_addr = msg.xor_relayed_addr;
            break;
        }
        if msg.msg_type == MSG_ALLOCATE_ERR {
            if let Some(r) = msg.realm {
                realm = r;
            }
            if let Some(n) = msg.nonce {
                nonce = n;
            }
            if msg.error_code != Some(401) {
                return Err(format!("TURN Allocate failed with {:?}", msg.error_code));
            }
            break;
        }
    }

    if relayed_addr.is_none() {
        if realm.is_empty() || nonce.is_empty() {
            return Err("TURN server 401 omitted REALM or NONCE".into());
        }
        let mut key = compute_long_term_key(&ep.username, &realm, &ep.credential);
        for attempt in 0..2 {
            let tx2: [u8; 12] = rand::thread_rng().gen();
            let req2 = build_allocate_request(
                tx2,
                Some(&ep.username),
                Some(&realm),
                Some(&nonce),
                Some(&key),
                600,
            );
            send_raw(&mut io, &req2).await?;

            loop {
                let pkt = recv_framed_message(&mut io).await?;
                let Some(msg) = parse_stun_message(&pkt) else {
                    continue;
                };
                if msg.tx_id != tx2 {
                    continue;
                }
                if msg.msg_type == MSG_ALLOCATE_OK {
                    relayed_addr = msg.xor_relayed_addr;
                    break;
                }
                if msg.msg_type == MSG_ALLOCATE_ERR {
                    if msg.error_code == Some(438) && attempt == 0 {
                        if let Some(n) = msg.nonce {
                            nonce = n;
                        }
                        if let Some(r) = msg.realm {
                            realm = r;
                            key = compute_long_term_key(&ep.username, &realm, &ep.credential);
                        }
                        break;
                    }
                    return Err(format!(
                        "Authenticated TURN Allocate rejected ({:?})",
                        msg.error_code
                    ));
                }
            }
            if relayed_addr.is_some() {
                break;
            }
        }
    }

    let relayed_addr = relayed_addr.ok_or_else(|| "No XOR-RELAYED-ADDRESS returned".to_string())?;
    let key = (!realm.is_empty())
        .then(|| compute_long_term_key(&ep.username, &realm, &ep.credential));

    let (outbound_tx, outbound_rx) = mpsc::channel::<TurnOutboundPacket>(64);
    let transport = ep.transport;

    tokio::spawn(run_turn_allocation_loop(
        ep,
        io,
        relayed_addr,
        realm,
        nonce,
        key,
        outbound_rx,
        inbound_tx,
    ));

    Ok(TurnAllocationHandle {
        relayed_addr,
        local_base_addr,
        transport,
        outbound_tx,
    })
}

async fn run_turn_allocation_loop(
    ep: TurnEndpoint,
    io: TurnTransportIo,
    relayed_addr: SocketAddr,
    mut realm: String,
    mut nonce: String,
    mut key: Option<[u8; 16]>,
    mut outbound_rx: mpsc::Receiver<TurnOutboundPacket>,
    inbound_tx: mpsc::UnboundedSender<TurnInboundPacket>,
) {
    let is_stream = ep.transport != TurnTransport::Udp;
    let (mut writer, reader) = split_turn_rw(io);

    let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let inbound_for_reader = inbound_tx.clone();
    tokio::spawn(async move {
        let mut r = reader;
        loop {
            let pkt = match recv_reader(&mut r).await {
                Ok(p) => p,
                Err(_) => break,
            };
            if pkt.len() >= 4 && (pkt[0] & 0xC0) == 0x40 {
                let channel = u16::from_be_bytes([pkt[0], pkt[1]]);
                let len = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
                if pkt.len() >= 4 + len {
                    let _ = ctrl_tx.send(encode_reader_channel_msg(channel, &pkt[4..4 + len]));
                }
                continue;
            }
            if let Some(msg) = parse_stun_message(&pkt) {
                if msg.msg_type == MSG_DATA_INDICATION {
                    if let (Some(peer), Some(data)) = (msg.xor_peer_addr, msg.data) {
                        let _ = inbound_for_reader.send(TurnInboundPacket {
                            relayed_addr,
                            peer_addr: peer,
                            payload: data,
                        });
                    }
                } else if msg.msg_type == MSG_CHANNEL_BIND_OK
                    || msg.msg_type == MSG_ALLOCATE_ERR
                    || msg.nonce.is_some()
                {
                    let _ = ctrl_tx.send(pkt);
                }
            }
        }
    });

    let mut permitted_ips: HashSet<IpAddr> = HashSet::new();
    let mut channel_by_peer: HashMap<SocketAddr, u16> = HashMap::new();
    let mut peer_by_channel: HashMap<u16, SocketAddr> = HashMap::new();
    let mut bound_channels: HashSet<u16> = HashSet::new();
    let mut bind_tx_to_channel: HashMap<[u8; 12], u16> = HashMap::new();
    let mut next_channel: u16 = 0x4000;
    let mut refresh_ticker = tokio::time::interval(REFRESH_INTERVAL);
    refresh_ticker.tick().await;

    loop {
        tokio::select! {
            _ = refresh_ticker.tick() => {
                if let Some(k) = key.as_ref() {
                    let tx: [u8; 12] = rand::thread_rng().gen();
                    let req = build_refresh_request(tx, Some(&ep.username), Some(&realm), Some(&nonce), Some(k), 600);
                    if write_turn(&mut writer, &req).await.is_err() {
                        break;
                    }
                    for peer_ip in permitted_ips.iter().copied() {
                        let tx_p: [u8; 12] = rand::thread_rng().gen();
                        let perm = build_create_permission_request(
                            tx_p,
                            peer_ip,
                            Some(&ep.username),
                            Some(&realm),
                            Some(&nonce),
                            Some(k),
                        );
                        if write_turn(&mut writer, &perm).await.is_err() {
                            break;
                        }
                    }
                }
            }

            maybe_pkt = outbound_rx.recv() => {
                let Some(pkt) = maybe_pkt else {
                    break;
                };
                if permitted_ips.insert(pkt.peer_addr.ip()) {
                    let tx_p: [u8; 12] = rand::thread_rng().gen();
                    let perm = build_create_permission_request(
                        tx_p,
                        pkt.peer_addr.ip(),
                        key.as_ref().map(|_| ep.username.as_str()),
                        (!realm.is_empty()).then_some(realm.as_str()),
                        (!nonce.is_empty()).then_some(nonce.as_str()),
                        key.as_ref(),
                    );
                    if write_turn(&mut writer, &perm).await.is_err() {
                        break;
                    }
                }

                let ch = if let Some(&ch) = channel_by_peer.get(&pkt.peer_addr) {
                    ch
                } else {
                    let ch = next_channel;
                    next_channel = if next_channel >= 0x7FFE { 0x4000 } else { next_channel + 1 };
                    channel_by_peer.insert(pkt.peer_addr, ch);
                    peer_by_channel.insert(ch, pkt.peer_addr);
                    let tx_cb: [u8; 12] = rand::thread_rng().gen();
                    bind_tx_to_channel.insert(tx_cb, ch);
                    let bind_req = build_channel_bind_request(
                        tx_cb,
                        ch,
                        pkt.peer_addr,
                        key.as_ref().map(|_| ep.username.as_str()),
                        (!realm.is_empty()).then_some(realm.as_str()),
                        (!nonce.is_empty()).then_some(nonce.as_str()),
                        key.as_ref(),
                    );
                    if write_turn(&mut writer, &bind_req).await.is_err() {
                        break;
                    }
                    ch
                };

                if bound_channels.contains(&ch) {
                    let frame = build_channel_data_frame(ch, &pkt.payload, is_stream);
                    if write_turn(&mut writer, &frame).await.is_err() {
                        break;
                    }
                } else {
                    let ind = build_send_indication(pkt.peer_addr, &pkt.payload);
                    if write_turn(&mut writer, &ind).await.is_err() {
                        break;
                    }
                }
            }

            maybe_ctrl = ctrl_rx.recv() => {
                let Some(buf) = maybe_ctrl else {
                    break;
                };
                if let Some((ch, data)) = decode_reader_channel_msg(&buf) {
                    if let Some(&peer_addr) = peer_by_channel.get(&ch) {
                        let _ = inbound_tx.send(TurnInboundPacket {
                            relayed_addr,
                            peer_addr,
                            payload: data.to_vec(),
                        });
                    }
                    continue;
                }
                if let Some(msg) = parse_stun_message(&buf) {
                    if let Some(n) = msg.nonce {
                        nonce = n;
                    }
                    if let Some(r) = msg.realm {
                        realm = r;
                        key = Some(compute_long_term_key(&ep.username, &realm, &ep.credential));
                    }
                    if msg.msg_type == MSG_CHANNEL_BIND_OK {
                        if let Some(ch) = bind_tx_to_channel.remove(&msg.tx_id) {
                            bound_channels.insert(ch);
                        }
                    }
                }
            }
        }
    }
}

enum TurnReader {
    Udp(Arc<UdpSocket>),
    Tcp(tokio::io::ReadHalf<TcpStream>),
    Tls(tokio::io::ReadHalf<tokio_rustls::client::TlsStream<TcpStream>>),
}

enum TurnWriter {
    Udp(Arc<UdpSocket>),
    Tcp(tokio::io::WriteHalf<TcpStream>),
    Tls(tokio::io::WriteHalf<tokio_rustls::client::TlsStream<TcpStream>>),
}

fn split_turn_rw(io: TurnTransportIo) -> (TurnWriter, TurnReader) {
    match io {
        TurnTransportIo::Udp(sock, _) => (TurnWriter::Udp(Arc::clone(&sock)), TurnReader::Udp(sock)),
        TurnTransportIo::Tcp(r, w) => (TurnWriter::Tcp(w), TurnReader::Tcp(r)),
        TurnTransportIo::Tls(r, w) => (TurnWriter::Tls(w), TurnReader::Tls(r)),
    }
}

async fn write_turn(w: &mut TurnWriter, data: &[u8]) -> Result<(), ()> {
    match w {
        TurnWriter::Udp(sock) => sock.send(data).await.map(|_| ()).map_err(|_| ()),
        TurnWriter::Tcp(stream) => stream.write_all(data).await.map_err(|_| ()),
        TurnWriter::Tls(stream) => stream.write_all(data).await.map_err(|_| ()),
    }
}

async fn recv_reader(r: &mut TurnReader) -> Result<Vec<u8>, ()> {
    match r {
        TurnReader::Udp(sock) => {
            let mut buf = vec![0u8; 4096];
            let n = sock.recv(&mut buf).await.map_err(|_| ())?;
            buf.truncate(n);
            Ok(buf)
        }
        TurnReader::Tcp(stream) => recv_stream_packet(stream).await.map_err(|_| ()),
        TurnReader::Tls(stream) => recv_stream_packet(stream).await.map_err(|_| ()),
    }
}

fn encode_reader_channel_msg(channel: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + data.len());
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    out
}

fn decode_reader_channel_msg(buf: &[u8]) -> Option<(u16, &[u8])> {
    if buf.len() < 4 || (buf[0] & 0xC0) != 0x40 {
        return None;
    }
    let ch = u16::from_be_bytes([buf[0], buf[1]]);
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    if buf.len() < 4 + len {
        return None;
    }
    Some((ch, &buf[4..4 + len]))
}

pub fn build_channel_data_frame(channel: u16, data: &[u8], pad_to_4: bool) -> Vec<u8> {
    let pad = if pad_to_4 { (4 - (data.len() % 4)) % 4 } else { 0 };
    let mut pkt = Vec::with_capacity(4 + data.len() + pad);
    pkt.extend_from_slice(&channel.to_be_bytes());
    pkt.extend_from_slice(&(data.len() as u16).to_be_bytes());
    pkt.extend_from_slice(data);
    pkt.resize(4 + data.len() + pad, 0);
    pkt
}

// ============================================================================
// STUN / TURN Wire Serialization & Integrity
// ============================================================================

fn append_attr(pkt: &mut Vec<u8>, attr_type: u16, value: &[u8]) {
    pkt.extend_from_slice(&attr_type.to_be_bytes());
    pkt.extend_from_slice(&(value.len() as u16).to_be_bytes());
    pkt.extend_from_slice(value);
    let pad = (4 - (value.len() % 4)) % 4;
    for _ in 0..pad {
        pkt.push(0);
    }
}

fn encode_xor_addr(addr: SocketAddr, tx_id: &[u8; 12]) -> Vec<u8> {
    let mut v = Vec::with_capacity(20);
    let xor_port = addr.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
    v.push(0);
    match addr {
        SocketAddr::V4(v4) => {
            v.push(0x01);
            v.extend_from_slice(&xor_port.to_be_bytes());
            let ip_u32 = u32::from_be_bytes(v4.ip().octets()) ^ STUN_MAGIC_COOKIE;
            v.extend_from_slice(&ip_u32.to_be_bytes());
        }
        SocketAddr::V6(v6) => {
            v.push(0x02);
            v.extend_from_slice(&xor_port.to_be_bytes());
            let mut mask = [0u8; 16];
            mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
            mask[4..16].copy_from_slice(tx_id);
            let octets = v6.ip().octets();
            for i in 0..16 {
                v.push(octets[i] ^ mask[i]);
            }
        }
    }
    v
}

fn start_stun_packet(msg_type: u16, tx_id: [u8; 12]) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(128);
    pkt.extend_from_slice(&msg_type.to_be_bytes());
    pkt.extend_from_slice(&0u16.to_be_bytes());
    pkt.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    pkt.extend_from_slice(&tx_id);
    pkt
}

fn finish_stun_packet(
    mut pkt: Vec<u8>,
    username: Option<&str>,
    realm: Option<&str>,
    nonce: Option<&str>,
    integrity_key: Option<&[u8; 16]>,
) -> Vec<u8> {
    if let (Some(u), Some(r), Some(n), Some(k)) = (username, realm, nonce, integrity_key) {
        append_attr(&mut pkt, ATTR_USERNAME, u.as_bytes());
        append_attr(&mut pkt, ATTR_REALM, r.as_bytes());
        append_attr(&mut pkt, ATTR_NONCE, n.as_bytes());
        let len_with_integrity = (pkt.len() - 20 + 24) as u16;
        pkt[2..4].copy_from_slice(&len_with_integrity.to_be_bytes());
        let mut mac = HmacSha1::new_from_slice(k).expect("HMAC-SHA1 accepts 16B key");
        mac.update(&pkt);
        let tag = mac.finalize().into_bytes();
        pkt.extend_from_slice(&ATTR_MESSAGE_INTEGRITY.to_be_bytes());
        pkt.extend_from_slice(&20u16.to_be_bytes());
        pkt.extend_from_slice(&tag);
    } else {
        let len = (pkt.len() - 20) as u16;
        pkt[2..4].copy_from_slice(&len.to_be_bytes());
    }
    pkt
}

pub fn build_allocate_request(
    tx_id: [u8; 12],
    username: Option<&str>,
    realm: Option<&str>,
    nonce: Option<&str>,
    integrity_key: Option<&[u8; 16]>,
    lifetime_secs: u32,
) -> Vec<u8> {
    let mut pkt = start_stun_packet(MSG_ALLOCATE_REQ, tx_id);
    append_attr(&mut pkt, ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]);
    append_attr(&mut pkt, ATTR_LIFETIME, &lifetime_secs.to_be_bytes());
    finish_stun_packet(pkt, username, realm, nonce, integrity_key)
}

fn build_refresh_request(
    tx_id: [u8; 12],
    username: Option<&str>,
    realm: Option<&str>,
    nonce: Option<&str>,
    integrity_key: Option<&[u8; 16]>,
    lifetime_secs: u32,
) -> Vec<u8> {
    let mut pkt = start_stun_packet(MSG_REFRESH_REQ, tx_id);
    append_attr(&mut pkt, ATTR_LIFETIME, &lifetime_secs.to_be_bytes());
    finish_stun_packet(pkt, username, realm, nonce, integrity_key)
}

fn build_create_permission_request(
    tx_id: [u8; 12],
    peer_ip: IpAddr,
    username: Option<&str>,
    realm: Option<&str>,
    nonce: Option<&str>,
    integrity_key: Option<&[u8; 16]>,
) -> Vec<u8> {
    let mut pkt = start_stun_packet(MSG_CREATE_PERM_REQ, tx_id);
    let xpeer = encode_xor_addr(SocketAddr::new(peer_ip, 0), &tx_id);
    append_attr(&mut pkt, ATTR_XOR_PEER_ADDRESS, &xpeer);
    finish_stun_packet(pkt, username, realm, nonce, integrity_key)
}

fn build_channel_bind_request(
    tx_id: [u8; 12],
    channel: u16,
    peer_addr: SocketAddr,
    username: Option<&str>,
    realm: Option<&str>,
    nonce: Option<&str>,
    integrity_key: Option<&[u8; 16]>,
) -> Vec<u8> {
    let mut pkt = start_stun_packet(MSG_CHANNEL_BIND_REQ, tx_id);
    let mut ch_attr = [0u8; 4];
    ch_attr[0..2].copy_from_slice(&channel.to_be_bytes());
    append_attr(&mut pkt, ATTR_CHANNEL_NUMBER, &ch_attr);
    let xpeer = encode_xor_addr(peer_addr, &tx_id);
    append_attr(&mut pkt, ATTR_XOR_PEER_ADDRESS, &xpeer);
    finish_stun_packet(pkt, username, realm, nonce, integrity_key)
}

pub fn build_send_indication(peer_addr: SocketAddr, payload: &[u8]) -> Vec<u8> {
    let tx_id: [u8; 12] = rand::thread_rng().gen();
    let mut pkt = start_stun_packet(MSG_SEND_INDICATION, tx_id);
    let xpeer = encode_xor_addr(peer_addr, &tx_id);
    append_attr(&mut pkt, ATTR_XOR_PEER_ADDRESS, &xpeer);
    append_attr(&mut pkt, ATTR_DATA, payload);
    finish_stun_packet(pkt, None, None, None, None)
}

#[derive(Debug, Default)]
pub struct ParsedTurnMessage {
    pub msg_type: u16,
    pub tx_id: [u8; 12],
    pub xor_relayed_addr: Option<SocketAddr>,
    pub xor_peer_addr: Option<SocketAddr>,
    pub realm: Option<String>,
    pub nonce: Option<String>,
    pub error_code: Option<u16>,
    pub data: Option<Vec<u8>>,
}

pub fn parse_stun_message(buf: &[u8]) -> Option<ParsedTurnMessage> {
    if buf.len() < 20 || (buf[0] & 0xC0) != 0x00 {
        return None;
    }
    let cookie = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if cookie != STUN_MAGIC_COOKIE {
        return None;
    }
    let msg_type = u16::from_be_bytes([buf[0], buf[1]]);
    let msg_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let mut tx_id = [0u8; 12];
    tx_id.copy_from_slice(&buf[8..20]);

    let attrs_end = 20usize.checked_add(msg_len)?.min(buf.len());
    let mut pos = 20usize;
    let mut out = ParsedTurnMessage {
        msg_type,
        tx_id,
        ..Default::default()
    };

    while pos + 4 <= attrs_end {
        let attr_type = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let attr_len = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > attrs_end {
            break;
        }
        let val = &buf[pos..pos + attr_len];
        match attr_type {
            ATTR_XOR_RELAYED_ADDRESS => {
                out.xor_relayed_addr = decode_xor_addr(val, &tx_id);
            }
            ATTR_XOR_PEER_ADDRESS => {
                out.xor_peer_addr = decode_xor_addr(val, &tx_id);
            }
            ATTR_REALM => {
                if let Ok(s) = std::str::from_utf8(val) {
                    out.realm = Some(s.to_string());
                }
            }
            ATTR_NONCE => {
                if let Ok(s) = std::str::from_utf8(val) {
                    out.nonce = Some(s.to_string());
                }
            }
            ATTR_ERROR_CODE if val.len() >= 4 => {
                let class = (val[2] & 0x07) as u16;
                let number = val[3] as u16;
                out.error_code = Some(class * 100 + number);
            }
            ATTR_DATA => {
                out.data = Some(val.to_vec());
            }
            _ => {}
        }
        pos += (attr_len + 3) & !3;
    }

    Some(out)
}

fn decode_xor_addr(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let port = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
    match val[1] {
        0x01 => {
            let ip_u32 = u32::from_be_bytes([val[4], val[5], val[6], val[7]]) ^ STUN_MAGIC_COOKIE;
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ip_u32)), port))
        }
        0x02 if val.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
            mask[4..16].copy_from_slice(tx_id);
            let mut ip_bytes = [0u8; 16];
            for i in 0..16 {
                ip_bytes[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip_bytes)), port))
        }
        _ => None,
    }
}

/// Computes RFC 5389 long-term key `MD5(username ":" realm ":" password)`.
pub fn compute_long_term_key(username: &str, realm: &str, password: &str) -> [u8; 16] {
    let material = format!("{username}:{realm}:{password}");
    rfc1321_md5(material.as_bytes())
}

/// Pure-Rust RFC 1321 MD5 implementation (used strictly for RFC 5389/5766 long-term TURN key).
pub fn rfc1321_md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_matches_rfc1321_vectors() {
        let hex = |b: [u8; 16]| b.iter().map(|v| format!("{v:02x}")).collect::<String>();
        assert_eq!(hex(rfc1321_md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(rfc1321_md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(rfc1321_md5(b"message digest")),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn extracts_udp_and_turns_endpoints_cleanly() {
        let ice = vec![IceServerConfig {
            urls: IceUrls::Many(vec![
                "stun:stun.cloudflare.com:3478".into(),
                "turn:turn.cloudflare.com:3478?transport=udp".into(),
                "turns:turn.cloudflare.com:443?transport=tcp".into(),
            ]),
            username: Some("u1".into()),
            credential: Some("p1".into()),
        }];
        let eps = extract_turn_endpoints(&ice);
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0].transport, TurnTransport::Udp);
        assert_eq!(eps[0].port, 3478);
        assert_eq!(eps[1].transport, TurnTransport::Tls);
        assert_eq!(eps[1].port, 443);
    }

    #[test]
    fn allocate_and_channel_roundtrip_over_mock_udp_turn_server() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let server_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let server_addr = server_sock.local_addr().unwrap();
            let relayed_addr: SocketAddr = "203.0.113.55:49152".parse().unwrap();
            let peer_addr: SocketAddr = "198.51.100.77:51000".parse().unwrap();

            tokio::spawn(async move {
                let mut buf = vec![0u8; 2048];
                loop {
                    let Ok((n, client_addr)) = server_sock.recv_from(&mut buf).await else {
                        break;
                    };
                    if n >= 4 && (buf[0] & 0xC0) == 0x40 {
                        // Echo ChannelData straight back from TURN server
                        let _ = server_sock.send_to(&buf[..n], client_addr).await;
                        continue;
                    }
                    let Some(msg) = parse_stun_message(&buf[..n]) else {
                        continue;
                    };
                    match msg.msg_type {
                        MSG_ALLOCATE_REQ => {
                            if msg.realm.is_none() {
                                let mut err = start_stun_packet(MSG_ALLOCATE_ERR, msg.tx_id);
                                append_attr(&mut err, ATTR_ERROR_CODE, &[0, 0, 4, 1]);
                                append_attr(&mut err, ATTR_REALM, b"cloudflare");
                                append_attr(&mut err, ATTR_NONCE, b"nonce-1");
                                let err = finish_stun_packet(err, None, None, None, None);
                                let _ = server_sock.send_to(&err, client_addr).await;
                            } else {
                                let mut ok = start_stun_packet(MSG_ALLOCATE_OK, msg.tx_id);
                                let xr = encode_xor_addr(relayed_addr, &msg.tx_id);
                                append_attr(&mut ok, ATTR_XOR_RELAYED_ADDRESS, &xr);
                                let ok = finish_stun_packet(ok, None, None, None, None);
                                let _ = server_sock.send_to(&ok, client_addr).await;
                            }
                        }
                        MSG_CHANNEL_BIND_REQ => {
                            let ok = start_stun_packet(MSG_CHANNEL_BIND_OK, msg.tx_id);
                            let ok = finish_stun_packet(ok, None, None, None, None);
                            let _ = server_sock.send_to(&ok, client_addr).await;
                        }
                        MSG_SEND_INDICATION => {
                            // Relay back to client as DataIndication
                            let mut ind = start_stun_packet(MSG_DATA_INDICATION, msg.tx_id);
                            let xp = encode_xor_addr(peer_addr, &msg.tx_id);
                            append_attr(&mut ind, ATTR_XOR_PEER_ADDRESS, &xp);
                            append_attr(&mut ind, ATTR_DATA, msg.data.as_deref().unwrap_or(&[]));
                            let ind = finish_stun_packet(ind, None, None, None, None);
                            let _ = server_sock.send_to(&ind, client_addr).await;
                        }
                        _ => {}
                    }
                }
            });

            let ice = vec![IceServerConfig {
                urls: IceUrls::Single(format!("turn:{server_addr}?transport=udp")),
                username: Some("testuser".into()),
                credential: Some("testpass".into()),
            }];
            let (in_tx, mut in_rx) = mpsc::unbounded_channel();
            let relays = allocate_turn_relays(&ice, in_tx).await;
            assert_eq!(relays.len(), 1);
            assert_eq!(relays[0].relayed_addr, relayed_addr);

            relays[0]
                .outbound_tx
                .send(TurnOutboundPacket {
                    peer_addr,
                    payload: b"hello-over-turn".to_vec(),
                })
                .await
                .unwrap();

            let received = tokio::time::timeout(Duration::from_secs(2), in_rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(received.relayed_addr, relayed_addr);
            assert_eq!(received.peer_addr, peer_addr);
            assert_eq!(received.payload, b"hello-over-turn");

            // Give ChannelBind ack a moment, then confirm ChannelData fast path
            tokio::time::sleep(Duration::from_millis(50)).await;
            relays[0]
                .outbound_tx
                .send(TurnOutboundPacket {
                    peer_addr,
                    payload: b"fast-channel-data".to_vec(),
                })
                .await
                .unwrap();
            let received2 = tokio::time::timeout(Duration::from_secs(2), in_rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(received2.payload, b"fast-channel-data");
        });
    }
}
