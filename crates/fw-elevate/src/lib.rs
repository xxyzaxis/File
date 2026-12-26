pub mod wire;

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
#[path = "../../fw-win/src/mft.rs"]
pub mod mft;

pub const HELPER_VERSION: u32 = 10;

pub fn is_remote_path(Path: &str) -> bool {

	let P = Path.trim_start_matches([' ', '"', '@']);
	let Slash = |C: Option<char>| matches!(C, Some('\\' | '/'));
	let mut C = P.chars();
	if Slash(C.next()) && Slash(C.next()) {
		return true;
	}
	if !P.starts_with('%') {
		return false;
	}
	let Name = P[1..].split('%').next().unwrap_or_default().to_ascii_lowercase();
	!matches!(Name.as_str(), "systemroot" | "windir" | "systemdrive" | "programfiles" | "programfiles(x86)" | "programw6432" | "programdata" | "public" | "allusersprofile" | "commonprogramfiles" | "commonprogramfiles(x86)")

}

pub const EXE_NAME: &str = "foldwick-elevated.exe";

pub const INSTALL_DIR_NAME: &str = "foldwick-helper";

pub const IDLE_EXIT_MS: u64 = 60_000;

pub mod exit {
	pub const OK: u32 = 0;
	pub const BAD_ARGS: u32 = 2;
	pub const NOT_ELEVATED: u32 = 3;
	pub const FAILED: u32 = 4;
}

pub fn task_name(Sid: &str) -> String {
	format!("foldwick helper {Sid}")
}

pub fn pipe_name(Sid: &str) -> String {
	format!(r"\\.\pipe\foldwick-elevated-{Sid}")
}

pub fn valid_sid(S: &str) -> bool {

	let mut Parts = S.split('-');
	Parts.next() == Some("S")
		&& S.len() <= 184
		&& S.split('-').count() >= 3
		&& Parts.all(|P| !P.is_empty() && P.len() <= 20 && P.bytes().all(|B| B.is_ascii_digit()))

}

fn xml_escape(S: &str) -> String {

	let mut O = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => O.push_str("&amp;"),
			'<' => O.push_str("&lt;"),
			'>' => O.push_str("&gt;"),
			'"' => O.push_str("&quot;"),
			'\'' => O.push_str("&apos;"),
			C => O.push(C),
		}
	}
	O

}

pub fn task_xml(Sid: &str, Exe: &str) -> String {
	format!(
		r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>foldwick: does the jobs that need administrator rights when the app asks for one (Settings, Advanced). Turning the switch off there removes this task.</Description>
  </RegistrationInfo>
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT1H</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>serve</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
		sid = xml_escape(Sid),
		exe = xml_escape(Exe),
	)
}

pub fn task_sddl(Sid: &str) -> String {
	format!("D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;GRGX;;;{Sid})")
}

pub fn pipe_sddl(Sid: &str) -> String {
	format!("D:P(A;;GA;;;SY)(A;;GA;;;{Sid})S:(ML;;NW;;;ME)")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcutDetails {
	pub target: String,
	pub args: String,
	pub working_dir: String,
	pub comment: String,
	pub show: i32,
	pub hotkey: u16,
	pub icon: String,
	pub icon_index: i32,
	pub run_as_admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutSave {
	pub path: String,
	pub details: ShortcutDetails,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
	Version,
	Mft(char),
	Shortcut(ShortcutSave),
	DeleteShared(Vec<String>),
	UsbStop(char),
	UsbResume(String),
}

pub const DELETE_SHARED_MAX: usize = 256;

pub const USB_ID_MAX: usize = 512;

pub fn valid_usb_id(S: &str) -> bool {
	(4..=USB_ID_MAX).contains(&S.len())
		&& S.bytes().all(|B| B.is_ascii_graphic())
		&& S[..4].eq_ignore_ascii_case("usb\\")
}

pub fn is_direct_child_of(Path: &std::path::Path, Dir: &std::path::Path) -> bool {

	if Path.components().any(|C| matches!(C, std::path::Component::ParentDir | std::path::Component::CurDir)) {
		return false;
	}
	let (P, D) = (norm_win_path(Path), norm_win_path(Dir));
	if D.is_empty() || P.len() <= D.len() + 1 || !P.starts_with(&D) || P.as_bytes()[D.len()] != b'\\' {
		return false;
	}
	!P[D.len() + 1..].contains('\\')

}

fn hex_encode(S: &str) -> String {

	let mut Out = String::with_capacity(S.len() * 2);
	for &B in S.as_bytes() {
		use std::fmt::Write;
		let _ = write!(Out, "{B:02x}");
	}
	Out

}

fn hex_decode(H: &str) -> Option<String> {

	if !H.len().is_multiple_of(2) {
		return None;
	}
	let mut Bytes = Vec::with_capacity(H.len() / 2);
	for Pair in H.as_bytes().chunks_exact(2) {
		let S = std::str::from_utf8(Pair).ok()?;
		let B = u8::from_str_radix(S, 16).ok()?;
		if B == 0 {
			return None;
		}
		Bytes.push(B);
	}
	String::from_utf8(Bytes).ok()

}

pub(crate) fn norm_win_path(P: &std::path::Path) -> String {

	let S = P.to_string_lossy().replace('/', "\\");
	let Stripped = S.strip_prefix(r"\\?\").unwrap_or(&S);
	Stripped.trim_end_matches('\\').to_ascii_lowercase()

}

pub fn is_allowed_shortcut_path(Path: &std::path::Path, AllowedRoots: &[std::path::PathBuf]) -> bool {

	if !Path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
		return false;
	}
	if Path.components().any(|C| matches!(C, std::path::Component::ParentDir)) {
		return false;
	}
	let P = norm_win_path(Path);
	AllowedRoots.iter().any(|Root| {
		let R = norm_win_path(Root);
		!R.is_empty() && P.len() > R.len() && P.starts_with(&R) && P.as_bytes()[R.len()] == b'\\'
	})

}

impl Request {
	pub fn parse(Line: &str) -> Option<Request> {

		let Line = Line.trim_end_matches(['\r', '\n']);
		if Line == "version" {
			return Some(Request::Version);
		}
		if let Some(Rest) = Line.strip_prefix("usbstop ") {
			let mut C = Rest.chars();
			return match (C.next(), C.next()) {
				(Some(L), None) if L.is_ascii_uppercase() => Some(Request::UsbStop(L)),
				_ => None,
			};
		}
		if let Some(Rest) = Line.strip_prefix("usbresume ") {
			return valid_usb_id(Rest).then(|| Request::UsbResume(Rest.to_string()));
		}
		if let Some(Rest) = Line.strip_prefix("deleteshared\t") {
			let Paths: Option<Vec<String>> = Rest.split('\t').map(hex_decode).collect();
			let Paths = Paths?;
			if Paths.is_empty() || Paths.len() > DELETE_SHARED_MAX || Paths.iter().any(|P| P.is_empty()) {
				return None;
			}
			return Some(Request::DeleteShared(Paths));
		}
		if let Some(Rest) = Line.strip_prefix("shortcut\t") {
			let Parts: Vec<&str> = Rest.split('\t').collect();
			if Parts.len() != 10 {
				return None;
			}
			let Path = hex_decode(Parts[0])?;
			if Path.is_empty() || !std::path::Path::new(&Path).extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
				return None;
			}
			let Details = ShortcutDetails {
				target: hex_decode(Parts[1])?,
				args: hex_decode(Parts[2])?,
				working_dir: hex_decode(Parts[3])?,
				comment: hex_decode(Parts[4])?,
				show: Parts[5].parse().ok()?,
				hotkey: Parts[6].parse().ok()?,
				icon: hex_decode(Parts[7])?,
				icon_index: Parts[8].parse().ok()?,
				run_as_admin: match Parts[9] {
					"1" => true,
					"0" => false,
					_ => return None,
				},
			};
			return Some(Request::Shortcut(ShortcutSave { path: Path, details: Details }));
		}
		let Letter = Line.strip_prefix("mft ")?;
		let mut C = Letter.chars();
		match (C.next(), C.next()) {
			(Some(L), None) if L.is_ascii_uppercase() => Some(Request::Mft(L)),
			_ => None,
		}

	}

	pub fn line(&self) -> String {
		match self {
			Request::Version => "version".to_string(),
			Request::Mft(L) => format!("mft {L}"),
			Request::UsbStop(L) => format!("usbstop {L}"),
			Request::UsbResume(Id) => format!("usbresume {Id}"),
			Request::DeleteShared(Paths) => format!("deleteshared\t{}", Paths.iter().map(|p| hex_encode(p)).collect::<Vec<_>>().join("\t")),
			Request::Shortcut(S) => format!(
				"shortcut\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
				hex_encode(&S.path),
				hex_encode(&S.details.target),
				hex_encode(&S.details.args),
				hex_encode(&S.details.working_dir),
				hex_encode(&S.details.comment),
				S.details.show,
				S.details.hotkey,
				hex_encode(&S.details.icon),
				S.details.icon_index,
				if S.details.run_as_admin { 1 } else { 0 },
			),
		}
	}
}

pub fn version_answer(Elevated: bool) -> String {
	format!("{HELPER_VERSION} {}", if Elevated { "elevated" } else { "limited" })
}

pub fn parse_version_answer(S: &str) -> Option<(u32, bool)> {

	let mut It = S.split_whitespace();
	let V = It.next()?.parse().ok()?;
	let E = match It.next()? {
		"elevated" => true,
		"limited" => false,
		_ => return None,
	};
	It.next().is_none().then_some((V, E))

}

#[cfg(windows)]
pub fn listable_folders(T: &mft::Table, Listable: &mut dyn FnMut(u32) -> bool) -> Vec<bool> {

	let N = T.entries.len();
	let mut Security = vec![0u32; N];
	for &(Record, Id) in &T.dir_security {
		if let Some(S) = Security.get_mut(Record as usize) {
			*S = Id;
		}
	}
	let mut Parent = vec![u32::MAX; N];
	for L in &T.links {
		if T.entries.get(L.record as usize).is_some_and(|E| E.dir()) && Parent[L.record as usize] == u32::MAX {
			Parent[L.record as usize] = L.parent;
		}
	}
	let mut Own: std::collections::HashMap<u32, bool> = std::collections::HashMap::new();
	let mut OwnOk = |Record: u32| -> bool {
		let Id = Security[Record as usize];
		Id != 0 && *Own.entry(Id).or_insert_with(|| Listable(Id))
	};
	let mut State = vec![0u8; N];
	let mut Chain = Vec::new();
	for Start in 0..N as u32 {
		if !T.entries[Start as usize].dir() || State[Start as usize] != 0 {
			continue;
		}
		Chain.clear();
		let mut At = Start;
		let Verdict = loop {
			if State[At as usize] != 0 {
				break State[At as usize] == 1;
			}
			if Chain.len() > 4096 || Chain.contains(&At) {
				break false;
			}
			Chain.push(At);
			if At == 5u32 {
				break true;
			}
			let P = Parent[At as usize];
			if P as usize >= N {
				break false;
			}
			At = P;
		};
		let mut IsOk = Verdict;
		for &D in Chain.iter().rev() {
			IsOk = IsOk && OwnOk(D);
			State[D as usize] = if IsOk { 1 } else { 2 };
		}
	}
	State.iter().map(|&S| S == 1).collect()

}

pub fn send_table<W: std::io::Write>(T: &mft::Table, Letter: char, Shown: &[bool], Out: W) -> std::io::Result<()> {

	let mut W = wire::Writer::new(Out);
	W.begin(Letter, u32::try_from(T.entries.len()).unwrap_or(u32::MAX))?;
	for L in &T.links {
		let Some(E) = T.entries.get(L.record as usize) else { continue };
		if !E.used() || L.record < 24u32 || E.attrs & 0x400u32 != 0 || !Shown.get(L.parent as usize).copied().unwrap_or(false) {
			continue;
		}
		let (Size, Alloc) = if E.dir() { (0, 0) } else { (E.size, E.alloc) };
		W.link(&wire::WireLink { record: L.record, parent: L.parent, dir: E.dir(), size: Size, alloc: Alloc, name: T.name(L) })?;
	}
	W.end()

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
	Install { sid: String },
	Uninstall { sid: String },
	Serve,
}

pub fn parse_args(Args: &[String]) -> Option<Command> {
	match Args {
		[C] if C == "serve" => Some(Command::Serve),
		[C, Flag, Sid] if Flag == "--user" && valid_sid(Sid) => match C.as_str() {
			"install" => Some(Command::Install { sid: Sid.clone() }),
			"uninstall" => Some(Command::Uninstall { sid: Sid.clone() }),
			_ => None,
		},
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	#[cfg(windows)]
	#[test]
	fn a_way_up_is_refused_in_a_verbatim_path_too() {

		let (Public, Menu) = (std::path::Path::new(r"C:\Users\Public\Desktop"), [std::path::PathBuf::from(r"C:\ProgramData\Menu")]);
		assert!(super::is_direct_child_of(std::path::Path::new(r"\\?\C:\Users\Public\Desktop\a.lnk"), Public));
		assert!(!super::is_direct_child_of(std::path::Path::new(r"\\?\C:\Users\Public\Desktop\.."), Public));
		assert!(!super::is_allowed_shortcut_path(std::path::Path::new(r"\\?\C:\ProgramData\Menu\..\a.lnk"), &Menu));

	}
	#[test]
	fn an_icon_on_another_computer_is_told_apart() {

		for P in [r"\\server\share\a.ico", "//server/share/a.ico", r"\\?\UNC\server\share\a.ico", r"%TEMP%\a.ico", r"@\\server\a.dll"] {
			assert!(is_remote_path(P), "{P}");
		}
		for P in ["", r"C:\Windows\a.ico", r"%SystemRoot%\System32\shell32.dll", r"%ProgramFiles(x86)%\App\a.exe", "a.ico"] {
			assert!(!is_remote_path(P), "{P}");
		}

	}

	use super::*;

	const SID: &str = "S-1-5-21-3623811015-3361044348-30300820-1013";

	#[test]
	fn usb_stop_and_resume_requests_roundtrip_and_reject_bad_inputs() {

		assert_eq!(Request::parse("usbstop E"), Some(Request::UsbStop('E')));
		assert_eq!(Request::parse("usbstop Z\r\n"), Some(Request::UsbStop('Z')));
		for L in 'A'..='Z' {
			let R = Request::UsbStop(L);
			assert_eq!(Request::parse(&R.line()), Some(R));
		}
		for Bad in [
			"usbstop", "usbstop ", "usbstop e", "usbstop 1", "usbstop E:", "usbstop EE", "usbstop  E", "usbstop E ",
			"usbstop\tE", "USBSTOP E", "usbstop E\0", "usbstop E\nusbstop D", " usbstop E", "usbstop Ç",
		] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}
		let Id = r"USB\VID_1234&PID_5678\SERIAL123";
		let R = Request::UsbResume(Id.to_string());
		assert_eq!(R.line(), format!("usbresume {Id}"));
		assert_eq!(Request::parse(&R.line()), Some(R.clone()));
		let Lower = r"usb\vid_1234\1";
		assert_eq!(Request::parse(&format!("usbresume {Lower}")), Some(Request::UsbResume(Lower.to_string())));
		let Long = format!(r"USB\{}\", "A".repeat(USB_ID_MAX));
		assert_eq!(Request::parse(&format!("usbresume {Long}")), None, "too long");
		for Bad in [
			"usbresume",
			"usbresume ",
			r"usbresume PCI\VEN_1234\1",
			r"usbresume USBX\VID_1",
			r"usbresume USB",
			r"usbresume USB\VID 1",
			"usbresume USB\\VID\t1",
			r"usbresume USB\VID\1 ",
			"usbresume USB\\VID\\1\nversion",
			"usbresume USB\\VID\\Ç",
			"USBRESUME USB\\VID\\1",
			" usbresume USB\\VID\\1",
		] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	fn the_helper_version_was_raised_for_the_usb_requests() {
		assert_eq!(HELPER_VERSION, 10);
	}

	#[test]
	fn only_a_real_sid_goes_into_the_task_and_the_pipe() {

		assert!(valid_sid(SID));
		assert!(valid_sid("S-1-5-18"));
		for Bad in ["", "S-1", "S-1-5-21-x", "S-1-5-21-1)(A;;FA;;;WD", "S-1-5--1", "s-1-5-18", "S-1-5-18 ", r"S-1-5-18\..\x"] {
			assert!(!valid_sid(Bad), "{Bad:?}");
		}

	}

	#[test]
	fn the_task_runs_the_program_files_copy_with_serve_for_that_user_only() {

		let X = task_xml(SID, r"C:\Program Files\foldwick-helper\foldwick-elevated.exe");
		assert!(X.contains(&format!("<UserId>{SID}</UserId>")));
		assert!(X.contains("<RunLevel>HighestAvailable</RunLevel>"));
		assert!(X.contains(r"<Command>C:\Program Files\foldwick-helper\foldwick-elevated.exe</Command>"));
		assert!(X.contains("<Arguments>serve</Arguments>"));
		assert!(!X.contains("<Triggers>"), "only started by the app");
		assert!(task_xml(SID, r#"C:\a"<b>&c"#).contains(r"C:\a&quot;&lt;b&gt;&amp;c"));

	}

	#[test]
	fn the_user_may_run_the_task_and_open_the_pipe_but_not_change_the_task() {

		let T = task_sddl(SID);
		assert!(T.starts_with("D:P"), "protected: no inherited rules");
		assert!(T.contains(&format!("(A;;GRGX;;;{SID})")));
		assert!(!T.contains(&format!("(A;;FA;;;{SID})")));
		let P = pipe_sddl(SID);
		assert!(P.contains(&format!("(A;;GA;;;{SID})")) && P.contains("(A;;GA;;;SY)"));
		assert!(!P.contains(";;;WD)") && !P.contains(";;;AU)"), "nobody else");

	}

	#[test]
	fn a_request_is_taken_only_when_known_exactly() {

		assert_eq!(Request::parse("version"), Some(Request::Version));
		assert_eq!(Request::parse("version\r\n"), Some(Request::Version));
		for Bad in ["", "Version", "version x", " version", "run cmd.exe", "version\0"] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}
		assert_eq!(Request::parse(&Request::Version.line()), Some(Request::Version));

	}

	#[test]
	fn the_file_table_request_takes_one_capital_drive_letter_and_nothing_else() {

		assert_eq!(Request::parse("mft C"), Some(Request::Mft('C')));
		assert_eq!(Request::parse("mft Z\r\n"), Some(Request::Mft('Z')));
		for L in 'A'..='Z' {
			let R = Request::Mft(L);
			assert_eq!(Request::parse(&R.line()), Some(R));
		}
		for Bad in [
			"mft", "mft ", "mft c", "mft 1", "mft C:", r"mft C:\", "mft CD", "mft  C", "mft C ", " mft C", "mft\tC", "MFT C", "mft C\0",
			"mft C\nmft D", "mft C\r\nversion", r"mft \\.\C:", "mft ..", r"mft C\..\x", "mft C;calc", "mft C && calc", "mft Ç", "mft Ｃ",
			"mft \u{202e}C", "mft *", "mft %", "mft C\u{301}",
		] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}

	}

	#[cfg(windows)]
	fn small_table() -> crate::mft::Table {

		use crate::mft::tests::{file_name_attr, make_record, non_resident_data, resident, std_info};
		use crate::mft::{Table, fixup, parse_record};
		let Rec = |Number: u64, Flags: u16, Base: u64, Attrs: &[(u32, Vec<u8>)]| {
			let mut R = make_record(Flags, Base, Attrs);
			assert!(fixup(&mut R, 512));
			parse_record(&R, Number)
		};
		let mut T = Table::default();
		let mut Add = |R: Option<crate::mft::Record>| {
			if let Some(R) = R {
				T.add(R)
			}
		};
		Add(Rec(5, 3, 0, &[(0x10, std_info(0, 0, 0x10)), (0x30, file_name_attr(5, ".", 1))]));
		Add(Rec(0, 1, 0, &[(0x10, std_info(0, 0, 0x6)), (0x30, file_name_attr(5, "$MFT", 3)), (0x80, non_resident_data(1 << 20, 0, &[]))]));
		Add(Rec(30, 3, 0, &[(0x10, std_info(0, 0, 0x10)), (0x30, file_name_attr(5, "Docs", 1))]));
		Add(Rec(31, 1, 0, &[(0x10, std_info(0, 0, 0x20)), (0x30, file_name_attr(30, "a.txt", 1)), (0x80, resident(&[1u8; 300], 0))]));
		Add(Rec(
			32,
			1,
			0,
			&[
				(0x10, std_info(0, 0, 0x20)),
				(0x30, file_name_attr(30, "b.bin", 1)),
				(0x30, file_name_attr(30, "b-link.bin", 1)),
				(0x80, non_resident_data(5_000_000_000, 0, &[])),
			],
		));
		Add(Rec(33, 3, 0, &[(0x10, std_info(0, 0, 0x410)), (0x30, file_name_attr(5, "Link", 1))]));
		Add(Rec(34, 0, 0, &[(0x10, std_info(0, 0, 0x20)), (0x30, file_name_attr(5, "gone.txt", 1))]));
		T

	}

	#[cfg(windows)]
	#[test]
	fn a_folder_the_caller_cannot_list_keeps_its_name_and_sends_nothing_below_it() {

		let mut T = small_table();
		T.dir_security = vec![(5, 100), (30, 200)];
		let mut Asked = Vec::new();
		let Shown = listable_folders(&T, &mut |Id| {
			Asked.push(Id);
			Id == 100
		});
		assert!(Shown[5] && !Shown[30]);
		assert_eq!(Asked.iter().filter(|&&i| i == 100).count(), 1, "each descriptor is checked once");
		let mut Bytes = Vec::new();
		send_table(&T, 'D', &Shown, &mut Bytes).unwrap();
		let mut Names = Vec::new();
		wire::read_stream(&mut &Bytes[..], |K| Names.push(K.name.to_string()), |_| {}).unwrap();
		assert!(Names.contains(&"Docs".to_string()), "the folder's own name is in its listable parent");
		assert!(!Names.contains(&"a.txt".to_string()), "nothing inside it goes out");
		T.dir_security = vec![(5, 100)];
		let Shown = listable_folders(&T, &mut |Id| Id == 100);
		assert!(Shown[5] && !Shown[30]);
		T.dir_security = vec![];
		assert!(listable_folders(&T, &mut |_| true).iter().all(|s| !s));

	}

	#[test]
	fn the_table_goes_out_as_the_names_disk_usage_counts() {

		let T = small_table();
		let mut Bytes = Vec::new();
		send_table(&T, 'D', &vec![true; T.entries.len()], &mut Bytes).unwrap();
		let mut Got = Vec::new();
		let (V, N) = wire::read_stream(&mut &Bytes[..], |K| Got.push((K.record, K.parent, K.dir, K.size, K.name.to_string())), |_| {}).unwrap();
		assert_eq!((V, N), ('D', 4));
		Got.sort();
		assert_eq!(
			Got,
			[
				(30, 5, true, 0, "Docs".to_string()),
				(31, 30, false, 300, "a.txt".to_string()),
				(32, 30, false, 5_000_000_000, "b-link.bin".to_string()),
				(32, 30, false, 5_000_000_000, "b.bin".to_string()),
			]
		);

	}

	#[test]
	fn the_version_answer_says_whether_the_rights_are_there() {

		assert_eq!(parse_version_answer(&version_answer(true)), Some((HELPER_VERSION, true)));
		assert_eq!(parse_version_answer(&version_answer(false)), Some((HELPER_VERSION, false)));
		for Bad in ["", "1", "x elevated", "1 maybe", "1 elevated extra"] {
			assert_eq!(parse_version_answer(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	fn the_command_line_is_one_of_three_shapes() {

		let S = |V: &[&str]| V.iter().map(|X| X.to_string()).collect::<Vec<_>>();
		assert_eq!(parse_args(&S(&["serve"])), Some(Command::Serve));
		assert_eq!(parse_args(&S(&["install", "--user", SID])), Some(Command::Install { sid: SID.into() }));
		assert_eq!(parse_args(&S(&["uninstall", "--user", SID])), Some(Command::Uninstall { sid: SID.into() }));
		for Bad in [&["install"][..], &["install", "--user", "S-1-5-21-x"], &["serve", "x"], &["run", "--user", SID], &[]] {
			assert_eq!(parse_args(&S(Bad)), None, "{Bad:?}");
		}

	}

	#[test]
	fn delete_shared_request_roundtrips_and_rejects_bad_inputs() {

		let Req = Request::DeleteShared(vec![r"C:\Users\Public\Desktop\Steam.lnk".into(), r"C:\Users\Public\Desktop\Tools".into()]);
		assert_eq!(Request::parse(&Req.line()), Some(Req));
		for Bad in ["deleteshared", "deleteshared\t", "deleteshared\t00", "deleteshared\tzz", "deleteshared\t41\t"] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}
		let Many = Request::DeleteShared(vec!["a".into(); DELETE_SHARED_MAX + 1]);
		assert_eq!(Request::parse(&Many.line()), None, "not more than the limit");

	}

	#[test]
	fn only_items_directly_in_the_folder_may_be_deleted() {

		let D = std::path::Path::new(r"C:\Users\Public\Desktop");
		assert!(is_direct_child_of(std::path::Path::new(r"C:\Users\Public\Desktop\Steam.lnk"), D));
		assert!(is_direct_child_of(std::path::Path::new(r"\\?\c:\users\public\desktop\Tools"), D));
		assert!(!is_direct_child_of(D, D));
		assert!(!is_direct_child_of(std::path::Path::new(r"C:\Users\Public\Desktop\Tools\a.lnk"), D));
		assert!(!is_direct_child_of(std::path::Path::new(r"C:\Users\Public\Desktop2\a.lnk"), D));
		assert!(!is_direct_child_of(std::path::Path::new(r"C:\Users\Public\Desktop\..\Documents"), D));
		assert!(!is_direct_child_of(std::path::Path::new(r"C:\Windows\a.dll"), D));

	}

	#[test]
	fn shortcut_request_roundtrips_and_rejects_bad_inputs() {

		let Req = Request::Shortcut(ShortcutSave {
			path: r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\App.lnk".into(),
			details: ShortcutDetails {
				target: r"C:\App\app.exe".into(),
				args: "--flag \"a\tb\"\nline2".into(),
				working_dir: r"C:\App".into(),
				comment: "Türkçe İ açıklama".into(),
				show: 3,
				hotkey: 0x064b,
				icon: r"C:\Windows\System32\shell32.dll".into(),
				icon_index: -2,
				run_as_admin: true,
			},
		});
		assert_eq!(Request::parse(&Req.line()), Some(Req));
		for Bad in [
			"shortcut",
			"shortcut\t",
			"shortcut\t00\t\t\t\t\t1\t0\t\t0\t1",
			"shortcut\t412e747874\t\t\t\t\t1\t0\t\t0\t1",
			"shortcut\t412e6c6e6b\t\t\t\t\t1\t0\t\t0\t2",
			"shortcut\tzz\t\t\t\t\t1\t0\t\t0\t0",
		] {
			assert_eq!(Request::parse(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	fn allowed_shortcut_path_checks_common_roots_strictly() {

		let Roots = vec![
			std::path::PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Start Menu"),
			std::path::PathBuf::from(r"C:\Users\Public\Desktop"),
		];
		assert!(is_allowed_shortcut_path(
			std::path::Path::new(r"\\?\C:\programdata\microsoft\windows\start menu\Programs\App.LNK"),
			&Roots
		));
		assert!(is_allowed_shortcut_path(std::path::Path::new(r"C:\Users\Public\Desktop\App.lnk"), &Roots));
		assert!(!is_allowed_shortcut_path(std::path::Path::new(r"C:\Users\Public\Desktop\App.txt"), &Roots));
		assert!(!is_allowed_shortcut_path(
			std::path::Path::new(r"C:\ProgramData\Microsoft\Windows\Start MenuEvil\App.lnk"),
			&Roots
		));
		assert!(!is_allowed_shortcut_path(
			std::path::Path::new(r"C:\ProgramData\Microsoft\Windows\Start Menu\..\App.lnk"),
			&Roots
		));
		assert!(!is_allowed_shortcut_path(std::path::Path::new(r"C:\Users\Public\Desktop"), &Roots));

	}
}
