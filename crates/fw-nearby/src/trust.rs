use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "trusted.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedDevice {
	pub id: String,
	pub name: String,
	pub fingerprint: String,
	#[serde(default)]
	pub speed_bps: u64,
	#[serde(default)]
	pub speed_measured: bool,
}

pub struct TrustStore {
	path: PathBuf,
	devices: Vec<TrustedDevice>,
	unread: bool,
}

impl TrustStore {
	pub fn load(Dir: &Path) -> TrustStore {

		let path = Dir.join(FILE);
		let (mut Devices, mut Unread) = (Vec::new(), false);
		match std::fs::read(&path) {
			Ok(B) => match serde_json::from_slice(&B) {
				Ok(D) => Devices = D,
				Err(E) => {
					log::warn!("nearby: {} is damaged ({E}); kept as {FILE}.damaged", path.display());
					Unread = std::fs::rename(&path, Dir.join(format!("{FILE}.damaged"))).is_err();
				}
			},
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => {}
			Err(E) => {
				log::warn!("nearby: cannot read {}: {E}", path.display());
				Unread = true;
			}
		}
		TrustStore { path, devices: Devices, unread: Unread }

	}

	pub fn devices(&self) -> &[TrustedDevice] {
		&self.devices
	}

	pub fn trusts(&self, Fingerprint: &str) -> bool {
		self.devices.iter().any(|D| D.fingerprint == Fingerprint)
	}

	pub fn is_trusted_id(&self, Id: &str) -> bool {
		self.devices.iter().any(|D| D.id == Id)
	}

	pub fn add(&mut self, Device: TrustedDevice) -> std::io::Result<()> {

		self.devices.retain(|D| D.fingerprint != Device.fingerprint);
		self.devices.push(Device);
		self.save()

	}

	pub fn set_speed(&mut self, Id: &str, Bps: u64, Measured: bool) -> std::io::Result<()> {

		let Some(D) = self.devices.iter_mut().find(|D| D.id == Id) else { return Ok(()) };
		D.speed_bps = Bps;
		D.speed_measured = Measured;
		self.save()

	}

	pub fn remove(&mut self, Id: &str) -> std::io::Result<bool> {

		let Before = self.devices.len();
		self.devices.retain(|D| D.id != Id);
		if self.devices.len() == Before {
			return Ok(false);
		}
		self.save().map(|_| true)

	}

	fn save(&self) -> std::io::Result<()> {

		if self.unread {
			return Err(std::io::Error::other(format!("{} could not be read, so it is not replaced", self.path.display())));
		}
		if let Some(Dir) = self.path.parent() {
			std::fs::create_dir_all(Dir)?;
		}
		let Tmp = self.path.with_extension("json.tmp");
		std::fs::write(&Tmp, serde_json::to_vec_pretty(&self.devices)?)?;
		std::fs::rename(&Tmp, &self.path)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_damaged_file_is_kept_aside_and_an_unreadable_one_is_not_replaced() {

		let Device = || TrustedDevice { id: "a1".into(), name: "Desk".into(), fingerprint: "ff".into(), ..Default::default() };
		let Dir = tempfile::tempdir().unwrap();
		std::fs::write(Dir.path().join(FILE), b"[{\"id\":").unwrap();
		TrustStore::load(Dir.path()).add(Device()).unwrap();
		assert_eq!(std::fs::read(Dir.path().join("trusted.json.damaged")).unwrap(), b"[{\"id\":");
		assert!(TrustStore::load(Dir.path()).trusts("ff"));

		let Dir = tempfile::tempdir().unwrap();
		std::fs::create_dir(Dir.path().join(FILE)).unwrap();
		assert!(TrustStore::load(Dir.path()).add(Device()).is_err());
		assert!(Dir.path().join(FILE).is_dir());

	}

	#[test]
	fn trusted_devices_are_kept_and_forgotten() {

		let Dir = tempfile::tempdir().unwrap();
		let mut S = TrustStore::load(Dir.path());
		S.add(TrustedDevice { id: "a1".into(), name: "Desk".into(), fingerprint: "ff".into(), ..Default::default() }).unwrap();
		let S2 = TrustStore::load(Dir.path());
		assert!(S2.trusts("ff") && S2.is_trusted_id("a1"));
		assert!(S.remove("a1").unwrap());
		assert!(!TrustStore::load(Dir.path()).trusts("ff"));

	}
}
