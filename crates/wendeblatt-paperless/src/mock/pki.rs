//! A throw-away certificate authority for TLS tests: one root, any number of server
//! certificates for `127.0.0.1` and `localhost`.

use rcgen::{
    BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose, SanType,
};

use super::TlsIdentity;

/// A test certificate authority.
pub struct TestPki {
    pem: String,
    params: CertificateParams,
    key: KeyPair,
}

impl TestPki {
    /// Creates a new root CA.
    ///
    /// # Panics
    /// If certificate generation fails (a test environment problem).
    pub fn new() -> Self {
        let ca_key = KeyPair::generate().expect("a key pair");
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("CA parameters");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "Wendeblatt test CA");
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let ca_pem = params.self_signed(&ca_key).expect("a CA certificate").pem();
        Self {
            pem: ca_pem,
            params,
            key: ca_key,
        }
    }

    /// The CA certificate as PEM (the content of a `ca_file`).
    pub fn ca_pem(&self) -> &str {
        &self.pem
    }

    /// A server certificate valid for `127.0.0.1` and `localhost`, signed by this CA.
    ///
    /// # Panics
    /// If certificate generation fails.
    pub fn server_identity(&self) -> TlsIdentity {
        self.server_identity_for(&["localhost"], true)
    }

    /// A server certificate for the given DNS names (and `127.0.0.1` if `with_ip`).
    ///
    /// # Panics
    /// If certificate generation fails.
    pub fn server_identity_for(&self, dns_names: &[&str], with_ip: bool) -> TlsIdentity {
        let key = KeyPair::generate().expect("a key pair");
        let mut params = CertificateParams::new(
            dns_names
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        )
        .expect("server parameters");
        if with_ip {
            params.subject_alt_names.push(SanType::IpAddress(
                "127.0.0.1".parse().expect("an IP address"),
            ));
        }
        let issuer = Issuer::from_params(&self.params, &self.key);
        let cert = params
            .signed_by(&key, &issuer)
            .expect("a server certificate");
        TlsIdentity {
            cert_chain_der: vec![cert.der().to_vec()],
            key_der: key.serialize_der(),
        }
    }
}

impl Default for TestPki {
    fn default() -> Self {
        Self::new()
    }
}
