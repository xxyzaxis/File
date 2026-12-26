use crate::Settings;
use fw_i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
	Desktop,
	Taskbar,
	WinKey,
	Switcher,
	TrayHost,
	VolumeKeys,
}

impl Part {
	pub const ALL: [Part; 6] = [Part::Desktop, Part::Taskbar, Part::WinKey, Part::Switcher, Part::TrayHost, Part::VolumeKeys];

	pub fn field(self) -> &'static str {
		match self {
			Part::Desktop => "shell_desktop_cover",
			Part::Taskbar => "shell_hide_taskbar",
			Part::WinKey => "shell_win_key",
			Part::Switcher => "shell_own_switcher",
			Part::TrayHost => "shell_tray_host",
			Part::VolumeKeys => "shell_volume_keys",
		}
	}

	pub fn token(self) -> &'static str {
		match self {
			Part::Desktop => "desktop",
			Part::Taskbar => "taskbar",
			Part::WinKey => "winkey",
			Part::Switcher => "switcher",
			Part::TrayHost => "tray",
			Part::VolumeKeys => "volume-keys",
		}
	}

	pub fn from_token(Token: &str) -> Option<Part> {
		Part::ALL.into_iter().find(|P| P.token() == Token)
	}

	pub fn from_field(Name: &str) -> Option<Part> {
		Part::ALL.into_iter().find(|P| P.field() == Name)
	}

	pub fn own_value(self, S: &Settings) -> bool {
		match self {
			Part::Desktop => S.shell_desktop_cover,
			Part::Taskbar => S.shell_hide_taskbar,
			Part::WinKey => S.shell_win_key,
			Part::Switcher => S.shell_own_switcher,
			Part::TrayHost => S.shell_tray_host,
			Part::VolumeKeys => S.shell_volume_keys,
		}
	}

	pub fn set_own_value(self, S: &mut Settings, On: bool) {
		match self {
			Part::Desktop => S.shell_desktop_cover = On,
			Part::Taskbar => S.shell_hide_taskbar = On,
			Part::WinKey => S.shell_win_key = On,
			Part::Switcher => S.shell_own_switcher = On,
			Part::TrayHost => S.shell_tray_host = On,
			Part::VolumeKeys => S.shell_volume_keys = On,
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Part::Desktop => t!("masaüstü"),
			Part::Taskbar => t!("görev çubuğunu gizleme"),
			Part::WinKey => t!("Windows tuşu"),
			Part::Switcher => t!("Alt+Tab"),
			Part::TrayHost => t!("tepsi simgeleri"),
			Part::VolumeKeys => t!("ses ve medya tuşları"),
		}
	}
}
