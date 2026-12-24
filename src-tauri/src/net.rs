//! 동기 TCP + TLS1.3 상호 인증 전송 계층.
//!
//! 첫 연결에서 양쪽 화면의 6자리 코드를 비교해 신뢰를 확정하고(commit-then-reveal),
//! 그 이후에는 단일 바이트 블록을 한 번에 전송한다.
//! 인증서는 자기서명이라도 신뢰 목록과 DER가 일치해야 신뢰로 간주하지만,
//! HandshakeSignature 검증은 항상 수행한다.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring::default_provider, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName, ServerConfig,
    ServerConnection, SignatureScheme, StreamOwned,
};

use crate::pair;

/// 세션 하나에서 맞바꿀 수 있는 최대 payload 크기 (약 52 MiB).
pub const MAX_BYTES: usize = 52 * 1024 * 1024;

/// 사람 확인이 포함되는 단계의 read/write timeout.
const IO_TIMEOUT: Duration = Duration::from_secs(120);
const NONCE_LEN: usize = 32;
const EXPORT_LABEL: &[u8] = b"dakpad pair v1";
const EXPORT_LEN: usize = 32;

/// 자신의 자기서명 인증서와 개인키 (모두 DER).
#[derive(Clone)]
pub struct Identity {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}

/// rcgen으로 새 자기서명 인증서를 만든다.
pub fn generate() -> Result<Identity> {
    let certified = rcgen::generate_simple_self_signed(vec!["dakpad".to_owned()])
        .context("rcgen: self-signed cert generation failed")?;
    Ok(Identity {
        cert: certified.cert.der().as_ref().to_vec(),
        key: certified.signing_key.serialize_der(),
    })
}

impl Identity {
    fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert.clone())]
    }

    fn key_der(&self) -> Result<PrivateKeyDer<'static>> {
        PrivateKeyDer::try_from(self.key.clone()).map_err(|e| anyhow!("private key DER: {e}"))
    }
}

/// 자기서명 인증서를 허용하되 HandshakeSignature 검증은 수행하는 verifier.
/// 클라이언트/서버 양쪽 역할에서 공유한다.
#[derive(Debug)]
struct PairVerifier {
    schemes: WebPkiSupportedAlgorithms,
}

impl PairVerifier {
    fn new() -> Self {
        Self {
            schemes: default_provider().signature_verification_algorithms,
        }
    }

    fn check(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.schemes)
    }
}

impl ServerCertVerifier for PairVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not used".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.check(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.supported_schemes()
    }
}

impl ClientCertVerifier for PairVerifier {
    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not used".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.check(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.supported_schemes()
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
}

fn apply_timeout(sock: &mut TcpStream) -> Result<()> {
    sock.set_read_timeout(Some(IO_TIMEOUT))?;
    sock.set_write_timeout(Some(IO_TIMEOUT))?;
    Ok(())
}

/// A(연결 시작측) 클라이언트 스트림을 만든다.
fn client_stream(
    mut tcp: TcpStream,
    me: &Identity,
) -> Result<StreamOwned<ClientConnection, TcpStream>> {
    apply_timeout(&mut tcp)?;
    let cfg = ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PairVerifier::new()))
        .with_client_auth_cert(me.chain(), me.key_der()?)
        .context("client TLS config")?;
    let conn = ClientConnection::new(Arc::new(cfg), ServerName::try_from("dakpad".to_owned())?)?;
    Ok(StreamOwned::new(conn, tcp))
}

/// B(수신측) 서버 스트림을 만든다.
fn server_stream(
    mut tcp: TcpStream,
    me: &Identity,
) -> Result<StreamOwned<ServerConnection, TcpStream>> {
    apply_timeout(&mut tcp)?;
    let cfg = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_client_cert_verifier(Arc::new(PairVerifier::new()))
        .with_single_cert(me.chain(), me.key_der()?)
        .context("server TLS config")?;
    let conn = ServerConnection::new(Arc::new(cfg))?;
    Ok(StreamOwned::new(conn, tcp))
}

fn first_cert(certs: Option<&[CertificateDer<'static>]>) -> Result<Vec<u8>> {
    certs
        .and_then(|certs| certs.first())
        .map(|cert| cert.as_ref().to_vec())
        .ok_or_else(|| anyhow!("peer did not present a certificate"))
}

fn is_trusted(trusted: &[Vec<u8>], cert: &[u8]) -> bool {
    trusted.iter().any(|t| t == cert)
}

fn random_nonce() -> Result<[u8; NONCE_LEN]> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).context("getrandom::fill")?;
    Ok(nonce)
}

/// 양쪽이 동일한 코드를 계산하도록 cert 순서를 맞춘다.
fn pairing_code(
    my_cert: &[u8],
    peer: &[u8],
    exporter: &[u8],
    nonce_a: &[u8; NONCE_LEN],
    nonce_b: &[u8; NONCE_LEN],
    is_a: bool,
) -> String {
    let (cert_a, cert_b) = if is_a {
        (my_cert, peer)
    } else {
        (peer, my_cert)
    };
    pair::code(cert_a, cert_b, exporter, nonce_a, nonce_b)
}

/// A측 commit-then-reveal: commit → nonce_b 수신 → nonce_a 공개 → 확인 코드 비교.
fn pair_a(
    stream: &mut StreamOwned<ClientConnection, TcpStream>,
    my_cert: &[u8],
    peer: &[u8],
    confirm: &mut dyn FnMut(&str) -> bool,
) -> Result<()> {
    let nonce_a = random_nonce()?;
    stream.write_all(&pair::commit(&nonce_a))?;
    stream.flush()?;

    let mut nonce_b = [0u8; NONCE_LEN];
    stream.read_exact(&mut nonce_b)?;
    stream.write_all(&nonce_a)?;
    stream.flush()?;

    let mut verified = [0u8; 1];
    stream.read_exact(&mut verified)?;
    if verified[0] != 1 {
        return Err(anyhow!("pairing failed: commitment mismatch"));
    }

    let mut exporter = [0u8; EXPORT_LEN];
    stream
        .conn
        .export_keying_material(&mut exporter, EXPORT_LABEL, None)
        .context("export_keying_material")?;
    let code = pairing_code(my_cert, peer, &exporter, &nonce_a, &nonce_b, true);

    // 확인을 거부하더라도 바이트는 교환해야 상대가 무한 대기에 빠지지 않는다.
    let mine = confirm(&code);
    stream.write_all(&[mine as u8])?;
    stream.flush()?;
    let mut theirs = [0u8; 1];
    stream.read_exact(&mut theirs)?;
    if theirs[0] != 1 || !mine {
        return Err(anyhow!("pairing declined"));
    }
    Ok(())
}

/// B측 commit-then-reveal: commit 수신 → nonce_b 전송 → nonce_a 검증 → 확인 코드 비교.
fn pair_b(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
    my_cert: &[u8],
    peer: &[u8],
    confirm: &mut dyn FnMut(&str) -> bool,
) -> Result<()> {
    let mut commit = [0u8; NONCE_LEN];
    stream.read_exact(&mut commit)?;

    let nonce_b = random_nonce()?;
    stream.write_all(&nonce_b)?;
    stream.flush()?;

    let mut nonce_a = [0u8; NONCE_LEN];
    stream.read_exact(&mut nonce_a)?;
    let ok = pair::verify(&commit, &nonce_a);
    stream.write_all(&[ok as u8])?;
    stream.flush()?;
    if !ok {
        return Err(anyhow!("pairing failed: commitment mismatch"));
    }

    let mut exporter = [0u8; EXPORT_LEN];
    stream
        .conn
        .export_keying_material(&mut exporter, EXPORT_LABEL, None)
        .context("export_keying_material")?;
    let code = pairing_code(my_cert, peer, &exporter, &nonce_a, &nonce_b, false);

    let mine = confirm(&code);
    stream.write_all(&[mine as u8])?;
    stream.flush()?;
    let mut theirs = [0u8; 1];
    stream.read_exact(&mut theirs)?;
    if theirs[0] != 1 || !mine {
        return Err(anyhow!("pairing declined"));
    }
    Ok(())
}

/// 신뢰 플래그 exchange: 각자 1바이트를 쓰고 상대의 것을 읽는다.
fn exchange_trust(stream: &mut (impl Read + Write), my_trusted: bool) -> Result<bool> {
    stream.write_all(&[my_trusted as u8])?;
    stream.flush()?;
    let mut peer_trusted = [0u8; 1];
    stream.read_exact(&mut peer_trusted)?;
    Ok(peer_trusted[0] == 1)
}

/// A(연결 시작측): 페어링 확인 후 payload를 보내고 peer cert DER를 받는다.
pub fn send(
    stream: TcpStream,
    me: &Identity,
    trusted: &[Vec<u8>],
    confirm: &mut dyn FnMut(&str) -> bool,
    payload: &[u8],
) -> Result<Vec<u8>> {
    let mut stream = client_stream(stream, me)?;
    // flush가 클라이언트 핸드셰이크(ClientHello → 서버 flight → Finished)를 끝낸다.
    stream.flush()?;
    let peer = first_cert(stream.conn.peer_certificates())?;

    let my_trusted = is_trusted(trusted, &peer);
    let peer_trusted = exchange_trust(&mut stream, my_trusted)?;
    if !(my_trusted && peer_trusted) {
        pair_a(&mut stream, &me.cert, &peer, confirm)?;
    }

    // 길이 전송 → accept 바이트 → 본문 → 완료 확인 바이트.
    stream.write_all(&(payload.len() as u64).to_be_bytes())?;
    stream.flush()?;
    let mut accepted = [0u8; 1];
    stream.read_exact(&mut accepted)?;
    if accepted[0] != 1 {
        return Err(anyhow!("peer declined the transfer"));
    }
    stream.write_all(payload)?;
    stream.flush()?;

    // 완료 확인을 받아야 RST 경합 없이 종료할 수 있다.
    let mut done = [0u8; 1];
    stream.read_exact(&mut done)?;
    if done[0] != 1 {
        return Err(anyhow!("transfer not acknowledged by peer"));
    }
    Ok(peer)
}

/// B(수신측): 페어링 확인 후 peer cert DER와 payload를 받는다.
pub fn receive(
    stream: TcpStream,
    me: &Identity,
    trusted: &[Vec<u8>],
    confirm: &mut dyn FnMut(&str) -> bool,
    accept: &mut dyn FnMut(usize) -> bool,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut stream = server_stream(stream, me)?;
    // 첫 read가 서버 핸드셰이크를 끝낸다.
    let mut peer_trusted = [0u8; 1];
    stream.read_exact(&mut peer_trusted)?;
    let peer = first_cert(stream.conn.peer_certificates())?;

    let my_trusted = is_trusted(trusted, &peer);
    stream.write_all(&[my_trusted as u8])?;
    stream.flush()?;
    if !(my_trusted && peer_trusted[0] == 1) {
        pair_b(&mut stream, &me.cert, &peer, confirm)?;
    }

    // 할당 전에 크기를 검사한다.
    let mut len = [0u8; 8];
    stream.read_exact(&mut len)?;
    let len = u64::from_be_bytes(len);
    if len > MAX_BYTES as u64 {
        stream.write_all(&[0u8])?;
        stream.flush()?;
        return Err(anyhow!("payload exceeds MAX_BYTES"));
    }
    let len = len as usize;

    if !accept(len) {
        stream.write_all(&[0u8])?;
        stream.flush()?;
        return Err(anyhow!("transfer declined by local accept"));
    }
    stream.write_all(&[1u8])?;
    stream.flush()?;

    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload)?;
    stream.write_all(&[1u8])?;
    stream.flush()?;
    Ok((peer, payload))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// 127.0.0.1 루프백에서 연결된 (A측, B측) TcpStream 쌍을 만든다.
    fn pair_of_streams() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accept = std::thread::spawn(move || listener.incoming().next().unwrap().unwrap());
        let a = TcpStream::connect(addr).unwrap();
        let b = accept.join().unwrap();
        (a, b)
    }

    /// 양쪽 스레드를 띄워 send/receive를 실행하고 결과를 모은다.
    fn run_pair(
        id_a: Identity,
        id_b: Identity,
        trusted_a: Vec<Vec<u8>>,
        trusted_b: Vec<Vec<u8>>,
        payload: Vec<u8>,
        mut confirm_a: Box<dyn FnMut(&str) -> bool + Send>,
        mut confirm_b: Box<dyn FnMut(&str) -> bool + Send>,
        mut accept_b: Box<dyn FnMut(usize) -> bool + Send>,
    ) -> (
        Result<Vec<u8>, anyhow::Error>,
        Result<(Vec<u8>, Vec<u8>), anyhow::Error>,
        String,
        String,
    ) {
        let (a_tcp, b_tcp) = pair_of_streams();
        let ta = std::thread::spawn(move || {
            let mut code = String::new();
            let r = send(
                a_tcp,
                &id_a,
                &trusted_a,
                &mut |s: &str| {
                    code = s.to_owned();
                    confirm_a(s)
                },
                &payload,
            );
            (r, code)
        });
        let tb = std::thread::spawn(move || {
            let mut code = String::new();
            let r = receive(
                b_tcp,
                &id_b,
                &trusted_b,
                &mut |s: &str| {
                    code = s.to_owned();
                    confirm_b(s)
                },
                &mut |n: usize| accept_b(n),
            );
            (r, code)
        });
        let (sr, code_a) = ta.join().unwrap();
        let (rr, code_b) = tb.join().unwrap();
        (sr, rr, code_a, code_b)
    }

    #[test]
    fn first_contact_shows_same_code_and_transfers() {
        let id_a = generate().unwrap();
        let id_b = generate().unwrap();
        let payload = b"hello dakpad".to_vec();
        let (sr, rr, code_a, code_b) = run_pair(
            id_a.clone(),
            id_b.clone(),
            vec![],
            vec![],
            payload.clone(),
            Box::new(|_: &str| true),
            Box::new(|_: &str| true),
            Box::new(|_: usize| true),
        );
        let peer_b = sr.expect("send should succeed");
        let (peer_a, got) = rr.expect("receive should succeed");
        assert_eq!(peer_b, id_b.cert);
        assert_eq!(peer_a, id_a.cert);
        assert_eq!(got, payload);
        assert_eq!(code_a, code_b);
        assert_eq!(code_a.len(), 6);
        assert!(code_a.bytes().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn confirm_refusal_blocks_payload() {
        let id_a = generate().unwrap();
        let id_b = generate().unwrap();
        let payload = b"secret".to_vec();
        let (sr, rr, _, _) = run_pair(
            id_a,
            id_b,
            vec![],
            vec![],
            payload,
            Box::new(|_: &str| false),
            Box::new(|_: &str| true),
            Box::new(|_: usize| true),
        );
        assert!(sr.is_err(), "sending side must fail on refusal");
        assert!(rr.is_err(), "receiving side must fail on refusal");
    }

    #[test]
    fn mutual_trust_skips_confirm() {
        let id_a = generate().unwrap();
        let id_b = generate().unwrap();
        let trusted_a = vec![id_b.cert.clone()];
        let trusted_b = vec![id_a.cert.clone()];
        let called_a = Arc::new(AtomicBool::new(false));
        let called_b = Arc::new(AtomicBool::new(false));
        let ca = called_a.clone();
        let cb = called_b.clone();
        let payload = b"trusted".to_vec();
        let (sr, rr, _, _) = run_pair(
            id_a,
            id_b,
            trusted_a,
            trusted_b,
            payload,
            Box::new(move |_: &str| {
                ca.store(true, Ordering::SeqCst);
                true
            }),
            Box::new(move |_: &str| {
                cb.store(true, Ordering::SeqCst);
                true
            }),
            Box::new(|_: usize| true),
        );
        assert!(sr.is_ok());
        assert!(rr.is_ok());
        assert!(!called_a.load(Ordering::SeqCst), "A confirm must not run");
        assert!(!called_b.load(Ordering::SeqCst), "B confirm must not run");
    }

    #[test]
    fn accept_refusal_stops_transfer() {
        let id_a = generate().unwrap();
        let id_b = generate().unwrap();
        let payload = b"data".to_vec();
        let (sr, rr, _, _) = run_pair(
            id_a,
            id_b,
            vec![],
            vec![],
            payload,
            Box::new(|_: &str| true),
            Box::new(|_: &str| true),
            Box::new(|_: usize| false),
        );
        assert!(sr.is_err());
        assert!(rr.is_err());
        let msg = format!("{}", sr.unwrap_err());
        assert!(msg.contains("declined"), "unexpected error: {msg}");
    }

    #[test]
    fn oversize_payload_is_rejected_before_allocation() {
        let id_a = generate().unwrap();
        let id_b = generate().unwrap();
        let payload = vec![0u8; MAX_BYTES + 1];
        let accept_called = Arc::new(AtomicBool::new(false));
        let ac = accept_called.clone();
        let (sr, rr, _, _) = run_pair(
            id_a,
            id_b,
            vec![],
            vec![],
            payload,
            Box::new(|_: &str| true),
            Box::new(|_: &str| true),
            Box::new(move |_: usize| {
                ac.store(true, Ordering::SeqCst);
                true
            }),
        );
        assert!(sr.is_err());
        assert!(rr.is_err());
        assert!(
            !accept_called.load(Ordering::SeqCst),
            "accept must not run before the size check"
        );
    }
}
