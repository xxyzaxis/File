use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const POLY: u64 = 0x92C6_4265_D321_39A4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolyBits {
	AsWritten,
	Reversed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrcParams {
	pub poly: PolyBits,
	pub init: u64,
	pub xor_out: u64,
	pub reflect_in: bool,
	pub reflect_out: bool,
}

pub const SETTLED: CrcParams = CrcParams { poly: PolyBits::Reversed, init: u64::MAX, xor_out: 0, reflect_in: true, reflect_out: true };

pub fn crc64(p: &CrcParams, Data: &[u8]) -> u64 {

	let Poly = match p.poly {
		PolyBits::AsWritten => POLY,
		PolyBits::Reversed => POLY.reverse_bits(),
	};
	let mut c = p.init;
	for &B in Data {
		let B = if p.reflect_in { B.reverse_bits() } else { B };
		c ^= (B as u64) << 56;
		for _ in 0..8 {
			c = if c & (1 << 63) != 0 { (c << 1) ^ Poly } else { c << 1 };
		}
	}
	if p.reflect_out {
		c = c.reverse_bits();
	}
	c ^ p.xor_out

}

fn table() -> &'static [u64; 256] {

	static T: OnceLock<[u64; 256]> = OnceLock::new();
	T.get_or_init(|| {
		let mut t = [0u64; 256];
		for (I, Slot) in t.iter_mut().enumerate() {
			let mut c = I as u64;
			for _ in 0..8 {
				c = if c & 1 != 0 { (c >> 1) ^ POLY } else { c >> 1 };
			}
			*Slot = c;
		}
		t
	})

}

fn upper_units(S: &str) -> Vec<u16> {

	let mut Out = Vec::with_capacity(S.len());
	let mut Buf = [0u16; 2];
	for c in S.chars() {
		let mut Up = c.to_uppercase();
		let U = match (Up.next(), Up.next()) {
			(Some(U), None) => U,
			_ => c,
		};
		Out.extend_from_slice(U.encode_utf16(&mut Buf));
	}
	Out

}

pub fn app_id(Identity: &str) -> u64 {

	let t = table();
	let mut c = u64::MAX;
	for U in upper_units(Identity) {
		for B in U.to_le_bytes() {
			c = t[((c ^ B as u64) & 0xFF) as usize] ^ (c >> 8);
		}
	}
	c

}

pub fn file_stem(Id: u64) -> String {
	format!("{Id:x}")
}

pub fn file_in(Dir: &Path, Id: u64, Extension: &str) -> PathBuf {
	Dir.join(format!("{}.{Extension}", file_stem(Id)))
}

pub fn recent_root() -> Option<PathBuf> {
	std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent"))
}

pub const AUTOMATIC_EXT: &str = "automaticDestinations-ms";
pub const CUSTOM_EXT: &str = "customDestinations-ms";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
	Aumid,
	KnownFolderPath,
	ExpandedPath,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
	pub form: Form,
	pub text: String,
	pub id: u64,
}

pub fn known_folders_now() -> Vec<(String, PathBuf)> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{
		FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon,
		FOLDERID_ProgramFilesCommonX86, FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86, FOLDERID_RoamingAppData, FOLDERID_System,
		FOLDERID_SystemX86, FOLDERID_Windows, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
	};
	let Ids = [
		FOLDERID_ProgramFilesX64,
		FOLDERID_ProgramFilesX86,
		FOLDERID_ProgramFiles,
		FOLDERID_ProgramFilesCommonX86,
		FOLDERID_ProgramFilesCommon,
		FOLDERID_System,
		FOLDERID_SystemX86,
		FOLDERID_Windows,
		FOLDERID_LocalAppData,
		FOLDERID_RoamingAppData,
		FOLDERID_ProgramData,
		FOLDERID_Profile,
	];
	let mut Out: Vec<(String, PathBuf)> = Vec::new();
	for Id in Ids {
		let Ok(p) = (unsafe { SHGetKnownFolderPath(&Id, KF_FLAG_DEFAULT, None) }) else { continue };
		let S = unsafe { p.to_string().ok() };
		unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
		if let Some(S) = S {
			let Guid = format!("{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", Id.data1, Id.data2, Id.data3, Id.data4[0], Id.data4[1], Id.data4[2], Id.data4[3], Id.data4[4], Id.data4[5], Id.data4[6], Id.data4[7]);
			if !Out.iter().any(|(G, _)| *G == Guid) {
				Out.push((Guid, PathBuf::from(S)));
			}
		}
	}
	Out

}

fn strip_prefix_ignore_case<'a>(path: &'a str, Prefix: &str) -> Option<&'a str> {

	let mut Chars = path.char_indices();
	let mut End = 0;
	for Pc in Prefix.chars() {
		let (I, c) = Chars.next()?;
		if !c.to_lowercase().eq(Pc.to_lowercase()) {
			return None;
		}
		End = I + c.len_utf8();
	}
	Some(&path[End..])

}

pub fn known_folder_form(path: &str, Folders: &[(String, PathBuf)]) -> Option<String> {

	let mut Best: Option<(usize, &str, &str)> = None;
	for (Guid, Dir) in Folders {
		let Dir = Dir.to_string_lossy();
		let Dir = Dir.trim_end_matches('\\');
		if Dir.is_empty() {
			continue;
		}
		let Some(Rest) = strip_prefix_ignore_case(path, Dir) else { continue };
		if !(Rest.is_empty() || Rest.starts_with('\\')) {
			continue;
		}
		let Covered = path.len() - Rest.len();
		if Best.is_none_or(|(N, _, _)| Covered > N) {
			Best = Some((Covered, Guid, Rest));
		}
	}
	let (_, Guid, Rest) = Best?;
	Some(format!("{Guid}{Rest}"))

}

pub fn candidates(Aumid: Option<&str>, Exe: Option<&Path>, Folders: &[(String, PathBuf)]) -> Vec<Candidate> {

	let mut Out: Vec<Candidate> = Vec::new();
	let mut Add = |Form: Form, Text: String| {
		if Text.is_empty() {
			return;
		}
		let Id = app_id(&Text);
		if !Out.iter().any(|c| c.id == Id) {
			Out.push(Candidate { form: Form, text: Text, id: Id });
		}
	};
	if let Some(a) = Aumid.map(str::trim).filter(|a| !a.is_empty()) {
		Add(Form::Aumid, a.to_string());
	}
	if let Some(E) = Exe {
		let S = E.to_string_lossy().into_owned();
		if let Some(K) = known_folder_form(&S, Folders) {
			Add(Form::KnownFolderPath, K);
		}
		Add(Form::ExpandedPath, S);
	}
	Out

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextForm {
	UpperUtf16,
	AsWrittenUtf16,
	LowerUtf16,
	UpperUtf16Nul,
	UpperUtf8,
}

impl TextForm {
	pub const ALL: [TextForm; 5] = [TextForm::UpperUtf16, TextForm::AsWrittenUtf16, TextForm::LowerUtf16, TextForm::UpperUtf16Nul, TextForm::UpperUtf8];

	pub fn bytes(self, S: &str) -> Vec<u8> {

		let Utf16 = |Units: Vec<u16>| Units.into_iter().flat_map(|U| U.to_le_bytes()).collect::<Vec<u8>>();
		match self {
			TextForm::UpperUtf16 => Utf16(upper_units(S)),
			TextForm::AsWrittenUtf16 => Utf16(S.encode_utf16().collect()),
			TextForm::LowerUtf16 => Utf16(S.to_lowercase().encode_utf16().collect()),
			TextForm::UpperUtf16Nul => {
				let mut U = upper_units(S);
				U.push(0);
				Utf16(U)
			}
			TextForm::UpperUtf8 => S.to_uppercase().into_bytes(),
		}

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SweepRow {
	pub params: CrcParams,
	pub text: TextForm,
	pub in_first: usize,
	pub in_second: usize,
}

pub fn sweep(Identities: &[String], First: &HashSet<String>, Second: &HashSet<String>) -> Vec<SweepRow> {

	let mut Rows = Vec::new();
	for Poly in [PolyBits::AsWritten, PolyBits::Reversed] {
		for Init in [0, u64::MAX] {
			for XorOut in [0, u64::MAX] {
				for ReflectIn in [false, true] {
					for ReflectOut in [false, true] {
						let Params = CrcParams { poly: Poly, init: Init, xor_out: XorOut, reflect_in: ReflectIn, reflect_out: ReflectOut };
						for Text in TextForm::ALL {
							let (mut a, mut B) = (0, 0);
							for Id in Identities {
								let v = crc64(&Params, &Text.bytes(Id));
								let Plain = format!("{v:x}");
								let Padded = format!("{v:016x}");
								if First.contains(&Plain) || First.contains(&Padded) {
									a += 1;
								}
								if Second.contains(&Plain) || Second.contains(&Padded) {
									B += 1;
								}
							}
							Rows.push(SweepRow { params: Params, text: Text, in_first: a, in_second: B });
						}
					}
				}
			}
		}
	}
	Rows.sort_by_key(|R| std::cmp::Reverse(R.in_first + R.in_second));
	Rows

}

pub fn stems_in(Dir: &Path, Extension: &str) -> HashSet<String> {

	let Suffix = format!(".{}", Extension.to_lowercase());
	let mut Out = HashSet::new();
	if let Ok(Rd) = std::fs::read_dir(Dir) {
		for E in Rd.flatten() {
			let Name = E.file_name().to_string_lossy().to_lowercase();
			if let Some(Stem) = Name.strip_suffix(&Suffix) {
				Out.insert(Stem.to_string());
			}
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_settled_parameters_give_the_published_ids() {

		assert_eq!(file_stem(app_id("Microsoft.Windows.Explorer")), "f01b4d95cf55d32a");
		assert_eq!(file_stem(app_id(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe")), "9b9cdc69c1c24e2b");
		assert_eq!(app_id("microsoft.windows.explorer"), app_id("MICROSOFT.WINDOWS.EXPLORER"));

	}

	#[test]
	fn the_fast_table_version_is_the_generic_one() {
		for S in ["", "A", "Microsoft.Windows.Explorer", r"{6D809377-6AF0-444B-8957-A3773F02200E}\Some App\app.exe", "Türkçe Uygulama"] {
			let Bytes = TextForm::UpperUtf16.bytes(S);
			assert_eq!(app_id(S), crc64(&SETTLED, &Bytes), "{S:?}");
		}
	}

	#[test]
	fn a_leading_zero_is_dropped_from_the_file_name() {

		assert_eq!(file_stem(0x0123_4567_89AB_CDEF), "123456789abcdef");
		assert_eq!(file_stem(0xF01B_4D95_CF55_D32A), "f01b4d95cf55d32a");
		assert_eq!(file_in(Path::new("d"), 0xAB, AUTOMATIC_EXT), Path::new("d").join("ab.automaticDestinations-ms"));

	}

	fn folders() -> Vec<(String, PathBuf)> {
		vec![
			("{6D809377-6AF0-444B-8957-A3773F02200E}".into(), PathBuf::from(r"C:\Program Files")),
			("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}".into(), PathBuf::from(r"C:\Program Files (x86)")),
			("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}".into(), PathBuf::from(r"C:\WINDOWS\system32")),
			("{F38BF404-1D43-42F2-9305-67DE0B28FC23}".into(), PathBuf::from(r"C:\WINDOWS")),
		]
	}

	#[test]
	fn a_path_takes_its_longest_known_folder_at_a_component_boundary_ignoring_case() {

		let F = folders();
		assert_eq!(known_folder_form(r"C:\Windows\System32\notepad.exe", &F).as_deref(), Some(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"));
		assert_eq!(known_folder_form(r"c:\program files (x86)\A\a.exe", &F).as_deref(), Some(r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\A\a.exe"));
		assert_eq!(known_folder_form(r"C:\Windows\explorer.exe", &F).as_deref(), Some(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\explorer.exe"));
		assert_eq!(known_folder_form(r"C:\Program Files2\a.exe", &F), None);
		assert_eq!(known_folder_form(r"D:\tools\a.exe", &F), None);

	}

	#[test]
	fn a_profile_name_with_a_dotted_capital_i_keeps_its_backslash_and_its_spelling() {

		let Guid = "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}";
		let F = vec![(Guid.to_string(), PathBuf::from("C:\\Users\\\u{130}brahim\\AppData\\Local"))];
		let p = "C:\\Users\\\u{130}brahim\\AppData\\Local\\Programs\\app\\app.exe";
		assert_eq!(known_folder_form(p, &F).as_deref(), Some(format!("{Guid}\\Programs\\app\\app.exe").as_str()));
		let F2 = vec![(Guid.to_string(), PathBuf::from("C:\\Users\\Ib\u{131}\\AppData\\Local"))];
		assert_eq!(known_folder_form("c:\\users\\ib\u{131}\\appdata\\local\\P\\a.exe", &F2).as_deref(), Some(format!("{Guid}\\P\\a.exe").as_str()));
		assert_eq!(known_folder_form("C:\\Users\\ibrahim\\AppData\\Local\\a.exe", &F), None);
		let Root = vec![("{G}".to_string(), PathBuf::from("D:\\Apps\\"))];
		assert_eq!(known_folder_form("d:\\apps", &Root).as_deref(), Some("{G}"));
		assert_eq!(known_folder_form("d:\\apps\\x\\y.exe", &Root).as_deref(), Some("{G}\\x\\y.exe"));

	}

	#[test]
	fn candidates_are_the_aumid_then_the_known_folder_form_then_the_path_without_repeats() {

		let F = folders();
		let c = candidates(Some("Vendor.App"), Some(Path::new(r"C:\Program Files\V\a.exe")), &F);
		assert_eq!(c.iter().map(|c| c.form).collect::<Vec<_>>(), vec![Form::Aumid, Form::KnownFolderPath, Form::ExpandedPath]);
		assert_eq!(c[1].text, r"{6D809377-6AF0-444B-8957-A3773F02200E}\V\a.exe");
		let c = candidates(None, Some(Path::new(r"D:\x\a.exe")), &F);
		assert_eq!(c.len(), 1);
		assert_eq!(c[0].form, Form::ExpandedPath);
		let c = candidates(Some("vendor.app"), None, &F);
		assert_eq!(c.len(), 1);
		assert!(candidates(Some("  "), None, &F).is_empty());

	}

	#[test]
	fn the_sweep_finds_the_settled_parameters_among_all_the_others() {

		let Ids: Vec<String> = ["Microsoft.Windows.Explorer", "Chrome", "MSEdge", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"].iter().map(|S| S.to_string()).collect();
		let mut First = HashSet::new();
		for I in &Ids {
			First.insert(file_stem(app_id(I)));
		}
		let Rows = sweep(&Ids, &First, &HashSet::new());
		assert_eq!(Rows.len(), 2 * 2 * 2 * 2 * 2 * TextForm::ALL.len());
		let Best = Rows[0];
		assert_eq!((Best.params, Best.text, Best.in_first), (SETTLED, TextForm::UpperUtf16, Ids.len()));
		assert!(Rows.iter().skip(1).all(|r| r.in_first < Ids.len()));
		assert!(Rows[1].in_first <= 2, "the runner-up got {}", Rows[1].in_first);

	}

	#[test]
	fn stems_are_read_from_a_folder_by_extension() {

		let Dir = std::env::temp_dir().join(format!("fw-jl-stems-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("ABC123.automaticDestinations-ms"), b"x").unwrap();
		std::fs::write(Dir.join("def.customDestinations-ms"), b"x").unwrap();
		std::fs::write(Dir.join("noext"), b"x").unwrap();
		let a = stems_in(&Dir, AUTOMATIC_EXT);
		assert_eq!(a.len(), 1);
		assert!(a.contains("abc123"));
		assert_eq!(stems_in(&Dir, CUSTOM_EXT).len(), 1);
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(stems_in(&Dir, CUSTOM_EXT).is_empty(), "a missing folder has no stems");

	}
}
