// Самоподписанный HTTPS для веб-панели:
//  - сертификат ECDSA P-256 (X.509 DER) генерируется один раз и лежит в данных
//    приложения (web-tls/cert.der, key.der) — без внешних утилит и без общих
//    приватных ключей у разных установок;
//  - TLS-слушатель для axum (tokio-rustls).
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use axum::serve::Listener;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

fn der_len(len: usize) -> Vec<u8> {
    if len < 128 {
        vec![len as u8]
    } else {
        let mut bytes = Vec::new();
        let mut n = len;
        while n > 0 {
            bytes.push((n & 0xff) as u8);
            n >>= 8;
        }
        bytes.reverse();
        let mut out = vec![0x80 | bytes.len() as u8];
        out.extend(bytes);
        out
    }
}
fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend(der_len(content.len()));
    v.extend_from_slice(content);
    v
}
fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}
fn set(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x31, &parts.concat())
}
fn oid(bytes: &[u8]) -> Vec<u8> {
    tlv(0x06, bytes)
}
fn integer(bytes: &[u8]) -> Vec<u8> {
    let mut b = bytes.to_vec();
    while b.len() > 1 && b[0] == 0 && b[1] & 0x80 == 0 {
        b.remove(0);
    }
    if b[0] & 0x80 != 0 {
        b.insert(0, 0);
    }
    tlv(0x02, &b)
}
fn octet(bytes: &[u8]) -> Vec<u8> {
    tlv(0x04, bytes)
}
fn bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut content = vec![0x00];
    content.extend_from_slice(bytes);
    tlv(0x03, &content)
}
const OID_ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
const OID_EC_PUBLIC: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const OID_SAN: &[u8] = &[0x55, 0x1D, 0x11];
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];
const OID_SERVER_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

fn local_ipv4() -> Option<IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    sock.local_addr().ok().map(|a| a.ip())
}

fn san_names() -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    let mut dns: Vec<String> = vec!["localhost".into()];
    if let Ok(h) = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")) {
        let h = h.trim().to_lowercase();
        if !h.is_empty() && h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') && !dns.contains(&h) {
            dns.push(h);
        }
    }
    for d in dns {
        let mut g = vec![0x82, d.len() as u8];
        g.extend_from_slice(d.as_bytes());
        names.push(g);
    }
    let mut ips: Vec<IpAddr> = vec![IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)];
    if let Some(ip) = local_ipv4() {
        if !ip.is_loopback() && !ip.is_unspecified() && !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    for ip in ips {
        let oct = match ip {
            IpAddr::V4(v4) => v4.octets().to_vec(),
            IpAddr::V6(v6) => v6.octets().to_vec(),
        };
        names.push(vec![0x87, oct.len() as u8]);
        names.last_mut().unwrap().extend_from_slice(&oct);
    }
    names
}

fn make_cert() -> Result<(Vec<u8>, Vec<u8>), String> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).map_err(|e| e.to_string())?;
    let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).map_err(|e| e.to_string())?;
    let pubkey = key_pair.public_key().as_ref().to_vec();
    let alg = seq(&[oid(OID_ECDSA_SHA256)]);
    let name = seq(&[set(&[seq(&[oid(OID_CN), tlv(0x0C, b"DiskWarden")])])]);
    let mut serial = [0u8; 16];
    let mut srng = SystemRandom::new();
    ring::rand::SecureRandom::fill(&srng, &mut serial).map_err(|e| e.to_string())?;
    serial[0] = (serial[0] & 0x7f) | 0x01;
    let _ = &mut srng;
    let now = chrono::Utc::now();
    let nb = (now - chrono::Duration::days(1)).format("%y%m%d%H%M%SZ").to_string();
    let na = (now + chrono::Duration::days(3650)).format("%y%m%d%H%M%SZ").to_string();
    let validity = seq(&[tlv(0x17, nb.as_bytes()), tlv(0x17, na.as_bytes())]);
    let spki = seq(&[
        seq(&[oid(OID_EC_PUBLIC), oid(OID_P256)]),
        bit_string(&pubkey),
    ]);
    let san = seq(&san_names());
    let exts = seq(&[
        // basicConstraints: critical, CA:TRUE (самоподписанный корень доверия)
        seq(&[oid(OID_BASIC_CONSTRAINTS), tlv(0x01, &[0xff]), octet(&seq(&[tlv(0x01, &[0xff])]))]),
        // keyUsage: critical, digitalSignature + keyCertSign
        seq(&[oid(OID_KEY_USAGE), tlv(0x01, &[0xff]), octet(&tlv(0x03, &[0x02, 0x84]))]),
        // extKeyUsage: serverAuth
        seq(&[oid(OID_EXT_KEY_USAGE), octet(&seq(&[oid(OID_SERVER_AUTH)]))]),
        seq(&[oid(OID_SAN), octet(&san)]),
    ]);
    let tbs = seq(&[
        tlv(0xA0, &integer(&[2])),
        integer(&serial),
        alg.clone(),
        name.clone(),
        validity,
        name,
        spki,
        tlv(0xA3, &exts),
    ]);
    let sig = key_pair.sign(&rng, &tbs).map_err(|e| e.to_string())?.as_ref().to_vec();
    let cert = seq(&[tbs, alg, bit_string(&sig)]);
    Ok((cert, pkcs8.as_ref().to_vec()))
}

/// Загрузить сертификат и ключ (DER) из данных приложения либо создать новые.
pub fn load_or_create() -> Result<(Vec<u8>, Vec<u8>), String> {
    let base = crate::db::data_dir().ok_or_else(|| "не найдена папка данных".to_string())?;
    let dir = base.join("web-tls");
    let cert_path = dir.join("cert.der");
    let key_path = dir.join("key.der");
    if let (Ok(c), Ok(k)) = (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        if !c.is_empty() && !k.is_empty() {
            return Ok((c, k));
        }
    }
    let (cert, key) = make_cert()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("не удалось создать папку {dir:?}: {e}"))?;
    std::fs::write(&cert_path, &cert).map_err(|e| e.to_string())?;
    std::fs::write(&key_path, &key).map_err(|e| e.to_string())?;
    // новый сертификат — прежний маркер доверия больше не действует
    let _ = std::fs::remove_file(dir.join("trusted.flag"));
    Ok((cert, key))
}

/// Добавить собственный сертификат в доверенные корневые на этом ПК, чтобы
/// браузеры (Chrome, Edge, Яндекс и т.д.) не показывали предупреждение и не
/// блокировали вход (Яндекс.Браузер самоподписанные блокирует совсем).
/// Ставится молча через certutil -f: сначала в машинное хранилище (служба
/// под LocalSystem), при отказе — в пользовательское. Признак успеха —
/// маркер trusted.flag рядом с сертификатом.
pub fn install_trust() -> Result<(), String> {
    let base = crate::db::data_dir().ok_or_else(|| "не найдена папка данных".to_string())?;
    let dir = base.join("web-tls");
    let cert = dir.join("cert.der");
    let marker = dir.join("trusted.flag");
    if marker.exists() {
        return Ok(());
    }
    if !cert.exists() {
        return Err("сертификат ещё не создан".into());
    }
    let path = cert.to_string_lossy().to_string();
    let ok = try_certutil(&["-addstore", "-f", "Root", &path])
        || try_certutil(&["-addstore", "-f", "-user", "Root", &path]);
    if ok {
        let _ = std::fs::write(&marker, b"trusted");
        Ok(())
    } else {
        Err("certutil не смог добавить сертификат в доверенные".into())
    }
}

fn try_certutil(args: &[&str]) -> bool {
    let mut cmd = std::process::Command::new("certutil");
    cmd.args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

pub fn acceptor() -> Result<TlsAcceptor, String> {
    let (cert, key) = load_or_create()?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        )
        .map_err(|e| e.to_string())?;
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

/// TLS-слушатель для `axum::serve`: принимает соединения и выполняет handshake.
#[derive(Clone, Copy, Debug)]
pub struct PeerAddr(pub SocketAddr);
impl PeerAddr {
    pub fn ip(&self) -> IpAddr { self.0.ip() }
}

pub struct TlsListener {
    inner: TcpListener,
    acceptor: TlsAcceptor,
}
impl TlsListener {
    pub fn new(inner: TcpListener, acceptor: TlsAcceptor) -> Self {
        Self { inner, acceptor }
    }
}
impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = PeerAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.inner.accept().await {
                Ok((stream, addr)) => {
                    match tokio::time::timeout(Duration::from_secs(15), self.acceptor.accept(stream)).await {
                        Ok(Ok(tls)) => return (tls, PeerAddr(addr)),
                        _ => continue,
                    }
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr().map(PeerAddr)
    }
}
impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TlsListener>> for PeerAddr {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TlsListener>) -> Self {
        *stream.remote_addr()
    }
}
