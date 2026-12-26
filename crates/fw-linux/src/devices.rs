use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::drives::{Drive, DriveKind};

#[derive(Debug, Clone, Default)]
pub struct Volume {
	pub dev: String,
	pub disk: String,
	pub mount: Option<PathBuf>,
	pub fs: String,
	pub label: String,
	pub uuid: String,
	pub size: u64,
	pub removable: bool,
	pub rotational: bool,
	pub usb: bool,
	pub model: String,
	pub network: bool,
	pub source: String,
}

impl Volume {
	pub fn root(&self) -> PathBuf {

		if let Some(M) = &self.mount {
			return M.clone();
		}
		let User = std::env::var("USER").unwrap_or_default();
		let Name = if !self.label.is_empty() { self.label.clone() } else if !self.uuid.is_empty() { self.uuid.clone() } else { self.dev.clone() };
		PathBuf::from("/run/media").join(User).join(Name)

	}
}

const SYSTEM_MOUNTS: &[&str] = &["/boot", "/boot/efi", "/efi", "/home", "/var", "/usr", "/tmp", "/srv", "/opt", "/root", "/nix", "/gnu", "/recovery"];
const NOT_FILES: &[&str] = &["swap", "crypto_LUKS", "LVM2_member", "linux_raid_member", "zfs_member", "bcache", "ddf_raid_member", "isw_raid_member", "BitLocker"];
const NETWORK_FS: &[&str] = &["nfs", "nfs4", "cifs", "smb3", "smbfs", "fuse.sshfs", "fuse.rclone", "davfs", "fuse.davfs2", "9p", "virtiofs", "afpfs", "fuse.s3fs"];
const HIDDEN_PART_TYPES: &[&str] = &["c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "e3c9e316-0b5c-4db8-817d-f92df00215ae", "de94bba4-06d1-4d40-a16a-bfd50179d6ac", "21686148-6449-6e6f-744e-656564454649"];

fn read(P: impl AsRef<Path>) -> String {
	std::fs::read_to_string(P).map(|S| S.trim().to_string()).unwrap_or_default()
}

fn unescape(S: &str) -> String {

	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'\\' && I + 3 < B.len() && B[I + 1..I + 4].iter().all(|C| (b'0'..=b'7').contains(C)) {
			Out.push(((B[I + 1] - b'0') << 6) | ((B[I + 2] - b'0') << 3) | (B[I + 3] - b'0'));
			I += 4;
		} else {
			Out.push(B[I]);
			I += 1;
		}
	}
	String::from_utf8_lossy(&Out).into_owned()

}

fn unescape_udev(S: &str) -> String {

	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'\\' && I + 3 < B.len() && B[I + 1] == b'x' {
			if B[I + 2].is_ascii_hexdigit()
				&& B[I + 3].is_ascii_hexdigit()
				&& let Ok(V) = u8::from_str_radix(&S[I + 2..I + 4], 16)
			{
				Out.push(V);
				I += 4;
				continue;
			}
		}
		Out.push(B[I]);
		I += 1;
	}
	String::from_utf8_lossy(&Out).into_owned()

}

pub struct Mount {
	pub majmin: String,
	pub point: PathBuf,
	pub fstype: String,
	pub source: String,
}

pub fn parse_mountinfo(Text: &str) -> Vec<Mount> {
	Text.lines()
		.filter_map(|L| {
			let (Left, Right) = L.split_once(" - ")?;
			let F: Vec<&str> = Left.split(' ').collect();
			let R: Vec<&str> = Right.split(' ').collect();
			Some(Mount { majmin: F.get(2)?.to_string(), point: PathBuf::from(unescape(F.get(4)?)), fstype: R.first()?.to_string(), source: unescape(R.get(1).unwrap_or(&"")) })
		})
		.collect()
}

fn udev(Majmin: &str) -> HashMap<String, String> {
	read(format!("/run/udev/data/b{Majmin}"))
		.lines()
		.filter_map(|L| L.strip_prefix("E:")?.split_once('='))
		.map(|(K, V)| (K.to_string(), V.to_string()))
		.collect()
}

pub fn scan() -> Vec<Volume> {

	let Mounts = parse_mountinfo(&read("/proc/self/mountinfo"));
	let mut ByDev: HashMap<String, Vec<&Mount>> = HashMap::new();
	let mut BySource: HashMap<String, Vec<&Mount>> = HashMap::new();
	for M in &Mounts {
		ByDev.entry(M.majmin.clone()).or_default().push(M);
		if M.source.starts_with("/dev/") {
			let Name = std::fs::canonicalize(&M.source).ok().and_then(|P| P.file_name().map(|N| N.to_string_lossy().into_owned()));
			if let Some(Name) = Name {
				BySource.entry(Name).or_default().push(M);
			}
		}
	}
	let mut Out = Vec::new();
	let mut Entries: Vec<String> = std::fs::read_dir("/sys/class/block").map(|Rd| Rd.flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
	Entries.sort();
	for Dev in Entries {
		if ["loop", "ram", "zram", "fd"].iter().any(|P| Dev.starts_with(P)) {
			continue;
		}
		let Sys = PathBuf::from("/sys/class/block").join(&Dev);
		let Majmin = read(Sys.join("dev"));
		if Majmin.is_empty() {
			continue;
		}
		let Props = udev(&Majmin);
		let Fs = Props.get("ID_FS_TYPE").cloned().unwrap_or_default();
		let IsPart = Sys.join("partition").exists();
		if Fs.is_empty() || NOT_FILES.contains(&Fs.as_str()) {
			continue;
		}
		if Props.get("ID_PART_ENTRY_TYPE").is_some_and(|T| HIDDEN_PART_TYPES.contains(&T.to_ascii_lowercase().as_str())) {
			continue;
		}
		let Disk = if IsPart {
			std::fs::canonicalize(&Sys).ok().and_then(|P| P.parent().and_then(|D| D.file_name()).map(|N| N.to_string_lossy().into_owned())).unwrap_or_else(|| Dev.clone())
		} else {
			Dev.clone()
		};
		let Dsys = PathBuf::from("/sys/block").join(&Disk);
		let Dprops = if Disk != Dev { udev(&read(Dsys.join("dev"))) } else { Props.clone() };
		let Bus = Props.get("ID_BUS").or(Dprops.get("ID_BUS")).cloned().unwrap_or_default();
		let mut MountsHere = ByDev.get(&Majmin).cloned().unwrap_or_default();
		for M in BySource.get(&Dev).into_iter().flatten() {
			if !MountsHere.iter().any(|H| H.point == M.point) {
				MountsHere.push(M);
			}
		}
		let Mount = MountsHere.iter().map(|M| M.point.clone()).min_by_key(|P| P.as_os_str().len());
		let SystemOnly = !MountsHere.is_empty() && MountsHere.iter().all(|M| M.point != Path::new("/") && SYSTEM_MOUNTS.iter().any(|S| M.point == Path::new(S)));
		if SystemOnly {
			continue;
		}
		let Mount = if MountsHere.iter().any(|M| M.point == Path::new("/")) { Some(PathBuf::from("/")) } else { Mount };
		let Label = Props.get("ID_FS_LABEL_ENC").map(|L| unescape_udev(L)).or_else(|| Props.get("ID_FS_LABEL").cloned()).unwrap_or_default();
		Out.push(Volume {
			dev: Dev.clone(),
			disk: Disk.clone(),
			mount: Mount,
			fs: Fs,
			label: Label,
			uuid: Props.get("ID_FS_UUID").cloned().unwrap_or_default(),
			size: read(Sys.join("size")).parse::<u64>().unwrap_or(0) * 512,
			removable: read(Dsys.join("removable")) == "1" || Bus == "usb" || Dev.starts_with("mmcblk") || Dev.starts_with("sr"),
			rotational: read(Dsys.join("queue/rotational")) == "1",
			usb: Bus == "usb",
			model: Dprops.get("ID_MODEL").map(|M| M.replace('_', " ")).unwrap_or_default(),
			network: false,
			source: format!("/dev/{Dev}"),
		});
	}
	if !Out.iter().any(|V| V.mount.as_deref() == Some(Path::new("/"))) {
		let Root = Mounts.iter().rev().find(|M| M.point == Path::new("/"));
		Out.push(Volume {
			mount: Some(PathBuf::from("/")),
			fs: Root.map(|M| M.fstype.clone()).unwrap_or_default(),
			source: Root.map(|M| M.source.clone()).unwrap_or_default(),
			..Default::default()
		});
	}
	for M in &Mounts {
		if NETWORK_FS.contains(&M.fstype.as_str()) {
			Out.push(Volume { mount: Some(M.point.clone()), fs: M.fstype.clone(), network: true, source: M.source.clone(), ..Default::default() });
		}
	}
	Out.sort_by_key(|V| (V.mount.as_deref() != Some(Path::new("/")), V.network, V.removable, V.dev.clone(), V.source.clone()));
	Out

}

pub fn free_and_total(P: &Path) -> Option<(u64, u64)> {

	use std::os::unix::ffi::OsStrExt;
	let C = std::ffi::CString::new(P.as_os_str().as_bytes()).ok()?;
	let mut St: libc::statvfs = unsafe { std::mem::zeroed() };
	(unsafe { libc::statvfs(C.as_ptr(), &mut St) } == 0).then(|| (St.f_bavail as u64 * St.f_frsize as u64, St.f_blocks as u64 * St.f_frsize as u64))

}

fn letter_of(I: usize) -> char {
	(b'C' + (I.min(23) as u8)) as char
}

fn human(Bytes: u64) -> String {

	let Gb = Bytes as f64 / 1e9;
	if Gb >= 1000.0 { format!("{:.1} TB", Gb / 1000.0) } else if Gb >= 1.0 { format!("{Gb:.0} GB") } else { format!("{:.0} MB", Bytes as f64 / 1e6) }

}

fn network_mount_name(V: &Volume) -> Option<String> {

	let Name = V.mount.as_ref()?.file_name()?.to_string_lossy().into_owned();
	(!Name.is_empty()).then_some(Name)

}

fn network_label(V: &Volume, Volumes: &[Volume]) -> String {

	let Some(Name) = network_mount_name(V) else {
		return V.source.clone();
	};
	let Shared = Volumes.iter().filter(|O| O.network && network_mount_name(O).as_deref() == Some(Name.as_str())).count() > 1;
	if Shared && !V.source.is_empty() {
		format!("{Name} ({})", V.source)
	} else {
		Name
	}

}

pub fn drives() -> Vec<(Drive, Volume)> {

	let Volumes = scan();
	let Labels: Vec<String> = Volumes
		.iter()
		.map(|V| {
			if V.mount.as_deref() == Some(Path::new("/")) {
				String::new()
			} else if !V.label.is_empty() {
				V.label.clone()
			} else if V.network {
				network_label(V, &Volumes)
			} else if let Some(Name) = V.mount.as_ref().and_then(|M| M.file_name()) {
				Name.to_string_lossy().into_owned()
			} else if !V.model.is_empty() {
				format!("{} ({})", V.model, human(V.size))
			} else {
				human(V.size)
			}
		})
		.collect();
	Volumes
		.into_iter()
		.zip(Labels)
		.enumerate()
		.map(|(I, (V, Label))| {
			let Root = V.root();
			let (Free, Total) = match &V.mount {
				Some(M) => free_and_total(M).unwrap_or((0, V.size)),
				None => (0, V.size),
			};
			let Kind = if V.network {
				DriveKind::Network
			} else if V.dev.starts_with("sr") {
				DriveKind::Optical
			} else if V.removable {
				DriveKind::Removable
			} else {
				DriveKind::Fixed
			};
			let D = Drive { root: Root, letter: letter_of(I), label: Label, kind: Kind, total: Total, free: Free, fs: V.fs.clone(), external: V.usb, no_media: false };
			(D, V)
		})
		.collect()

}

pub fn mask() -> u32 {

	use std::hash::{Hash, Hasher};
	static LAST: parking_lot::Mutex<(u64, u32)> = parking_lot::Mutex::new((0, 0));
	let mut H = std::collections::hash_map::DefaultHasher::new();
	read("/proc/self/mountinfo").hash(&mut H);
	if let Ok(Rd) = std::fs::read_dir("/sys/class/block") {
		let mut Names: Vec<_> = Rd.flatten().map(|E| E.file_name()).collect();
		Names.sort();
		Names.hash(&mut H);
	}
	let Fingerprint = H.finish();
	let mut Last = LAST.lock();
	if Last.0 == Fingerprint && Last.1 != 0 {
		return Last.1;
	}
	let N = scan().len();
	let Letters: u32 = (0..N).fold(0, |M, I| M | (1 << (letter_of(I) as u32 - 'A' as u32)));
	let M = Letters | ((Fingerprint as u32) & 0xFC00_0000);
	*Last = (Fingerprint, M);
	M

}

fn volume_of_letter(Letter: char) -> Option<Volume> {
	drives().into_iter().find(|(D, _)| D.letter.eq_ignore_ascii_case(&Letter)).map(|(_, V)| V)
}

fn udisksctl(Args: &[&str]) -> anyhow::Result<String> {

	let Out = Command::new("udisksctl").args(Args).stdin(Stdio::null()).output().map_err(|E| anyhow::anyhow!("udisksctl: {E} (install udisks2)"))?;
	if Out.status.success() {
		Ok(String::from_utf8_lossy(&Out.stdout).into_owned())
	} else {
		anyhow::bail!("{}", String::from_utf8_lossy(&Out.stderr).trim())
	}

}

pub fn mount_for(path: &Path) -> anyhow::Result<Option<PathBuf>> {

	let Some(V) = scan().into_iter().find(|V| V.mount.is_none() && !V.network && path.starts_with(V.root())) else { return Ok(None) };
	let Said = udisksctl(&["mount", "-b", &V.source])?;
	let At = Said.trim().rsplit_once(" at ").map(|(_, P)| PathBuf::from(P.trim_end_matches('.')));
	Ok(Some(At.unwrap_or_else(|| V.root())))

}

pub fn eject(Letter: char) -> anyhow::Result<()> {

	let Some(V) = volume_of_letter(Letter) else { anyhow::bail!("no such drive") };
	if V.mount.as_deref() == Some(Path::new("/")) {
		anyhow::bail!("the system drive cannot be ejected");
	}
	if V.network {
		let Point = V.mount.clone().unwrap_or_default();
		let IsOk = Command::new("umount").arg(&Point).status().is_ok_and(|S| S.success())
			|| Command::new("fusermount3").arg("-u").arg(&Point).status().is_ok_and(|S| S.success());
		anyhow::ensure!(IsOk, "could not unmount {}", Point.display());
		return Ok(());
	}
	if V.mount.is_some() {
		udisksctl(&["unmount", "-b", &V.source])?;
	}
	if V.removable && !V.dev.starts_with("sr") {
		let Others: Vec<Volume> = scan().into_iter().filter(|O| O.disk == V.disk && O.mount.is_some()).collect();
		for O in Others {
			udisksctl(&["unmount", "-b", &O.source])?;
		}
		let _ = udisksctl(&["power-off", "-b", &format!("/dev/{}", V.disk)]);
	} else if V.dev.starts_with("sr") {
		let _ = Command::new("eject").arg(&V.source).status();
	}
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn mountinfo_lines_are_read_with_their_escapes() {

		let T = "36 35 8:1 / /mnt/my\\040disk rw,relatime shared:1 - ext4 /dev/sda1 rw\n40 1 0:50 / /net rw - nfs4 nas:/share rw\n";
		let M = parse_mountinfo(T);
		assert_eq!(M.len(), 2);
		assert_eq!(M[0].point, PathBuf::from("/mnt/my disk"));
		assert_eq!((M[0].majmin.as_str(), M[0].fstype.as_str(), M[0].source.as_str()), ("8:1", "ext4", "/dev/sda1"));
		assert_eq!((M[1].fstype.as_str(), M[1].source.as_str()), ("nfs4", "nas:/share"));

	}

	#[test]
	fn udev_labels_are_unescaped() {
		assert_eq!(unescape_udev("My\\x20Disk"), "My Disk");
	}

	#[test]
	fn a_broken_escape_before_a_non_ascii_letter_is_kept_as_it_is() {

		assert_eq!(unescape_udev(r"\x1é"), r"\x1é");
		assert_eq!(unescape_udev(r"My\x20é"), "My é");

	}

	#[test]
	fn network_mounts_show_their_folder_name_and_only_disambiguate_duplicates() {

		let Net = |Mount: Option<&str>, Source: &str| Volume {
			mount: Mount.map(PathBuf::from),
			network: true,
			source: Source.to_string(),
			..Default::default()
		};
		let Volumes = vec![
			Net(Some("/mnt/Anime"), "//10.10.10.10/Anime"),
			Net(Some("/mnt/Download"), "//10.10.10.10/Download"),
			Net(Some("/mnt/nas1/Media"), "//10.10.10.10/Media"),
			Net(Some("/mnt/nas2/Media"), "//10.10.10.20/Media"),
			Net(None, "//10.10.10.10/Fallback"),
		];
		assert_eq!(network_label(&Volumes[0], &Volumes), "Anime");
		assert_eq!(network_label(&Volumes[1], &Volumes), "Download");
		assert_eq!(network_label(&Volumes[2], &Volumes), "Media (//10.10.10.10/Media)");
		assert_eq!(network_label(&Volumes[3], &Volumes), "Media (//10.10.10.20/Media)");
		assert_eq!(network_label(&Volumes[4], &Volumes), "//10.10.10.10/Fallback");

	}

	#[test]
	fn this_machine_has_a_root_drive_first() {

		let D = drives();
		assert!(!D.is_empty());
		assert_eq!(D[0].0.root, PathBuf::from("/"));
		assert_eq!(D[0].0.letter, 'C');
		assert!(D[0].0.total > 0);

	}
}
