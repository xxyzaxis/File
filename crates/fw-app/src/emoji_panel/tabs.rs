use fw_win::shellhost::input_panel::View;
use fw_win::winkey::{ClipKey, PanelMode};
use super::grid::{Grid, Layout, SEARCH};
use crate::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab { Emoji, Kaomoji, Symbols, Clipboard }

impl Tab {
	pub const ALL: [Self; 4] = [Self::Emoji, Self::Kaomoji, Self::Symbols, Self::Clipboard];

	pub fn shortcut(view: View) -> Self {
		match view {
			View::Emoji => Self::Emoji,
			View::Clipboard => Self::Clipboard,
		}
	}

	pub fn mode(self) -> PanelMode {
		match self {
			Self::Emoji => PanelMode::Search,
			Self::Clipboard => PanelMode::Clipboard,
			_ => PanelMode::Browse,
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Emoji => t!("Emoji"),
			Self::Kaomoji => t!("Kaomoji"),
			Self::Symbols => t!("Semboller"),
			Self::Clipboard => t!("Pano"),
		}
	}

	pub fn step(self, Key: ClipKey, Rtl: bool) -> Self {

		let I = self as usize;
		match Key {
			ClipKey::Home => Self::Emoji,
			ClipKey::End => Self::Clipboard,
			ClipKey::Left | ClipKey::Right if (Key == ClipKey::Left) != Rtl => Self::ALL[(I + 3) % 4],
			ClipKey::Left | ClipKey::Right => Self::ALL[(I + 1) % 4],
			_ => self,
		}

	}
}

const FACES: [&[&str]; 6] = [
	&["(＾▽＾)", "(◕‿◕)", "(≧▽≦)", "(⌒‿⌒)", "(´｡• ᵕ •｡')", "(•‿•)", "ヽ(・∀・)ﾉ", "(⌒▽⌒)☆", "(*^ω^)", "(๑˃ᴗ˂)ﻭ", "٩(◕‿◕｡)۶", "＼(＾▽＾)／"],
	&["(♡‿♡)", "(´♡‿♡')", "(♥ω♥*)", "(っ˘з(˘⌣˘ )", "♡( ◡‿◡ )", "( ˘ ³˘)♥", "(づ｡◕‿‿◕｡)づ", "(｡♥‿♥｡)", "♡＾▽＾♡", "( ˶ᵔ ᵕ ᵔ˶ )"],
	&["(╥﹏╥)", "(T_T)", "(；ω；)", "(｡•́︿•̀｡)", "(ಥ﹏ಥ)", "(ノ_<。)", "(╯︵╰,)", "(つω'｡)", "(｡•́︵•̀｡)", "(；⌣̀_⌣́)"],
	&["(╯°□°)╯︵ ┻━┻", "┬─┬ ノ( ゜-゜ノ)", "(ಠ_ಠ)", "(¬_¬)", "(눈_눈)", "(＃￣ω￣)", "(ง •̀_•́)ง", "(＃＞＜)", "(╬ Ò﹏Ó)", "凸(￣ヘ￣)"],
	&[r"¯\_(ツ)_/¯", "(⊙_⊙)", "(・_・ヾ", "(°ロ°) !", "(・・;)", "(ー_ーゞ", "(・・ ) ?", "(⊙.☉)7", "(＠_＠)", "(￣～￣;)"],
	&["(=^･ω･^=)", "ʕ•ᴥ•ʔ", "U・ᴥ・U", "(=^‥^=)", "(•ө•)", "(ᵔᴥᵔ)", "／(•ㅅ•)＼", "(=①ω①=)", "ʕっ•ᴥ•ʔっ", "ฅ^•ﻌ•^ฅ"],
];

const SYMBOLS: [&str; 6] = [
	"…·•‣⁃—–―‘’“”«»‹›„‟‚′″¡¿§¶†‡※©®™°",
	"±×÷−≈≠≤≥∞√∑∏∫∂∆∇∈∉∅∩∪⊂⊃∧∨¬∀∃∴∵∝≡",
	"←↑→↓↔↕↖↗↘↙⇐⇑⇒⇓⇔⇕↩↪↺↻↰↱↲↳➜➝➞➟➠➤➥➦",
	"₺€£¥$¢₹₽₩₴₫₪฿₱₦₡₲₵₸₿Ӿ¤ƒ₭₮₨₼₾₢",
	"αβγδεζηθικλμνξοπρστυφχψωΓΔΘΛΞΠΣΩ",
	"●○◐◑◉◎■□▪▫▲△▼▽◆◇◀▶★☆♥♡♠♣♦✓✔✗✘♪♫♬",
];

pub(super) struct TextGrid {
	pub grid: Grid,
	pub items: Vec<String>,
	pub names: [&'static str; 6],
	pub faces: bool,
}

impl TextGrid {
	fn fit(mut layout: Layout, Faces: bool) -> Layout {

		layout.height += SEARCH;
		if Faces { layout.cols = (layout.cols / 4).max(1); }
		layout

	}

	pub fn new(layout: Layout, Faces: bool) -> Self {

		let Names = if Faces {
			[t!("Mutlu"), t!("Sevgi"), t!("Üzgün"), t!("Kızgın"), t!("Şaşkın"), t!("Hayvanlar")]
		} else {
			[t!("Noktalama"), t!("Matematik"), t!("Oklar"), t!("Para birimleri"), t!("Yunan harfleri"), t!("Şekiller")]
		};
		let mut Items = Vec::new();
		let mut Groups = Vec::new();
		for G in 0..Names.len() {
			let First = Items.len();
			if Faces {
				Items.extend(FACES[G].iter().map(|S| S.to_string()));
			} else {
				Items.extend(SYMBOLS[G].chars().map(|C| C.to_string()));
			}
			Groups.extend((First..Items.len()).map(|Id| (Id, G)));
		}
		let grid = Grid::sections(Self::fit(layout, Faces), Groups.into_iter(), Names.len()).expect("six nonempty text groups");
		Self { grid, items: Items, names: Names, faces: Faces }

	}

	pub fn resize(&mut self, layout: Layout) {
		self.grid.resize(Self::fit(layout, self.faces));
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::cliphist::caret::{Anchor, AnchorKind};

	#[test]
	fn tabs_wrap_and_mirror() {

		for Tab in Tab::ALL {
			assert_eq!(Tab.step(ClipKey::Right, false).step(ClipKey::Right, true), Tab);
		}
		assert_eq!(Tab::Emoji.step(ClipKey::Left, false), Tab::Clipboard);
		assert_eq!(Tab::Clipboard.step(ClipKey::Right, false), Tab::Emoji);

	}

	#[test]
	fn literal_text_survives_resize_and_short_groups_are_reachable() {

		let A = Anchor { rect: (0, 0, 1, 2), kind: AnchorKind::Caret };
		let Fit = |W| Layout::at(&A, 1., (0, 0, W, 900)).unwrap();
		for Faces in [false, true] {
			let mut T = TextGrid::new(Fit(360), Faces);
			assert_eq!(T.items.len(), if Faces { 62 } else { 189 });
			assert_eq!(T.items.iter().collect::<std::collections::HashSet<_>>().len(), T.items.len());
			assert_eq!(T.grid.layout.viewport(), 304.);
			assert_eq!(T.grid.layout.cols, if Faces { 2 } else { 8 });
			for I in 0..6 {
				T.grid.jump(I);
				assert_eq!(T.grid.active(), I);
			}
			let Item = if Faces { r"¯\_(ツ)_/¯" } else { "₺" };
			T.grid.selected = T.items.iter().position(|S| S == Item).unwrap();
			T.resize(Fit(210));
			assert_eq!(T.grid.layout.cols, if Faces { 1 } else { 4 });
			assert_eq!(T.items[T.grid.selected], Item);
			if Faces {
				assert!(T.items.iter().any(|S| S == "(╯°□°)╯︵ ┻━┻"));
			}
		}

	}
}
