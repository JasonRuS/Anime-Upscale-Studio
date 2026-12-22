//! Optional HTTPS companion bound to a private IPv4 interface. The QR pairs a single
//! server session. The user exports the local CA separately and trusts it on their phone.

use crate::jobs::{self, Queue};
use crate::portable::{atomic_write, PortablePaths};
use crate::settings;
use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{watch, Semaphore};
use tokio_rustls::{rustls, TlsAcceptor};
use rustls::pki_types::PrivatePkcs8KeyDer;

const REQUEST_LIMIT: usize = 8192;
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct LanState(Mutex<ServerState>);

#[derive(Default)]
struct ServerState {
    running: Option<RunningServer>,
    error: Option<String>,
}

struct RunningServer {
    addr: SocketAddrV4,
    token: Arc<str>,
    certificate: Vec<u8>,
    _stop: watch::Sender<()>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LanInfo {
    pub enabled: bool,
    pub url: String,
    pub qr_svg: String,
    pub port: u16,
    pub certificate_sha256: String,
    pub error: Option<String>,
}

fn private_lan_ip() -> Option<Ipv4Addr> {
    // Restrict pairing to an up physical adapter with a gateway. Fail closed
    // if Windows only reports virtual, VPN or link-local interfaces.
    let shell = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = r#"Get-NetAdapter -Physical | Where-Object Status -eq Up | ForEach-Object {
        Get-NetIPConfiguration -InterfaceIndex $_.ifIndex
    } | Where-Object IPv4DefaultGateway | Sort-Object { $_.NetIPv4Interface.InterfaceMetric } |
        ForEach-Object { $_.IPv4Address.IPAddress }"#;
    let output = crate::proc::std_command(&shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", script]).output().ok()?;
    if !output.status.success() { return None; }
    String::from_utf8_lossy(&output.stdout).lines()
        .filter_map(|line| line.trim().parse::<Ipv4Addr>().ok()).find(Ipv4Addr::is_private)
}

#[cfg(windows)]
fn protect_key(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let bytes = unsafe {
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        data
    };
    Ok(bytes)
}

#[cfg(not(windows))]
fn protect_key(_: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Err("LAN certificate storage requires Windows.".into())
}

fn ca_parameters() -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, "Anime Upscale Studio LAN CA");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params
}

fn build_tls(
    directory: &Path,
    ip: Ipv4Addr,
) -> Result<(TlsAcceptor, Vec<u8>), String> {
    let saved_key = directory.join("lan-ca.dpapi");
    let ca_key = match std::fs::read(&saved_key) {
        Ok(protected) => {
            let bytes = protect_key(&protected, false)?;
            KeyPair::try_from(bytes.as_slice()).map_err(|e| e.to_string())?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = KeyPair::generate().map_err(|e| e.to_string())?;
            atomic_write(&saved_key, &protect_key(key.serialized_der(), true)?)?;
            key
        }
        Err(e) => return Err(e.to_string()),
    };
    // Persist the original DER so the exported fingerprint survives restarts.
    let ca_file = directory.join("lan-ca.cer");
    let ca = match std::fs::read(&ca_file) {
        Ok(certificate) => certificate,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let certificate = ca_parameters().self_signed(&ca_key).map_err(|e| e.to_string())?;
            atomic_write(&ca_file, certificate.der().as_ref())?;
            certificate.der().to_vec()
        }
        Err(e) => return Err(e.to_string()),
    };

    let issuer = Issuer::new(ca_parameters(), &ca_key);
    let mut server = CertificateParams::new(vec![ip.to_string()]).map_err(|e| e.to_string())?;
    server.distinguished_name.push(DnType::CommonName, "Anime Upscale Studio LAN");
    server.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    server.use_authority_key_identifier_extension = true;
    let now = time::OffsetDateTime::now_utc();
    server.not_before = now - time::Duration::minutes(5);
    server.not_after = now + time::Duration::days(365);
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let certificate = server.signed_by(&key, &issuer).map_err(|e| e.to_string())?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .map_err(|e| e.to_string())?;
    Ok((TlsAcceptor::from(Arc::new(config)), ca))
}

fn listen(
    app: &AppHandle,
    paths: &PortablePaths,
    addr: SocketAddrV4,
) -> Result<RunningServer, String> {
    let socket = std::net::TcpListener::bind(addr).map_err(|e| e.to_string())?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (tls, certificate) = build_tls(&paths.settings_dir, *addr.ip())?;
    let token: Arc<str> = uuid::Uuid::new_v4().simple().to_string().into();
    let (stop, mut shutdown) = watch::channel(());
    let app = app.clone();
    let session_token = token.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(socket) else { return };
        let limit = Arc::new(Semaphore::new(16));
        loop {
            let socket = tokio::select! {
                _ = shutdown.changed() => break,
                result = listener.accept() => match result {
                    Ok((socket, _)) => socket,
                    Err(_) => break,
                },
            };
            let Ok(permit) = limit.clone().try_acquire_owned() else { continue };
            let tls = tls.clone();
            let token = session_token.clone();
            let app = app.clone();
            let mut shutdown = shutdown.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let request = async {
                    let stream = tls.accept(socket).await?;
                    handle_request(stream, &app, addr, &token).await
                };
                tokio::select! {
                    _ = shutdown.changed() => {},
                    _ = tokio::time::timeout(CONNECTION_TIMEOUT, request) => {},
                }
            });
        }
    });
    Ok(RunningServer { addr, token, certificate, _stop: stop })
}

pub fn sync_server(app: &AppHandle) {
    let paths = app.state::<PortablePaths>();
    let settings = settings::load(&paths);
    let lan = app.state::<LanState>();
    let mut state = lan.0.lock().unwrap();
    state.error = None;
    if !settings.lan_server_enabled {
        state.running = None;
        return;
    }
    let Some(ip) = private_lan_ip() else {
        state.running = None;
        state.error = Some("LAN companion requires a private IPv4 address on this computer.".into());
        return;
    };
    let addr = SocketAddrV4::new(ip, preferred_port(settings.lan_server_port));
    if state.running.as_ref().is_some_and(|active| active.addr == addr) {
        return;
    }
    state.running = None;
    match listen(app, &paths, addr) {
        Ok(active) => state.running = Some(active),
        Err(error) => state.error = Some(error),
    }
}

fn preferred_port(port: u16) -> u16 {
    if port < 1024 { 7842 } else { port }
}

type Connection = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;

async fn handle_request(
    mut stream: Connection,
    app: &AppHandle,
    addr: SocketAddrV4,
    token: &str,
) -> std::io::Result<()> {
    let mut buffer = [0; REQUEST_LIMIT];
    let mut used = 0;
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    loop {
        if used == buffer.len() {
            return reply(&mut stream, "431 Request Header Fields Too Large", "", &[], "").await;
        }
        let count = stream.read(&mut buffer[used..]).await?;
        if count == 0 {
            return Ok(());
        }
        used += count;
        if buffer[..used].windows(4).any(|end| end == b"\r\n\r\n") {
            break;
        }
    }
    if !matches!(request.parse(&buffer[..used]), Ok(httparse::Status::Complete(_))) {
        return reply(&mut stream, "400 Bad Request", "", &[], "").await;
    }
    let host = addr.to_string();
    let expected_origin = format!("https://{addr}");
    if !one_header_matches(request.headers, "host", host.as_bytes()) {
        return reply(&mut stream, "400 Bad Request", "", &[], "").await;
    }
    let method = request.method.unwrap_or("");
    let (path, query) = request.path.unwrap_or("").split_once('?')
        .unwrap_or((request.path.unwrap_or(""), ""));
    if (method, path) == ("GET", "/") {
        let paths = app.state::<PortablePaths>();
        let en = settings::is_english(&settings::load(&paths).language);
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let body = mobile_html(&nonce, en);
        let csp = format!(
            "Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; connect-src 'self'; img-src blob:; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'\r\n"
        );
        return reply(&mut stream, "200 OK", "text/html; charset=utf-8", body.as_bytes(), &csp).await;
    }
    let authorized = one_header_matches(request.headers, "authorization", format!("Bearer {token}").as_bytes());
    if !authorized
        || (method == "POST" && !one_header_matches(request.headers, "origin", expected_origin.as_bytes()))
    {
        return reply(&mut stream, "403 Forbidden", "text/plain", b"Pair with the Studio QR code.", "").await;
    }

    match (method, path) {
        ("POST", "/api/toggle-pause") => {
            let result = jobs::toggle_pause(app);
            let paused = app.state::<Queue>().snapshot().paused;
            write_json(&mut stream, &serde_json::json!({ "ok": result.is_ok(), "paused": paused })).await
        }
        ("POST", "/api/post-action") => {
            let Some(action) = query.strip_prefix("action=")
                .filter(|value| matches!(*value, "none" | "notify" | "sleep" | "shutdown"))
            else {
                return reply(&mut stream, "400 Bad Request", "", &[], "").await;
            };
            let paths = app.state::<PortablePaths>();
            let mut config = settings::load(&paths);
            config.post_queue_action = action.to_string();
            if settings::save(&paths, &config).is_err() {
                return reply(&mut stream, "500 Internal Server Error", "", &[], "").await;
            }
            let _ = app.emit("lan-post-action", action);
            write_json(&mut stream, &serde_json::json!({ "ok": true })).await
        }
        ("GET", "/api/state") => {
            let paths = app.state::<PortablePaths>();
            let queue = app.state::<Queue>();
            let snapshot = queue.snapshot();
            let config = settings::load(&paths);
            let active = snapshot.jobs.iter().find(|job| job.status == jobs::Status::Running);
            let hardware = queue.hw.lock().unwrap().clone();
            let gpu = hardware.and_then(|hardware| crate::gpu_telemetry::sample(&hardware, &config.device));
            let body = serde_json::json!({
                "running": snapshot.running,
                "paused": snapshot.paused,
                "queued_count": snapshot.jobs.iter().filter(|j| j.status == jobs::Status::Queued).count(),
                "done_count": snapshot.jobs.iter().filter(|j| j.status == jobs::Status::Done).count(),
                "queued": snapshot.jobs.iter().filter(|j| j.status == jobs::Status::Queued).take(10)
                    .map(|j| serde_json::json!({ "file_name": j.file_name, "summary": j.summary }))
                    .collect::<Vec<_>>(),
                "post_action": config.post_queue_action,
                "job": active.map(|j| serde_json::json!({
                    "id": j.id,
                    "file_name": j.file_name,
                    "summary": j.summary,
                    "progress": j.progress,
                })),
                "gpu": gpu,
            });
            write_json(&mut stream, &body).await
        }
        ("GET", "/api/frame.jpg") => {
            let queue = app.state::<Queue>();
            let job = queue.jobs.lock().unwrap().iter()
                .find(|job| job.status == jobs::Status::Running).map(|job| job.id.clone());
            let frame = {
                use base64::Engine as _;
                let frames = queue.live_frames.lock().unwrap();
                job.as_ref().and_then(|id| frames.get(id)).and_then(|frame| {
                    let jpeg = frame.output.split_once(";base64,")?.1;
                    base64::engine::general_purpose::STANDARD.decode(jpeg).ok()
                })
            };
            let frame = frame.or_else(|| {
                let (_, path, _, _) = queue.find_current_media_info(job.as_deref()?)?;
                let path = path?;
                std::fs::read(path).ok().filter(|bytes| !bytes.is_empty())
            });
            match frame {
                Some(bytes) => reply(&mut stream, "200 OK", "image/jpeg", &bytes, "").await,
                None => reply(&mut stream, "204 No Content", "", &[], "").await,
            }
        }
        _ => reply(&mut stream, "404 Not Found", "", &[], "").await,
    }
}

fn one_header_matches(headers: &[httparse::Header<'_>], name: &str, expected: &[u8]) -> bool {
    let mut values = headers.iter().filter(|header| header.name.eq_ignore_ascii_case(name));
    values.next().is_some_and(|header| header.value.ct_eq(expected).into())
        && values.next().is_none()
}

async fn reply(
    stream: &mut Connection,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &str,
) -> std::io::Result<()> {
    let content_type = if content_type.is_empty() { String::new() } else { format!("Content-Type: {content_type}\r\n") };
    let headers = format!(
        "HTTP/1.1 {status}\r\n{content_type}Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.shutdown().await
}

async fn write_json(stream: &mut Connection, value: &serde_json::Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(value)?;
    reply(stream, "200 OK", "application/json", &body, "").await
}

pub fn get_info(app: &AppHandle) -> LanInfo {
    let paths = app.state::<PortablePaths>();
    let settings = settings::load(&paths);
    let lan = app.state::<LanState>();
    let state = lan.0.lock().unwrap();
    if let Some(active) = &state.running {
        let url = format!("https://{}/#{}", active.addr, active.token);
        LanInfo {
            enabled: true,
            qr_svg: render_qr_svg(&url),
            url,
            port: active.addr.port(),
            certificate_sha256: hex::encode_upper(Sha256::digest(&active.certificate)),
            error: None,
        }
    } else {
        LanInfo {
            enabled: false,
            qr_svg: String::new(),
            url: String::new(),
            port: preferred_port(settings.lan_server_port),
            certificate_sha256: String::new(),
            error: state.error.clone(),
        }
    }
}

pub fn export_certificate(app: &AppHandle, target: &Path) -> Result<(), String> {
    let lan = app.state::<LanState>();
    let state = lan.0.lock().unwrap();
    let certificate = &state.running.as_ref().ok_or("LAN companion is not active.")?.certificate;
    atomic_write(target, certificate)
}


fn mobile_html(nonce: &str, en: bool) -> String {
    include_str!("../resources/mobile.html")
        .replace("%%LANG%%", if en { "en" } else { "ru" })
        .replace("%%NONCE%%", nonce)
        .replace("%%CSS%%", include_str!("../resources/mobile.css"))
        .replace("%%JS%%", include_str!("../resources/mobile.js"))
}

// ── Self-contained ISO/IEC 18004 QR Code (Version 3-L / 4-L, Byte Mode, Mask 0) -> SVG ──

fn bch_format_bits(ec_level_bits: u32, mask_bits: u32) -> u32 {
    let data = ((ec_level_bits & 0b11) << 3) | (mask_bits & 0b111);
    let mut rem = data << 10;
    for i in (0..5).rev() {
        if (rem & (1 << (i + 10))) != 0 {
            rem ^= 0x537 << i;
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

fn rs_ec_bytes(data: &[u8], ec_len: usize) -> Vec<u8> {
    let mut exp = [0u8; 512];
    let mut log = [0usize; 256];
    let mut x = 1u32;
    for i in 0..255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11D;
        }
    }
    let gf_mul = |a: u8, b: u8| -> u8 {
        if a == 0 || b == 0 { 0 } else { exp[log[a as usize] + log[b as usize]] }
    };

    // Generator polynomial = prod_{i=0..ec_len-1} (x - alpha^i)
    let mut gen = vec![1u8];
    for i in 0..ec_len {
        let mut next = vec![0u8; gen.len() + 1];
        for (j, &g) in gen.iter().enumerate() {
            next[j] ^= g;
            next[j + 1] ^= gf_mul(g, exp[i]);
        }
        gen = next;
    }

    let mut msg = data.to_vec();
    msg.resize(data.len() + ec_len, 0);
    for i in 0..data.len() {
        let coef = msg[i];
        if coef != 0 {
            for j in 0..gen.len() {
                msg[i + j] ^= gf_mul(gen[j], coef);
            }
        }
    }
    msg[data.len()..].to_vec()
}

pub fn render_qr_svg(text: &str) -> String {
    let payload = text.as_bytes();
    // Single-RS-block QR versions: 3-L (max 53B), 4-L (max 78B), 5-L (max 106B)
    let (size, data_cap, ec_len, align_c) = if payload.len() <= 53 {
        (29usize, 55usize, 15usize, 22usize)
    } else if payload.len() <= 78 {
        (33usize, 80usize, 20usize, 26usize)
    } else {
        (37usize, 108usize, 26usize, 30usize)
    };
    let mut max_len = payload.len().min(data_cap - 2);
    while max_len > 0 && !text.is_char_boundary(max_len) {
        max_len -= 1;
    }
    let slice = &payload[..max_len];

    let mut bits: Vec<bool> = Vec::with_capacity(data_cap * 8);
    let push_bits = |b: &mut Vec<bool>, val: u32, count: usize| {
        for i in (0..count).rev() {
            b.push(((val >> i) & 1) != 0);
        }
    };
    push_bits(&mut bits, 0b0100, 4); // Byte mode
    push_bits(&mut bits, slice.len() as u32, 8);
    for &byte in slice {
        push_bits(&mut bits, byte as u32, 8);
    }
    for _ in 0..4 {
        if bits.len() < data_cap * 8 {
            bits.push(false);
        }
    }
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut data_cw = Vec::with_capacity(data_cap);
    for chunk in bits.chunks(8) {
        let mut v = 0u8;
        for &bit in chunk {
            v = (v << 1) | (bit as u8);
        }
        data_cw.push(v);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pi = 0;
    while data_cw.len() < data_cap {
        data_cw.push(pads[pi % 2]);
        pi += 1;
    }

    let ec_cw = rs_ec_bytes(&data_cw, ec_len);
    let mut all_bits: Vec<bool> = Vec::with_capacity((data_cap + ec_len) * 8);
    for &cw in data_cw.iter().chain(ec_cw.iter()) {
        push_bits(&mut all_bits, cw as u32, 8);
    }

    let mut grid = vec![vec![false; size]; size];
    let mut reserved = vec![vec![false; size]; size];

    fn set_mod(grid: &mut [Vec<bool>], reserved: &mut [Vec<bool>], r: usize, c: usize, dark: bool) {
        grid[r][c] = dark;
        reserved[r][c] = true;
    }

    // Finder patterns + separators
    for &(fr, fc) in &[(0usize, 0usize), (0, size - 7), (size - 7, 0)] {
        for dr in 0..7 {
            for dc in 0..7 {
                let border = dr == 0 || dr == 6 || dc == 0 || dc == 6;
                let center = (2..=4).contains(&dr) && (2..=4).contains(&dc);
                set_mod(&mut grid, &mut reserved, fr + dr, fc + dc, border || center);
            }
        }
    }
    for i in 0..8 {
        if i < size {
            if !reserved[7][i] { set_mod(&mut grid, &mut reserved, 7, i, false); }
            if !reserved[i][7] { set_mod(&mut grid, &mut reserved, i, 7, false); }
            if !reserved[7][size - 1 - i] { set_mod(&mut grid, &mut reserved, 7, size - 1 - i, false); }
            if !reserved[i][size - 8] { set_mod(&mut grid, &mut reserved, i, size - 8, false); }
            if !reserved[size - 8][i] { set_mod(&mut grid, &mut reserved, size - 8, i, false); }
            if !reserved[size - 1 - i][7] { set_mod(&mut grid, &mut reserved, size - 1 - i, 7, false); }
        }
    }

    // Alignment 5x5 pattern
    for dr in -2i32..=2 {
        for dc in -2i32..=2 {
            let r = (align_c as i32 + dr) as usize;
            let c = (align_c as i32 + dc) as usize;
            let dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
            set_mod(&mut grid, &mut reserved, r, c, dark);
        }
    }

    // Timing patterns
    for i in 8..(size - 8) {
        if !reserved[6][i] { set_mod(&mut grid, &mut reserved, 6, i, i % 2 == 0); }
        if !reserved[i][6] { set_mod(&mut grid, &mut reserved, i, 6, i % 2 == 0); }
    }

    // Dark module & reserve format info slots
    set_mod(&mut grid, &mut reserved, size - 8, 8, true);
    for i in 0..9 {
        if !reserved[8][i] { reserved[8][i] = true; }
        if !reserved[i][8] { reserved[i][8] = true; }
    }
    for i in 0..8 {
        reserved[8][size - 1 - i] = true;
        reserved[size - 1 - i][8] = true;
    }

    // Data placement (zig-zag 2-col, right-to-left, skipping col 6)
    let mut bit_idx = 0usize;
    let mut upward = true;
    let mut col = (size - 1) as i32;
    while col > 0 {
        if col == 6 {
            col -= 1;
        }
        for step in 0..size {
            let r = if upward { size - 1 - step } else { step };
            for dc in 0..2 {
                let c = (col - dc) as usize;
                if !reserved[r][c] {
                    let raw_bit = all_bits.get(bit_idx).copied().unwrap_or(false);
                    bit_idx += 1;
                    // Mask 0: (r + c) % 2 == 0
                    let masked = if (r + c) % 2 == 0 { !raw_bit } else { raw_bit };
                    grid[r][c] = masked;
                }
            }
        }
        upward = !upward;
        col -= 2;
    }

    // Format info bits: EC Level L = 0b01, Mask 0 = 0b000
    let fmt = bch_format_bits(0b01, 0b000);
    let fbit = |i: usize| ((fmt >> i) & 1) != 0;
    // Top-left around (8, 0..8) and (0..8, 8)
    let tl_coords: [(usize, usize); 15] = [
        (8, 0), (8, 1), (8, 2), (8, 3), (8, 4), (8, 5), (8, 7), (8, 8),
        (7, 8), (5, 8), (4, 8), (3, 8), (2, 8), (1, 8), (0, 8),
    ];
    for (idx, &(r, c)) in tl_coords.iter().enumerate() {
        grid[r][c] = fbit(14 - idx);
    }
    for i in 0..7 {
        grid[size - 1 - i][8] = fbit(14 - i);
    }
    for i in 0..8 {
        grid[8][size - 8 + i] = fbit(7 - i);
    }

    let quiet = 3usize;
    let total = size + quiet * 2;
    let mut path_d = String::new();
    for (r, row) in grid.iter().enumerate() {
        for (c, &dark) in row.iter().enumerate() {
            if dark {
                let x = c + quiet;
                let y = r + quiet;
                path_d.push_str(&format!("M{x} {y}h1v1h-1z"));
            }
        }
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {total}" shape-rendering="crispEdges"><rect width="{total}" height="{total}" fill="#fff0c9" rx="2"/><path d="{path_d}" fill="#0e0d14"/></svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_bch_and_svg_generation_valid() {
        // ISO/IEC 18004 Annex C check: EC Level L (01) + Mask 0 (000) == 0x77C4
        assert_eq!(bch_format_bits(0b01, 0b000), 0x77C4);
        let svg = render_qr_svg("http://192.168.1.10:7842/?t=abcdef1234");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("<path d=\"M"));
    }
}

#[cfg(all(test, windows))]
mod security_tests {
    use super::*;
    use std::net::IpAddr;
    use tokio_rustls::TlsConnector;

    #[test]
    fn rejects_missing_or_duplicate_authorization_headers() {
        let header = httparse::Header { name: "authorization", value: b"Bearer paired-token" };
        assert!(one_header_matches(&[header], "Authorization", b"Bearer paired-token"));
        assert!(!one_header_matches(&[header], "Authorization", b"Bearer wrong-token"));
        assert!(!one_header_matches(&[header, header], "Authorization", b"Bearer paired-token"));
        assert!(!one_header_matches(&[], "Authorization", b"Bearer paired-token"));
    }

    #[tokio::test]
    async fn tls_uses_the_exported_ca_and_keeps_its_identity_across_restarts() {
        let directory = std::env::temp_dir().join(format!("aus-lan-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let ip = Ipv4Addr::LOCALHOST;
        let (_, first_ca) = build_tls(&directory, ip).unwrap();
        let (acceptor, ca) = build_tls(&directory, ip).unwrap();
        assert_eq!(first_ca, ca);

        let listener = tokio::net::TcpListener::bind(SocketAddrV4::new(ip, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut tls = acceptor.accept(socket).await.unwrap();
            tls.write_all(b"paired").await.unwrap();
            tls.shutdown().await.unwrap();
        });

        let mut roots = rustls::RootCertStore::empty();
        roots.add(rustls::pki_types::CertificateDer::from(ca)).unwrap();
        let client = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let client = TlsConnector::from(Arc::new(client));
        let socket = tokio::net::TcpStream::connect(address).await.unwrap();
        let mut tls = client.connect(IpAddr::V4(ip).into(), socket).await.unwrap();
        let mut reply = Vec::new();
        tls.read_to_end(&mut reply).await.unwrap();
        assert_eq!(&reply, b"paired");
        server.await.unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }
}

