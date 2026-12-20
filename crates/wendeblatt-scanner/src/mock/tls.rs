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

use rcgen::{CertificateParams, KeyPair, PKCS_RSA_SHA256, SanType};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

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
        Self::with_key(&KeyPair::generate().expect("a key pair"))
    }

    /// Like [`SelfSigned::generate`] with an RSA 2048 key (what an older Epson firmware
    /// may present). The key is a throw-away test key in the repository
    /// (`test_rsa_2048_pkcs8.der`); it protects nothing.
    ///
    /// # Panics
    /// If the embedded key cannot be used.
    pub fn generate_rsa() -> Self {
        let der = PrivatePkcs8KeyDer::from(include_bytes!("test_rsa_2048_pkcs8.der").to_vec());
        let key = KeyPair::from_pkcs8_der_and_sign_algo(&der, &PKCS_RSA_SHA256)
            .expect("the embedded RSA test key");
        Self::with_key(&key)
    }

    fn with_key(key: &KeyPair) -> Self {
        let mut params =
            CertificateParams::new(vec!["scanner.invalid".to_string()]).expect("parameters");
        params.subject_alt_names.push(SanType::IpAddress(
            "127.0.0.1".parse().expect("an IP address"),
        ));
        let cert = params.self_signed(key).expect("a certificate");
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

/// Protocol versions a [`TlsFront`] offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsVersions {
    /// TLS 1.3 and 1.2.
    Both,
    /// Only TLS 1.2.
    Tls12Only,
    /// Only TLS 1.3.
    Tls13Only,
}

#[derive(Debug)]
struct Fixed(Arc<CertifiedKey>);

impl ResolvesServerCert for Fixed {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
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
        Self::start_with(upstream, identity, identity, TlsVersions::Both)
    }

    /// Starts a front that presents the certificate of `cert_of` but signs the handshake
    /// with the key of `key_of`: a peer that copied a certificate (which is public)
    /// without owning its private key.
    ///
    /// # Panics
    /// As [`TlsFront::start`].
    pub fn start_impersonating(
        upstream: SocketAddr,
        cert_of: &SelfSigned,
        key_of: &SelfSigned,
    ) -> Self {
        Self::start_with(upstream, cert_of, key_of, TlsVersions::Both)
    }

    /// Starts a front restricted to the given protocol versions.
    ///
    /// # Panics
    /// As [`TlsFront::start`].
    pub fn start_versions(
        upstream: SocketAddr,
        identity: &SelfSigned,
        versions: TlsVersions,
    ) -> Self {
        Self::start_with(upstream, identity, identity, versions)
    }

    fn start_with(
        upstream: SocketAddr,
        cert_of: &SelfSigned,
        key_of: &SelfSigned,
        versions: TlsVersions,
    ) -> Self {
        #[allow(deprecated)] // the ring provider, as the client uses
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let key = rustls::crypto::ring::sign::any_supported_type(
            &rustls::pki_types::PrivateKeyDer::try_from(key_of.key_der.clone())
                .expect("a PKCS#8 key"),
        )
        .expect("a supported key");
        // `CertifiedKey::new` does not check that key and certificate belong together.
        let certified = Arc::new(CertifiedKey::new(
            vec![CertificateDer::from(cert_of.cert_der.clone())],
            key,
        ));
        let versions: &[&'static rustls::SupportedProtocolVersion] = match versions {
            TlsVersions::Both => &[&rustls::version::TLS13, &rustls::version::TLS12],
            TlsVersions::Tls12Only => &[&rustls::version::TLS12],
            TlsVersions::Tls13Only => &[&rustls::version::TLS13],
        };
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .expect("protocol versions")
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Fixed(certified)));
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
