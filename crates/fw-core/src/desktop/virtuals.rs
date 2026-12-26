use serde::{Deserialize, Serialize};

use super::registry::{Hive, RegRead};

pub const KEY_HIDE_ICONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
pub const KEY_ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const KEY_POLICIES_EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VirtualKind {
	ThisPc,
	UserFiles,
	Network,
	RecycleBin,
	ControlPanel,
}

impl VirtualKind {
	pub const ALL: [VirtualKind; 5] = [VirtualKind::ThisPc, VirtualKind::UserFiles, VirtualKind::Network, VirtualKind::RecycleBin, VirtualKind::ControlPanel];

	pub const fn clsid(self) -> &'static str {
		match self {
			VirtualKind::ThisPc => "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
			VirtualKind::UserFiles => "{59031A47-3F72-44A7-89C5-5595FE6B30EE}",
			VirtualKind::Network => "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
			VirtualKind::RecycleBin => "{645FF040-5081-101B-9F08-00AA002F954E}",
			VirtualKind::ControlPanel => "{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}",
		}
	}
	pub fn parsing_name(self) -> String {
		format!("::{}", self.clsid())
	}
	pub const fn shown_by_default(self) -> bool {
		matches!(self, VirtualKind::RecycleBin)
	}
	pub const fn english_name(self) -> &'static str {
		match self {
			VirtualKind::ThisPc => "This PC",
			VirtualKind::UserFiles => "User's files",
			VirtualKind::Network => "Network",
			VirtualKind::RecycleBin => "Recycle Bin",
			VirtualKind::ControlPanel => "Control Panel",
		}
	}
	pub fn from_clsid(S: &str) -> Option<VirtualKind> {

		let S = S.trim().trim_start_matches("::");
		VirtualKind::ALL.into_iter().find(|K| K.clsid().eq_ignore_ascii_case(S))

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
	Set(bool),
	Default(bool),
}

impl Why {
	pub fn shown(self) -> bool {
		match self {
			Why::Set(B) | Why::Default(B) => B,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualSettings {
	pub kinds: Vec<(VirtualKind, Why)>,
	pub show_icons: bool,
	pub policy_no_desktop: bool,
}

impl VirtualSettings {
	pub fn shown(&self) -> Vec<VirtualKind> {
		self.kinds.iter().filter(|(_, W)| W.shown()).map(|(K, _)| *K).collect()
	}
	pub fn is_shown(&self, K: VirtualKind) -> bool {
		self.kinds.iter().any(|(Kk, W)| *Kk == K && W.shown())
	}
	pub fn desktop_disabled(&self) -> bool {
		!self.show_icons || self.policy_no_desktop
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IconChoice {
	#[default]
	Follow,
	Show,
	Hide,
}

impl IconChoice {
	pub fn resolve(self, WindowsShows: bool) -> bool {
		match self {
			IconChoice::Follow => WindowsShows,
			IconChoice::Show => true,
			IconChoice::Hide => false,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Choices {
	pub kinds: [IconChoice; 5],
	pub show_icons: IconChoice,
}

impl Choices {
	pub fn of(&self, K: VirtualKind) -> IconChoice {
		VirtualKind::ALL.iter().position(|X| *X == K).map_or(IconChoice::Follow, |I| self.kinds[I])
	}
	pub fn set(&mut self, K: VirtualKind, C: IconChoice) {
		if let Some(I) = VirtualKind::ALL.iter().position(|X| *X == K) {
			self.kinds[I] = C;
		}
	}
	pub fn is_default(&self) -> bool {
		*self == Choices::default()
	}
}

pub fn apply(Windows: VirtualSettings, Choices: &Choices) -> VirtualSettings {

	let Kinds = Windows
		.kinds
		.iter()
		.map(|(K, Why)| match Choices.of(*K) {
			IconChoice::Follow => (*K, *Why),
			C => (*K, Why::Set(C.resolve(Why.shown()))),
		})
		.collect();
	VirtualSettings { kinds: Kinds, show_icons: Choices.show_icons.resolve(Windows.show_icons), policy_no_desktop: Windows.policy_no_desktop }

}

pub fn read(Reg: &dyn RegRead) -> VirtualSettings {

	let Cu = Hive::CurrentUser;
	let Kinds = VirtualKind::ALL
		.into_iter()
		.map(|K| {
			let Why = match Reg.dword(Cu, KEY_HIDE_ICONS, K.clsid()) {
				Some(V) => Why::Set(V == 0),
				None => Why::Default(K.shown_by_default()),
			};
			(K, Why)
		})
		.collect();
	let Policy = Reg.dword(Cu, KEY_POLICIES_EXPLORER, "NoDesktop").is_some_and(|V| V != 0)
		|| Reg.dword(Hive::LocalMachine, KEY_POLICIES_EXPLORER, "NoDesktop").is_some_and(|V| V != 0);
	VirtualSettings { kinds: Kinds, show_icons: Reg.dword(Cu, KEY_ADVANCED, "HideIcons").is_none_or(|V| V == 0), policy_no_desktop: Policy }

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::desktop::registry::MemRegistry;

	#[test]
	fn a_fresh_desktop_shows_only_the_recycle_bin() {

		let S = read(&MemRegistry::new());
		assert_eq!(S.shown(), vec![VirtualKind::RecycleBin]);
		assert!(S.show_icons && !S.policy_no_desktop && !S.desktop_disabled());
		assert!(S.kinds.iter().all(|(_, w)| matches!(w, Why::Default(_))));

	}

	#[test]
	fn the_observed_machine_shows_this_pc() {

		let R = MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::ThisPc.clsid(), 0).cu_dword(KEY_ADVANCED, "HideIcons", 0);
		let S = read(&R);
		assert_eq!(S.shown(), vec![VirtualKind::ThisPc, VirtualKind::RecycleBin]);
		assert_eq!(S.kinds[0].1, Why::Set(true));

	}

	#[test]
	fn explicit_values_beat_defaults_in_both_directions() {

		let R = MemRegistry::new()
			.cu_dword(KEY_HIDE_ICONS, VirtualKind::RecycleBin.clsid(), 1)
			.cu_dword(KEY_HIDE_ICONS, VirtualKind::Network.clsid(), 0)
			.cu_dword(KEY_HIDE_ICONS, VirtualKind::ControlPanel.clsid(), 0)
			.cu_dword(KEY_HIDE_ICONS, VirtualKind::UserFiles.clsid(), 2);
		let S = read(&R);
		assert_eq!(S.shown(), vec![VirtualKind::Network, VirtualKind::ControlPanel]);
		assert!(!S.is_shown(VirtualKind::RecycleBin) && !S.is_shown(VirtualKind::UserFiles));

	}

	#[test]
	fn the_master_switch_and_the_policy() {

		let Off = read(&MemRegistry::new().cu_dword(KEY_ADVANCED, "HideIcons", 1));
		assert!(!Off.show_icons && Off.desktop_disabled());
		let Pol = read(&MemRegistry::new().cu_dword(KEY_POLICIES_EXPLORER, "NoDesktop", 1));
		assert!(Pol.policy_no_desktop && Pol.desktop_disabled());
		let Machine = read(&MemRegistry::new().with_dword(Hive::LocalMachine, KEY_POLICIES_EXPLORER, "NoDesktop", 1));
		assert!(Machine.policy_no_desktop);
		let Zero = read(&MemRegistry::new().cu_dword(KEY_POLICIES_EXPLORER, "NoDesktop", 0));
		assert!(!Zero.policy_no_desktop);

	}

	fn windows_default() -> VirtualSettings {
		read(&MemRegistry::new())
	}

	#[test]
	fn following_windows_changes_nothing_at_all() {

		let W = windows_default();
		assert_eq!(apply(W.clone(), &Choices::default()), W);
		let Busy = read(&MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::ThisPc.clsid(), 0).cu_dword(KEY_ADVANCED, "HideIcons", 1));
		assert_eq!(apply(Busy.clone(), &Choices::default()), Busy, "also when Windows has its own values");
		assert!(Choices::default().is_default());

	}

	#[test]
	fn a_choice_overrides_what_windows_says_in_both_directions() {

		let mut C = Choices::default();
		C.set(VirtualKind::ThisPc, IconChoice::Show);
		C.set(VirtualKind::RecycleBin, IconChoice::Hide);
		let S = apply(windows_default(), &C);
		assert_eq!(S.shown(), vec![VirtualKind::ThisPc]);
		assert!(!S.is_shown(VirtualKind::Network) && !S.is_shown(VirtualKind::UserFiles) && !S.is_shown(VirtualKind::ControlPanel));
		assert!(!C.is_default());
		let Explicit = read(&MemRegistry::new().cu_dword(KEY_HIDE_ICONS, VirtualKind::Network.clsid(), 1).cu_dword(KEY_HIDE_ICONS, VirtualKind::ControlPanel.clsid(), 0));
		let mut C = Choices::default();
		C.set(VirtualKind::Network, IconChoice::Show);
		C.set(VirtualKind::ControlPanel, IconChoice::Hide);
		let S = apply(Explicit, &C);
		assert!(S.is_shown(VirtualKind::Network) && !S.is_shown(VirtualKind::ControlPanel));

	}

	#[test]
	fn each_of_the_five_has_its_own_choice() {
		for K in VirtualKind::ALL {
			let mut C = Choices::default();
			C.set(K, IconChoice::Show);
			let Shown = apply(windows_default(), &C).shown();
			assert!(Shown.contains(&K), "{K:?}");
			let Extra = Shown.iter().filter(|X| **X != K && **X != VirtualKind::RecycleBin).count();
			assert_eq!(Extra, 0, "{K:?}");
			assert_eq!(C.of(K), IconChoice::Show);
		}
	}

	#[test]
	fn the_master_switch_follows_windows_unless_chosen_and_the_policy_always_wins() {

		let HiddenByWindows = read(&MemRegistry::new().cu_dword(KEY_ADVANCED, "HideIcons", 1));
		let mut C = Choices::default();
		assert!(apply(HiddenByWindows.clone(), &C).desktop_disabled(), "follow: Windows hid the icons");
		C.show_icons = IconChoice::Show;
		assert!(!apply(HiddenByWindows, &C).desktop_disabled(), "our choice shows them");
		C.show_icons = IconChoice::Hide;
		assert!(apply(windows_default(), &C).desktop_disabled(), "our choice hides them");
		let Policy = read(&MemRegistry::new().cu_dword(KEY_POLICIES_EXPLORER, "NoDesktop", 1));
		for Choice in [IconChoice::Follow, IconChoice::Show, IconChoice::Hide] {
			let mut C = Choices { show_icons: Choice, ..Default::default() };
			C.set(VirtualKind::ThisPc, IconChoice::Show);
			let S = apply(Policy.clone(), &C);
			assert!(S.policy_no_desktop && S.desktop_disabled(), "{Choice:?}");
		}

	}

	#[test]
	fn the_choice_is_written_as_a_lowercase_word_and_a_wrong_word_is_refused() {

		for (C, Word) in [(IconChoice::Follow, "follow"), (IconChoice::Show, "show"), (IconChoice::Hide, "hide")] {
			assert_eq!(serde_json::to_string(&C).unwrap(), format!("\"{Word}\""));
			assert_eq!(serde_json::from_str::<IconChoice>(&format!("\"{Word}\"")).unwrap(), C);
		}
		assert!(serde_json::from_str::<IconChoice>("\"maybe\"").is_err());
		assert_eq!(IconChoice::default(), IconChoice::Follow);

	}

	#[test]
	fn clsids_round_trip() {

		for K in VirtualKind::ALL {
			assert_eq!(VirtualKind::from_clsid(&K.parsing_name()), Some(K));
			assert_eq!(VirtualKind::from_clsid(&K.clsid().to_lowercase()), Some(K));
		}
		assert_eq!(VirtualKind::from_clsid("::{00000000-0000-0000-0000-000000000000}"), None);
		assert_eq!(VirtualKind::ThisPc.parsing_name(), "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");

	}
}
