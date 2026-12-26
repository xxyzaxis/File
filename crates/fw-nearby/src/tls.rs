use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};

use crate::identity::Identity;

pub const ALPN: &[u8] = b"foldwick-nearby/1";

#[allow(deprecated, reason = "Nearby uses Quinn’s ring backend. Changing providers requires a separate compatibility decision.")]
fn provider() -> Arc<CryptoProvider> {
	Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Debug)]
struct AnyCert(WebPkiSupportedAlgorithms);

impl AnyCert {
	fn new() -> AnyCert {
		AnyCert(provider().signature_verification_algorithms)
	}
}

impl ServerCertVerifier for AnyCert {
	fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
		Ok(ServerCertVerified::assertion())
	}
	fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
		Err(rustls::Error::General("TLS 1.2 is not used".into()))
	}
	fn verify_tls13_signature(&self, Message: &[u8], Cert: &CertificateDer<'_>, Dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
		rustls::crypto::verify_tls13_signature(Message, Cert, Dss, &self.0)
	}
	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		self.0.supported_schemes()
	}
}

impl ClientCertVerifier for AnyCert {
	fn root_hint_subjects(&self) -> &[DistinguishedName] {
		&[]
	}
	fn verify_client_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
		Ok(ClientCertVerified::assertion())
	}
	fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
		Err(rustls::Error::General("TLS 1.2 is not used".into()))
	}
	fn verify_tls13_signature(&self, Message: &[u8], Cert: &CertificateDer<'_>, Dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
		rustls::crypto::verify_tls13_signature(Message, Cert, Dss, &self.0)
	}
	fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
		self.0.supported_schemes()
	}
	fn client_auth_mandatory(&self) -> bool {
		true
	}
}

fn transport() -> Arc<quinn::TransportConfig> {

	let mut T = quinn::TransportConfig::default();
	T.stream_receive_window(quinn::VarInt::from_u32(16 << 20));
	T.receive_window(quinn::VarInt::from_u32(64 << 20));
	T.send_window(64 << 20);
	T.max_concurrent_uni_streams(quinn::VarInt::from_u32(64));
	T.keep_alive_interval(Some(std::time::Duration::from_secs(5)));
	T.max_idle_timeout(Some(quinn::VarInt::from_u32(30_000).into()));
	Arc::new(T)

}

pub fn server_config(Me: &Identity) -> anyhow::Result<quinn::ServerConfig> {

	let mut Tls = rustls::ServerConfig::builder_with_provider(provider())
		.with_protocol_versions(&[&rustls::version::TLS13])?
		.with_client_cert_verifier(Arc::new(AnyCert::new()))
		.with_single_cert(vec![Me.cert.clone()], Me.key())?;
	Tls.alpn_protocols = vec![ALPN.to_vec()];
	let mut Cfg = quinn::ServerConfig::with_crypto(Arc::new(quinn::crypto::rustls::QuicServerConfig::try_from(Tls)?));
	Cfg.transport_config(transport());
	Ok(Cfg)

}

pub fn client_config(Me: &Identity) -> anyhow::Result<quinn::ClientConfig> {

	let mut Tls = rustls::ClientConfig::builder_with_provider(provider())
		.with_protocol_versions(&[&rustls::version::TLS13])?
		.dangerous()
		.with_custom_certificate_verifier(Arc::new(AnyCert::new()))
		.with_client_auth_cert(vec![Me.cert.clone()], Me.key())?;
	Tls.alpn_protocols = vec![ALPN.to_vec()];
	let mut Cfg = quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(Tls)?));
	Cfg.transport_config(transport());
	Ok(Cfg)

}

pub fn peer_fingerprint(Conn: &quinn::Connection) -> Option<String> {

	let Any = Conn.peer_identity()?;
	let Certs = Any.downcast::<Vec<CertificateDer<'static>>>().ok()?;
	Certs.first().map(crate::identity::fingerprint)

}

pub fn pairing_code(Conn: &quinn::Connection) -> Option<String> {

	let mut Out = [0u8; 8];
	Conn.export_keying_material(&mut Out, b"foldwick nearby pairing", b"").ok()?;
	Some(format!("{:06}", u64::from_be_bytes(Out) % 1_000_000))

}
