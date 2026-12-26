use fw_core::recycle_bin::{BinSettings, BinSettingsStore, Changes, VolumeBin};
use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
use windows::Win32::UI::Shell::{SHELLSTATEA, SHGetSetSettings, SSF_NOCONFIRMRECYCLE};
use windows::core::PCWSTR;
use windows_registry::CURRENT_USER;

use crate::drives::{DriveKind, list_drives};
use crate::wide::{from_wide, wide};

const VOLUME_KEYS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";

const NO_CONFIRM_BIT: i32 = 1 << 2;

pub fn volume_id_from_name(Name: &str) -> Option<String> {

	let Rest = Name.strip_prefix(r"\\?\Volume")?.trim_end_matches('\\');
	is_guid_in_braces(Rest).then(|| Rest.to_ascii_uppercase())

}

pub fn is_guid_in_braces(S: &str) -> bool {

	let B = S.as_bytes();
	if B.len() != 38 || B[0] != b'{' || B[37] != b'}' {
		return false;
	}
	B[1..37].iter().enumerate().all(|(I, c)| if matches!(I, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })

}

fn volume_id(Root: &str) -> Option<String> {

	let W = wide(Root);
	let mut Buf = [0u16; 64];
	unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(W.as_ptr()), &mut Buf) }.ok()?;
	volume_id_from_name(&from_wide(&Buf))

}

fn volumes() -> Vec<(String, String, u64)> {
	list_drives()
		.into_iter()
		.filter(|D| D.kind == DriveKind::Fixed)
		.filter_map(|D| Some((volume_id(&D.root.to_string_lossy())?, format!("{}:", D.letter), D.total / (1024 * 1024))))
		.collect()
}

fn confirm_state() -> bool {

	let mut Ss = SHELLSTATEA::default();
	unsafe { SHGetSetSettings(Some(&mut Ss), SSF_NOCONFIRMRECYCLE, false) };
	Ss._bitfield1 & NO_CONFIRM_BIT == 0

}

pub fn windows_asks_before_recycling() -> bool {
	confirm_state() || confirm_forced_by_policy()
}

fn confirm_forced_by_policy() -> bool {
	CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").and_then(|K| K.get_u32("ConfirmFileDelete")).is_ok_and(|V| V == 1)
}

fn read_volume(Id: &str) -> (Option<u32>, bool) {
	match CURRENT_USER.open(format!(r"{VOLUME_KEYS}\{Id}")) {
		Ok(K) => (K.get_u32("MaxCapacity").ok(), K.get_u32("NukeOnDelete").is_ok_and(|V| V != 0)),
		Err(_) => (None, false),
	}
}

pub struct SystemBinSettings;

impl BinSettingsStore for SystemBinSettings {
	fn read(&self) -> anyhow::Result<BinSettings> {

		crate::shell::ensure_com();
		let volumes = volumes()
			.into_iter()
			.map(|(Id, Label, CapacityMb)| {
				let (MaxMb, RemoveImmediately) = read_volume(&Id);
				VolumeBin { id: Id, label: Label, capacity_mb: CapacityMb, max_mb: MaxMb, remove_immediately: RemoveImmediately }
			})
			.collect();
		let Locked = confirm_forced_by_policy();
		Ok(BinSettings { volumes, confirm_delete: Locked || confirm_state(), confirm_locked: Locked })

	}

	fn write(&self, changes: &Changes) -> anyhow::Result<()> {

		crate::shell::ensure_com();
		let Known = volumes();
		for V in &changes.volumes {
			anyhow::ensure!(is_guid_in_braces(&V.id) && Known.iter().any(|(id, _, _)| id.eq_ignore_ascii_case(&V.id)), "unknown drive");
			if let Some(Mb) = V.max_mb {
				anyhow::ensure!(Mb >= 1, "size below 1 MB");
			}
		}
		for V in &changes.volumes {
			let Key = CURRENT_USER.create(format!(r"{VOLUME_KEYS}\{}", V.id))?;
			if let Some(Mb) = V.max_mb {
				Key.set_u32("MaxCapacity", Mb)?;
			}
			if let Some(Nuke) = V.remove_immediately {
				Key.set_u32("NukeOnDelete", u32::from(Nuke))?;
			}
		}
		if let Some(Confirm) = changes.confirm_delete {
			anyhow::ensure!(!confirm_forced_by_policy(), "the delete confirmation is set by a policy");
			let mut Ss = SHELLSTATEA::default();
			if !Confirm {
				Ss._bitfield1 |= NO_CONFIRM_BIT;
			}
			unsafe { SHGetSetSettings(Some(&mut Ss), SSF_NOCONFIRMRECYCLE, true) };
			anyhow::ensure!(confirm_state() == Confirm, crate::tr::tr("Windows silme onayı ayarını kabul etmedi"));
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_volume_name_gives_its_key() {

		assert_eq!(
			volume_id_from_name(r"\\?\Volume{0d54cb8d-1f2a-4c3b-9a8e-0123456789ab}\").as_deref(),
			Some("{0D54CB8D-1F2A-4C3B-9A8E-0123456789AB}")
		);
		assert_eq!(volume_id_from_name(r"\\?\Volume{0d54cb8d-1f2a-4c3b-9a8e-0123456789ab}").as_deref(), Some("{0D54CB8D-1F2A-4C3B-9A8E-0123456789AB}"));
		for Bad in ["", r"C:\", r"\\?\Volume{}\", r"\\?\Volume{0d54cb8d-1f2a-4c3b-9a8e-0123456789a}\", r"\\?\Volume{zd54cb8d-1f2a-4c3b-9a8e-0123456789ab}\", r"\\?\C:\"] {
			assert_eq!(volume_id_from_name(Bad), None, "{Bad}");
		}
		assert!(!is_guid_in_braces(r"{0D54CB8D-1F2A-4C3B-9A8E-0123456789AB}\..\x"));
		assert!(!is_guid_in_braces("{0D54CB8D1F2A-4C3B-9A8E-0123456789AB--}"));

	}

	#[test]
	fn the_real_settings_read() {

		let S = SystemBinSettings.read().unwrap();
		for V in &S.volumes {
			assert!(is_guid_in_braces(&V.id) && V.label.ends_with(':'));
			assert!(V.max_mb.is_none_or(|m| m > 0));
		}
		println!("bin settings: {} drives, confirmation {}", S.volumes.len(), S.confirm_delete);

	}
}
