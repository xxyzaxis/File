use fw_core::desktop::registry::{Hive, RegRead};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

pub struct SystemRegistry;

fn open(Hive: Hive, key: &str) -> Option<Key> {
	match Hive {
		Hive::CurrentUser => CURRENT_USER.open(key).ok(),
		Hive::LocalMachine => LOCAL_MACHINE.open(key).ok(),
	}
}

impl RegRead for SystemRegistry {
	fn string(&self, Hive: Hive, key: &str, Name: &str) -> Option<String> {
		open(Hive, key)?.get_string(Name).ok()
	}
	fn dword(&self, Hive: Hive, key: &str, Name: &str) -> Option<u32> {
		open(Hive, key)?.get_u32(Name).ok()
	}
	fn binary(&self, Hive: Hive, key: &str, Name: &str) -> Option<Vec<u8>> {

		let V = open(Hive, key)?.get_value(Name).ok()?;
		Some(V.to_vec())

	}
	fn subkeys(&self, Hive: Hive, key: &str) -> Vec<String> {
		open(Hive, key).and_then(|K| K.keys().ok().map(|It| It.collect())).unwrap_or_default()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_the_real_registry() {

		let R = SystemRegistry;
		assert!(R.string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "ProductName").is_some());
		assert!(R.dword(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "ProductName").is_none(), "a string is not a dword");
		assert!(R.string(Hive::LocalMachine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "NoSuchValueAnywhere").is_none());
		assert!(R.string(Hive::CurrentUser, r"No\Such\Key", "x").is_none());
		assert!(!R.subkeys(Hive::CurrentUser, "Software").is_empty());
		assert!(R.subkeys(Hive::CurrentUser, r"No\Such\Key").is_empty());
		assert!(R.binary(Hive::CurrentUser, r"Control Panel\Desktop", "NoSuchBinary").is_none());

	}
}
