use std::path::Path;

use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	Win95,
	Win98,
	WinXpSp2,
	WinXpSp3,
	Vista,
	VistaSp1,
	VistaSp2,
	Win7,
	Win8,
}

impl Mode {
	pub const ALL: [Mode; 9] = [Mode::Win95, Mode::Win98, Mode::WinXpSp2, Mode::WinXpSp3, Mode::Vista, Mode::VistaSp1, Mode::VistaSp2, Mode::Win7, Mode::Win8];

	pub fn layer(self) -> &'static str {
		match self {
			Mode::Win95 => "WIN95",
			Mode::Win98 => "WIN98",
			Mode::WinXpSp2 => "WINXPSP2",
			Mode::WinXpSp3 => "WINXPSP3",
			Mode::Vista => "VISTARTM",
			Mode::VistaSp1 => "VISTASP1",
			Mode::VistaSp2 => "VISTASP2",
			Mode::Win7 => "WIN7RTM",
			Mode::Win8 => "WIN8RTM",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Mode::Win95 => "Windows 95",
			Mode::Win98 => "Windows 98 / Windows ME",
			Mode::WinXpSp2 => "Windows XP (Service Pack 2)",
			Mode::WinXpSp3 => "Windows XP (Service Pack 3)",
			Mode::Vista => "Windows Vista",
			Mode::VistaSp1 => "Windows Vista (Service Pack 1)",
			Mode::VistaSp2 => "Windows Vista (Service Pack 2)",
			Mode::Win7 => "Windows 7",
			Mode::Win8 => "Windows 8",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
	C256,
	C16Bit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dpi {
	Application,
	System,
	SystemEnhanced,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Compat {
	pub mode: Option<Mode>,
	pub color: Option<Color>,
	pub res_640: bool,
	pub disable_fso: bool,
	pub run_as_admin: bool,
	pub register_restart: bool,
	pub legacy_icc: bool,
	pub dpi: Option<Dpi>,
	pub other: Vec<String>,
}

pub fn parse(Data: &str) -> Compat {

	let mut C = Compat::default();
	let (mut Gdi, mut Unaware, mut Aware) = (false, false, false);
	for Tok in Data.split_whitespace() {
		if matches!(Tok, "~" | "#" | "$") {
			continue;
		}
		let Up = Tok.to_ascii_uppercase();
		if let Some(M) = Mode::ALL.iter().find(|M| M.layer() == Up) {
			C.mode = Some(*M);
			continue;
		}
		match Up.as_str() {
			"256COLOR" => C.color = Some(Color::C256),
			"16BITCOLOR" => C.color = Some(Color::C16Bit),
			"640X480" => C.res_640 = true,
			"DISABLEDXMAXIMIZEDWINDOWEDMODE" => C.disable_fso = true,
			"RUNASADMIN" => C.run_as_admin = true,
			"REGISTERAPPRESTART" => C.register_restart = true,
			"TRANSFORMLEGACYCOLORMANAGED" => C.legacy_icc = true,
			"HIGHDPIAWARE" => Aware = true,
			"DPIUNAWARE" => Unaware = true,
			"GDIDPISCALING" => Gdi = true,
			_ => C.other.push(Tok.to_string()),
		}
	}
	C.dpi = if Aware {
		Some(Dpi::Application)
	} else if Unaware && Gdi {
		Some(Dpi::SystemEnhanced)
	} else if Unaware {
		Some(Dpi::System)
	} else {
		None
	};
	if Gdi && !Unaware {
		C.other.push("GDIDPISCALING".to_string());
	}
	C

}

pub fn format(C: &Compat) -> String {

	let mut V: Vec<&str> = Vec::new();
	if let Some(M) = C.mode {
		V.push(M.layer());
	}
	match C.color {
		Some(Color::C256) => V.push("256COLOR"),
		Some(Color::C16Bit) => V.push("16BITCOLOR"),
		None => {}
	}
	if C.res_640 {
		V.push("640X480");
	}
	match C.dpi {
		Some(Dpi::Application) => V.push("HIGHDPIAWARE"),
		Some(Dpi::System) => V.push("DPIUNAWARE"),
		Some(Dpi::SystemEnhanced) => {
			V.push("GDIDPISCALING");
			V.push("DPIUNAWARE");
		}
		None => {}
	}
	if C.disable_fso {
		V.push("DISABLEDXMAXIMIZEDWINDOWEDMODE");
	}
	if C.run_as_admin {
		V.push("RUNASADMIN");
	}
	if C.register_restart {
		V.push("REGISTERAPPRESTART");
	}
	if C.legacy_icc {
		V.push("TRANSFORMLEGACYCOLORMANAGED");
	}
	V.extend(C.other.iter().map(String::as_str));
	if V.is_empty() { String::new() } else { format!("~ {}", V.join(" ")) }

}

fn read_from(Root: &Key, Exe: &Path) -> Compat {
	Root.open(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers").and_then(|K| K.get_string(Exe.to_string_lossy().as_ref())).map(|S| parse(&S)).unwrap_or_default()
}

pub fn read(Exe: &Path) -> Compat {
	read_from(CURRENT_USER, Exe)
}

pub fn read_all_users(Exe: &Path) -> Compat {
	read_from(LOCAL_MACHINE, Exe)
}

pub fn write(Exe: &Path, C: &Compat) -> anyhow::Result<()> {

	let Name = Exe.to_string_lossy().to_string();
	let Text = format(C);
	if Text.is_empty() {
		if let Ok(K) = CURRENT_USER.options().write().open(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers") {
			let _ = K.remove_value(&Name);
		}
		return Ok(());
	}
	CURRENT_USER.create(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers")?.set_string(&Name, &Text)?;
	Ok(())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parse_and_format_roundtrip() {

		let C = parse("~ RUNASADMIN WIN7RTM HIGHDPIAWARE");
		assert_eq!(C.mode, Some(Mode::Win7));
		assert!(C.run_as_admin);
		assert_eq!(C.dpi, Some(Dpi::Application));
		assert_eq!(format(&C), "~ WIN7RTM HIGHDPIAWARE RUNASADMIN");
		assert_eq!(parse(&format(&C)), C);

		let C = parse("# 256COLOR 640X480 GDIDPISCALING DPIUNAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE");
		assert_eq!(C.color, Some(Color::C256));
		assert!(C.res_640 && C.disable_fso);
		assert_eq!(C.dpi, Some(Dpi::SystemEnhanced));
		assert_eq!(parse(&format(&C)), C);

		assert_eq!(parse("DPIUNAWARE").dpi, Some(Dpi::System));
		assert_eq!(format(&Compat::default()), "");
		assert_eq!(format(&parse("~")), "");
		for M in Mode::ALL {
			assert_eq!(parse(M.layer()).mode, Some(M));
		}

	}

	#[test]
	fn unknown_layers_are_kept() {

		let C = parse("~ WINXPSP3 SOMENEWLAYER 16BITCOLOR REGISTERAPPRESTART TRANSFORMLEGACYCOLORMANAGED");
		assert_eq!(C.other, vec!["SOMENEWLAYER".to_string()]);
		assert!(C.register_restart && C.legacy_icc);
		assert_eq!(C.color, Some(Color::C16Bit));
		assert!(format(&C).contains("SOMENEWLAYER"));
		assert_eq!(parse(&format(&C)), C);

	}

	#[test]
	fn write_read_delete_on_a_fake_path() {

		let Exe = std::env::temp_dir().join(format!("fw-compat-test-{}.exe", std::process::id()));
		assert_eq!(read(&Exe), Compat::default());
		let C = Compat { mode: Some(Mode::Win8), run_as_admin: true, dpi: Some(Dpi::System), ..Default::default() };
		write(&Exe, &C).unwrap();
		let Back = read(&Exe);
		assert_eq!(Back, C);
		write(&Exe, &Compat::default()).unwrap();
		assert_eq!(read(&Exe), Compat::default());
		let Still = CURRENT_USER.open(r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers").and_then(|K| K.get_string(Exe.to_string_lossy().as_ref())).is_ok();
		assert!(!Still);
		write(&Exe, &Compat::default()).unwrap();

	}
}
