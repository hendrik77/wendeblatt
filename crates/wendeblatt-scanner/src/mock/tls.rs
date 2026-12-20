//! A TLS front for the mock scanner: terminates TLS with a throw-away self-signed
//! certificate and forwards the plain bytes to the mock's HTTP port. This is what an
//! `https://` scanner looks like to the client (spec 7.1): a certificate that no CA
//! vouches for, identified by its fingerprint.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use rcgen::{CertificateParams, KeyPair, SanType};

use crate::tls::Fingerprint;

/// A self-signed certificate and its key.
pub struct SelfSigned {
    /// The certificate, DER.
    pub cert_der: Vec<u8>,
    key_der: Vec<u8>,
}

impl SelfSigned {
    /// Generates a certificate for `127.0.0.1` and `scanner.invalid` (a name the
    /// client never checks).
    ///
    /// # Panics
    /// If generation fails (a test environment problem).
    pub fn generate() -> Self {
        let key = KeyPair::generate().expect("a key pair");
        let mut params =
            CertificateParams::new(vec!["scanner.invalid".to_string()]).expect("parameters");
        params.subject_alt_names.push(SanType::IpAddress(
            "127.0.0.1".parse().expect("an IP address"),
        ));
        let cert = params.self_signed(&key).expect("a certificate");
        Self {
            cert_der: cert.der().to_vec(),
            key_der: key.serialize_der(),
        }
    }

    /// The SHA-256 fingerprint of the certificate.
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of_der(&self.cert_der)
    }
}

/// A running TLS front; it stops when dropped.
pub struct TlsFront {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn serve(stream: TcpStream, upstream: SocketAddr, config: Arc<rustls::ServerConfig>) {
    let _ = stream.set_nodelay(true);
    let Ok(conn) = rustls::ServerConnection::new(config) else {
        return;
    };
    let Ok(back) = TcpStream::connect(upstream) else {
        return;
    };
    let Ok(back_reader) = back.try_clone() else {
        return;
    };
    // One TLS stream shared between the two directions: requests go to the mock on this
    // thread; the mock's answers are written back after each request is read. The mock
    // speaks plain request-response HTTP, so a simple alternating pump is enough.
    let mut tls = rustls::StreamOwned::new(conn, stream);
    let _ = tls.sock.set_read_timeout(Some(Duration::from_millis(50)));
    let mut back_writer = back;
    let mut back_reader = back_reader;
    let _ = back_reader.set_read_timeout(Some(Duration::from_millis(50)));
    let mut buf = [0u8; 16 * 1024];
    loop {
        match tls.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if back_writer.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
        loop {
            match back_reader.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => {
                    if tls.write_all(&buf[..n]).is_err() || tls.flush().is_err() {
                        return;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(_) => return,
            }
        }
    }
}

impl TlsFront {
    /// Starts a TLS listener on a free port of `127.0.0.1` that forwards to `upstream`.
    ///
    /// # Panics
    /// If no port can be bound or the certificate is unusable (a test helper).
    pub fn start(upstream: SocketAddr, identity: &SelfSigned) -> Self {
        #[allow(deprecated)] // the ring provider, as the client uses
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("protocol versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(
                    identity.cert_der.clone(),
                )],
                rustls::pki_types::PrivateKeyDer::try_from(identity.key_der.clone())
                    .expect("a PKCS#8 key"),
            )
            .expect("a usable certificate");
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the TLS front");
        listener.set_nonblocking(true).expect("non-blocking");
        let addr = listener.local_addr().expect("local address");
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let config = Arc::clone(&config);
                            std::thread::spawn(move || serve(stream, upstream, config));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            })
        };
        Self {
            addr,
            stop,
            thread: Some(thread),
        }
    }

    /// The address the TLS front listens on.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The base URL of the eSCL root behind the front, for example
    /// `https://127.0.0.1:41234/eSCL`.
    pub fn url(&self, root: &str) -> String {
        format!("https://{}/{root}", self.addr)
    }
}

impl Drop for TlsFront {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
