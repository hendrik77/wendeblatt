//! TLS for `https://` scanners: trust on first use with a pinned certificate
//! (spec 7.1, 10.2, ADR 0010).
//!
//! A scanner's `_uscans` endpoint presents a self-signed certificate that no public CA
//! vouches for. The trust decision is therefore the user's, once: the SHA-256 of the
//! **leaf certificate** (DER) is shown, confirmed and stored in `config.toml`
//! (`cert_sha256`). From then on a connection is accepted only if the presented leaf
//! certificate has exactly that fingerprint; a different one fails with exit 31.
//!
//! What this module deliberately is **not**: a switch that accepts invalid certificates.
//!
//! * [`PinVerifier`] accepts nothing but the pinned certificate. Host name and validity
//!   dates are not checked (a device certificate carries neither a usable name nor a
//!   reliable clock; the fingerprint is the identity), but the handshake signature is
//!   verified with the certificate's key, so the peer must hold the pinned key.
//! * [`probe_fingerprint`] is the one place that completes a handshake with an
//!   unverified certificate, to *read* it for the confirmation prompt. It sends no
//!   application data and drops the connection right after the handshake.

use std::fmt::Write as _;
use std::io;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, OtherError,
    SignatureScheme, StreamOwned,
};
use sha2::{Digest, Sha256};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, Transport,
    TransportAdapter,
};

use crate::ScannerError;

/// The SHA-256 fingerprint of a DER certificate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Hashes a DER-encoded certificate.
    pub fn of_der(der: &[u8]) -> Self {
        Fingerprint(Sha256::digest(der).into())
    }

    /// Parses 64 hex digits, with or without `:` separators, in any case.
    ///
    /// # Errors
    /// [`ScannerError::Unsupported`] if the text is not a SHA-256 fingerprint.
    pub fn parse(text: &str) -> Result<Self, ScannerError> {
        let digits: Vec<u8> = text
            .trim()
            .bytes()
            .filter(|b| *b != b':')
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let bad = || {
            ScannerError::Unsupported(
                "a SHA-256 fingerprint is 64 hex digits, optionally separated by ':'".into(),
            )
        };
        if digits.len() != 64 || !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err(bad());
        }
        let mut out = [0u8; 32];
        for (i, pair) in digits.chunks_exact(2).enumerate() {
            let hex = |b: u8| {
                char::from(b)
                    .to_digit(16)
                    .and_then(|d| u8::try_from(d).ok())
            };
            out[i] = hex(pair[0])
                .zip(hex(pair[1]))
                .map(|(h, l)| h << 4 | l)
                .ok_or_else(bad)?;
        }
        Ok(Fingerprint(out))
    }

    /// The form stored in the config and shown to the user: lowercase hex pairs
    /// separated by `:`.
    pub fn to_colon_hex(&self) -> String {
        let mut s = String::with_capacity(95);
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                s.push(':');
            }
            let _ = write!(s, "{b:02x}");
        }
        s
    }
}

impl std::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_colon_hex())
    }
}

impl std::fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fingerprint({self})")
    }
}

/// The presented certificate is not the pinned one.
#[derive(Debug)]
struct PinMismatch {
    expected: Fingerprint,
    actual: Fingerprint,
}

impl std::fmt::Display for PinMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the scanner presented a different certificate than the pinned one \
             (pinned {}, presented {})",
            self.expected, self.actual
        )
    }
}

impl std::error::Error for PinMismatch {}

fn provider() -> Arc<CryptoProvider> {
    // The ring provider has no post-quantum key exchange (rustls deprecates it for that
    // reason); it is the one without a C toolchain requirement, and a scanner on the
    // local network does not offer post-quantum groups anyway.
    #[allow(deprecated)]
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Accepts exactly one certificate: the pinned leaf.
#[derive(Debug)]
struct PinVerifier {
    pin: Fingerprint,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = Fingerprint::of_der(end_entity.as_ref());
        if actual == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(PinMismatch {
                    expected: self.pin,
                    actual,
                })),
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Accepts any certificate so that [`probe_fingerprint`] can read it. Never used for a
/// connection that carries data.
#[derive(Debug)]
struct ReadOnlyVerifier {
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for ReadOnlyVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

fn client_config(verifier: Arc<dyn ServerCertVerifier>) -> Result<Arc<ClientConfig>, ScannerError> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| ScannerError::TlsPolicy(format!("TLS setup failed: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn server_name(host: &str) -> Result<ServerName<'static>, ScannerError> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    ServerName::try_from(bare.to_string())
        .map_err(|_| ScannerError::Unsupported(format!("invalid scanner host name {bare:?}")))
}

/// Maps a TLS failure to the scanner error: a pin mismatch gets its own message.
pub(crate) fn tls_error(e: &rustls::Error) -> ScannerError {
    if let rustls::Error::InvalidCertificate(CertificateError::Other(other)) = e
        && let Some(m) = other.0.downcast_ref::<PinMismatch>()
    {
        return ScannerError::TlsPolicy(m.to_string());
    }
    ScannerError::TlsPolicy(format!(
        "TLS handshake with the scanner failed: {}",
        wendeblatt_core::text::printable(&e.to_string(), 160)
    ))
}

/// Connects to `host:port`, completes a TLS handshake **without trusting** the
/// certificate and returns the SHA-256 of the leaf certificate the scanner presents. For
/// the confirmation step of trust on first use only: no application data is sent.
///
/// # Errors
/// [`ScannerError::Unreachable`] if the TCP connection fails,
/// [`ScannerError::TlsPolicy`] if the handshake fails.
pub fn probe_fingerprint(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<Fingerprint, ScannerError> {
    let unreachable = |e: &dyn std::fmt::Display| ScannerError::Unreachable(e.to_string());
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let addr = (bare, port)
        .to_socket_addrs()
        .map_err(|e| unreachable(&e))?
        .next()
        .ok_or_else(|| unreachable(&"the host name did not resolve"))?;
    let mut tcp = TcpStream::connect_timeout(&addr, timeout).map_err(|e| unreachable(&e))?;
    tcp.set_read_timeout(Some(timeout))
        .map_err(|e| unreachable(&e))?;
    tcp.set_write_timeout(Some(timeout))
        .map_err(|e| unreachable(&e))?;
    let verifier = Arc::new(ReadOnlyVerifier {
        algorithms: provider().signature_verification_algorithms,
    });
    let mut conn = ClientConnection::new(client_config(verifier)?, server_name(host)?)
        .map_err(|e| tls_error(&e))?;
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).map_err(|e| {
            match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
                Some(r) => tls_error(r),
                None => unreachable(&e),
            }
        })?;
    }
    let leaf = conn
        .peer_certificates()
        .and_then(<[CertificateDer<'_>]>::first)
        .ok_or_else(|| ScannerError::TlsPolicy("the scanner presented no certificate".into()))?;
    Ok(Fingerprint::of_der(leaf.as_ref()))
}

/// The ureq connector that wraps a TCP transport in TLS verified by the pin.
#[derive(Debug)]
pub(crate) struct PinnedTlsConnector {
    config: Arc<ClientConfig>,
}

impl PinnedTlsConnector {
    pub(crate) fn new(pin: Fingerprint) -> Result<Self, ScannerError> {
        let verifier = Arc::new(PinVerifier {
            pin,
            algorithms: provider().signature_verification_algorithms,
        });
        Ok(Self {
            config: client_config(verifier)?,
        })
    }
}

impl<In: Transport> Connector<In> for PinnedTlsConnector {
    type Out = Either<In, PinnedTlsTransport>;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        let Some(transport) = chained else {
            return Ok(None);
        };
        // Plain `http://` (or an already encrypted transport) passes through.
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(Either::A(transport)));
        }
        let host = details.uri.host().unwrap_or_default();
        let name = server_name(host).map_err(|_| ureq::Error::Tls("invalid scanner host name"))?;
        let mut conn = ClientConnection::new(Arc::clone(&self.config), name)?;
        let mut sock = TransportAdapter::new(transport.boxed(), details.current_time.clone());
        sock.set_timeout(details.timeout);
        if let Err(e) = conn.complete_io(&mut sock) {
            // `complete_io` wraps a rustls failure in an `io::Error`; unwrap it so that
            // the caller can tell a pin mismatch from a network error.
            return Err(
                match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
                    Some(r) => ureq::Error::Rustls(r.clone()),
                    None => ureq::Error::Io(e),
                },
            );
        }
        let stream = StreamOwned { conn, sock };
        let buffers = LazyBuffers::new(
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        );
        Ok(Some(Either::B(PinnedTlsTransport { buffers, stream })))
    }
}

/// A TLS stream over a ureq transport.
pub(crate) struct PinnedTlsTransport {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl std::fmt::Debug for PinnedTlsTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinnedTlsTransport")
    }
}

impl Transport for PinnedTlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        use io::Write as _;
        self.stream.get_mut().set_timeout(timeout);
        let output = &self.buffers.output()[..amount];
        self.stream.write_all(output)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        use io::Read as _;
        self.stream.get_mut().set_timeout(timeout);
        let input = self.buffers.input_append_buf();
        let amount = self.stream.read(input)?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_parse_in_every_common_notation_and_print_in_one() {
        let der = b"not really a certificate";
        let fp = Fingerprint::of_der(der);
        let colon = fp.to_colon_hex();
        assert_eq!(colon.len(), 95);
        assert_eq!(colon, colon.to_lowercase());
        assert_eq!(Fingerprint::parse(&colon).unwrap(), fp);
        assert_eq!(Fingerprint::parse(&colon.to_uppercase()).unwrap(), fp);
        assert_eq!(Fingerprint::parse(&colon.replace(':', "")).unwrap(), fp);
        assert_eq!(Fingerprint::parse(&format!("  {colon}\n")).unwrap(), fp);
        for bad in [
            "",
            "abc",
            &colon[..94],
            &format!("{colon}:00"),
            &colon.replace('a', "g"),
        ] {
            assert!(Fingerprint::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_fingerprint_is_sha256_of_the_der_bytes() {
        // SHA-256 of the empty input.
        assert_eq!(
            Fingerprint::of_der(b"").to_colon_hex(),
            "e3:b0:c4:42:98:fc:1c:14:9a:fb:f4:c8:99:6f:b9:24:27:ae:41:e4:64:9b:93:4c:a4:95:99:1b:78:52:b8:55"
        );
    }
}
