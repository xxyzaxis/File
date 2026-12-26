use std::path::{Path, PathBuf};

use anyhow::Context as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

pub struct Identity {
	pub cert: CertificateDer<'static>,
	key: Vec<u8>,
	pub fingerprint: String,
	pub id: String,
}

impl Identity {
	pub fn load_or_create(Dir: &Path) -> anyhow::Result<Identity> {

		let (CertPath, KeyPath) = (Dir.join("cert.der"), Dir.join("key.der"));
		let Kept = |path: &Path| match std::fs::read(path) {
			Ok(B) => Ok(Some(B).filter(|B| !B.is_empty())),
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => Ok(None),
			Err(E) => Err(E).with_context(|| format!("cannot read {}", path.display())),
		};
		if let (Some(Cert), Some(Key)) = (Kept(&CertPath)?, Kept(&KeyPath)?) {
			return Ok(Identity::from_parts(CertificateDer::from(Cert), Key));
		}
		std::fs::create_dir_all(Dir).with_context(|| format!("cannot make {}", Dir.display()))?;
		let Key = rcgen::KeyPair::generate().context("cannot make a key")?;
		let Params = rcgen::CertificateParams::new(vec!["foldwick".to_string()]).context("certificate parameters")?;
		let Cert = Params.self_signed(&Key).context("cannot sign the certificate")?;
		let (Cert, Key) = (Cert.der().clone(), Key.serialize_der());
		write_private(&KeyPath, &Key)?;
		std::fs::write(&CertPath, Cert.as_ref()).with_context(|| format!("cannot write {}", CertPath.display()))?;
		Ok(Identity::from_parts(Cert, Key))

	}

	fn from_parts(Cert: CertificateDer<'static>, Key: Vec<u8>) -> Identity {

		let fingerprint = fingerprint(&Cert);
		let Id = id_of(&fingerprint);
		Identity { cert: Cert, key: Key, fingerprint, id: Id }

	}

	pub fn key(&self) -> PrivateKeyDer<'static> {
		PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
	}
}

pub fn fingerprint(Cert: &CertificateDer<'_>) -> String {

	let Digest = ring::digest::digest(&ring::digest::SHA256, Cert.as_ref());
	Digest.as_ref().iter().map(|B| format!("{B:02x}")).collect()

}

pub fn id_of(Fingerprint: &str) -> String {
	Fingerprint.chars().take(20).collect()
}

fn write_private(path: &PathBuf, Bytes: &[u8]) -> anyhow::Result<()> {

	#[cfg(unix)]
	{
		use std::io::Write as _;
		use std::os::unix::fs::OpenOptionsExt as _;
		let mut F = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
		F.write_all(Bytes)?;
		Ok(())
	}
	#[cfg(not(unix))]
	{
		std::fs::write(path, Bytes).with_context(|| format!("cannot write {}", path.display()))
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn an_identity_is_made_once_and_read_back() {

		let Dir = tempfile::tempdir().unwrap();
		let A = super::Identity::load_or_create(Dir.path()).unwrap();
		let B = super::Identity::load_or_create(Dir.path()).unwrap();
		assert_eq!(A.fingerprint, B.fingerprint);
		assert_eq!(A.id.len(), 20);
		assert_eq!(super::fingerprint(&A.cert), A.fingerprint);

	}
}
