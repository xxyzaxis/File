pub const SEP: &str = "sep";

pub const GAP: &str = "gap";

pub const DEFAULT: [&str; 36] = [
	"new", "newfolder", SEP, "cut", "copy", "paste", "rename", "share", "ferry", "rotateleft", "rotateright", "delete", "props", "edit", "terminal", "terminaladmin", "hidden", "extensions", "dual", "shelf", "refresh",
	"undo", "redo", "selectall", "selectnone", "invertsel", "selectsame", "compress", "extract",
	"viewdetails", "viewlist", "viewcards", "viewgrid", "viewphotos", "viewcolumns", "more",
];

pub const DEFAULT_EXPLORER: [&str; 39] = [
	"new", "newfolder", SEP, "cut", "copy", "paste", "rename", "share", "ferry", "rotateleft", "rotateright", "delete", "edit", "terminal", "terminaladmin", "hidden", "extensions", "dual", "shelf", "refresh", "undo",
	"redo", "selectall", "selectnone", "invertsel", "selectsame", "compress", "extract",
	"viewdetails", "viewlist", "viewcards", "viewgrid", "viewphotos", "viewcolumns", SEP, "sort", "view", "more", "props",
];

fn default_of(Explorer: bool) -> &'static [&'static str] {
	if Explorer { &DEFAULT_EXPLORER } else { &DEFAULT }
}

pub fn order(Saved: &[String], Explorer: bool) -> Vec<String> {

	let Default = default_of(Explorer);
	if Saved.is_empty() {
		return Default.iter().map(|S| S.to_string()).chain(Some(GAP.to_string())).collect();
	}
	let mut Out: Vec<String> = Vec::new();
	for Name in Saved {
		let Known = Name == SEP || Name == GAP || Default.contains(&Name.as_str());
		if Known && (Name == SEP || !Out.contains(Name)) {
			Out.push(Name.clone());
		}
	}
	let GapAt = Out.iter().position(|O| O == GAP).unwrap_or(Out.len());
	let Missing: Vec<String> = Default.iter().filter(|N| **N != SEP && !Out.iter().any(|O| O == *N)).map(|N| N.to_string()).collect();
	Out.splice(GapAt..GapAt, Missing);
	if !Out.iter().any(|O| O == GAP) {
		Out.push(GAP.to_string());
	}
	Out

}

const RIGHT: [&str; 4] = ["filter", "sort", "view", "preview"];
const RIGHT_EXPLORER: [&str; 2] = ["filter", "preview"];

pub fn right_order(Saved: &[String], Explorer: bool) -> Vec<String> {

	let All: &[&str] = if Explorer { &RIGHT_EXPLORER } else { &RIGHT };
	let mut Out: Vec<String> = Saved.iter().filter(|N| All.contains(&N.as_str())).cloned().collect();
	Out.dedup();
	for N in All {
		if !Out.iter().any(|O| O == N) {
			Out.push(N.to_string());
		}
	}
	Out

}

pub fn moved(Order: &[String], Ix: usize, Up: bool) -> Vec<String> {

	let mut V = Order.to_vec();
	let Other = if Up { Ix.checked_sub(1) } else { Some(Ix + 1) };
	if let Some(J) = Other.filter(|&J| J < V.len() && Ix < V.len()) {
		V.swap(Ix, J);
	}
	V

}

pub fn with_line(Order: &[String]) -> Vec<String> {

	let mut V = Order.to_vec();
	V.push(SEP.to_string());
	V

}

pub fn without(Order: &[String], Ix: usize) -> Vec<String> {

	let mut V = Order.to_vec();
	if Ix < V.len() {
		V.remove(Ix);
	}
	V

}

pub fn tidy<T>(Items: Vec<Option<T>>) -> Vec<Option<T>> {

	let mut Out: Vec<Option<T>> = Vec::with_capacity(Items.len());
	for It in Items {
		if It.is_none() && Out.last().is_none_or(|L: &Option<T>| L.is_none()) {
			continue;
		}
		Out.push(It);
	}
	while Out.last().is_some_and(|L| L.is_none()) {
		Out.pop();
	}
	Out

}

pub fn view_item_pinned(ShowToolbar: bool, ToolbarExtra: &[String], Key: &str) -> bool {
	ShowToolbar && ToolbarExtra.iter().any(|K| K == Key)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
	Auto,
	Icon,
	Text,
	Both,
}

impl Look {
	fn word(self) -> Option<&'static str> {
		match self {
			Look::Auto => None,
			Look::Icon => Some("icon"),
			Look::Text => Some("text"),
			Look::Both => Some("both"),
		}
	}

	pub fn icon(self) -> bool {
		self != Look::Text
	}

	pub fn word_shown(self, AutoWord: bool) -> bool {
		match self {
			Look::Auto => AutoWord,
			Look::Icon => false,
			Look::Text | Look::Both => true,
		}
	}
}

pub fn look_of(Saved: &[String], Name: &str) -> Look {
	Saved
		.iter()
		.filter_map(|E| E.split_once('='))
		.find(|(N, _)| *N == Name)
		.map(|(_, L)| match L {
			"icon" => Look::Icon,
			"text" => Look::Text,
			"both" => Look::Both,
			_ => Look::Auto,
		})
		.unwrap_or(Look::Auto)
}

pub fn with_look(Saved: &[String], Name: &str, Look: Look) -> Vec<String> {

	let mut V: Vec<String> = Saved.iter().filter(|E| E.split_once('=').is_none_or(|(N, _)| N != Name)).cloned().collect();
	if let Some(W) = Look.word() {
		V.push(format!("{Name}={W}"));
	}
	V

}

pub fn icon_px(Size: crate::settings::ToolbarIconSize) -> f32 {
	match Size {
		crate::settings::ToolbarIconSize::Small => 14.0,
		crate::settings::ToolbarIconSize::Medium => 16.0,
		crate::settings::ToolbarIconSize::Large => 20.0,
	}
}

#[cfg(test)]
mod view_item_pinned_tests {
	use super::view_item_pinned;

	#[test]
	fn pinned_view_items_are_left_out_and_unpinned_ones_stay() {

		let s = |V: &[&str]| V.iter().map(|X| X.to_string()).collect::<Vec<_>>();
		let All = ["hidden", "extensions", "dual", "shelf"];
		for Key in All {
			assert!(!view_item_pinned(true, &s(&[]), Key), "{Key} unpinned: in the menu");
			assert!(view_item_pinned(true, &s(&[Key]), Key), "{Key} pinned: left out of the menu");
		}
		let Pinned = s(&["hidden", "extensions", "dual", "shelf"]);
		assert!(All.iter().all(|k| view_item_pinned(true, &Pinned, k)), "all four pinned: all four left out");
		assert!(!view_item_pinned(true, &Pinned, "preview"), "a key that is not one of the four is not affected");
		assert!(!view_item_pinned(false, &Pinned, "hidden"), "the bar hidden: nothing is pinned on it, the menu keeps the switch");

	}
}

#[cfg(test)]
mod right_order_tests {
	use super::right_order;

	#[test]
	fn the_right_group_keeps_its_saved_order_and_gets_the_missing_buttons() {

		let s = |V: &[&str]| V.iter().map(|X| X.to_string()).collect::<Vec<_>>();
		assert_eq!(right_order(&[], false), s(&["filter", "sort", "view", "preview"]));
		assert_eq!(right_order(&s(&["preview", "filter"]), false), s(&["preview", "filter", "sort", "view"]));
		assert_eq!(right_order(&s(&["sort", "preview"]), true), s(&["preview", "filter"]));

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn s(V: &[&str]) -> Vec<String> {
		V.iter().map(|X| X.to_string()).collect()
	}

	#[test]
	fn an_empty_list_is_the_default_order_and_a_saved_one_keeps_every_button_once() {

		let WithGap = |D: &[&str]| D.iter().chain(Some(&GAP)).map(|X| X.to_string()).collect::<Vec<_>>();
		assert_eq!(order(&[], false), WithGap(&DEFAULT));
		assert_eq!(order(&[], true), WithGap(&DEFAULT_EXPLORER));
		let O = order(&s(&["delete", "sep", "cut", "cut", "nonsense", "sort"]), false);
		assert_eq!(&O[..3], &s(&["delete", "sep", "cut"])[..], "the saved part, each button once, unknown names and Sort (not in this look) out");
		for Name in DEFAULT.iter().filter(|N| **N != SEP) {
			assert_eq!(O.iter().filter(|X| X == Name).count(), 1, "{Name} once");
		}
		assert!(order(&s(&["sort"]), true).starts_with(&s(&["sort"])), "Sort is the Explorer look's");

	}

	#[test]
	fn the_gap_is_there_once_and_new_buttons_stay_left_of_it() {

		let O = order(&s(&["cut", "gap", "dual", "shelf", "gap"]), false);
		assert_eq!(O.iter().filter(|X| *X == GAP).count(), 1);
		let Gap = O.iter().position(|X| X == GAP).unwrap();
		assert_eq!(&O[Gap + 1..], &s(&["dual", "shelf"])[..], "what was after it stays after it");
		assert!(O[..Gap].iter().any(|X| X == "copy"), "a button not named goes to the left");

	}

	#[test]
	fn entries_move_one_place_and_lines_come_and_go() {

		let O = s(&["a", "b", "c"]);
		assert_eq!(moved(&O, 1, true), s(&["b", "a", "c"]));
		assert_eq!(moved(&O, 1, false), s(&["a", "c", "b"]));
		assert_eq!(moved(&O, 0, true), O, "the first one cannot go up");
		assert_eq!(moved(&O, 2, false), O, "the last one cannot go down");
		assert_eq!(with_line(&O), s(&["a", "b", "c", "sep"]));
		assert_eq!(without(&s(&["a", "sep", "b"]), 1), s(&["a", "b"]));

	}

	#[test]
	fn lines_never_stand_at_the_ends_or_together() {

		let Got = tidy(vec![None, Some(1), None, None, Some(2), None]);
		assert_eq!(Got, vec![Some(1), None, Some(2)]);
		assert_eq!(tidy::<u8>(vec![None, None]), vec![]);

	}

	#[test]
	fn a_buttons_look_is_saved_by_its_name() {

		let Saved = with_look(&[], "cut", Look::Both);
		assert_eq!(look_of(&Saved, "cut"), Look::Both);
		assert_eq!(look_of(&Saved, "copy"), Look::Auto);
		let Saved = with_look(&Saved, "cut", Look::Text);
		assert_eq!(Saved, s(&["cut=text"]), "one entry per button");
		assert_eq!(with_look(&Saved, "cut", Look::Auto), Vec::<String>::new());
		assert!(!Look::Text.icon() && Look::Text.word_shown(false));
		assert!(Look::Auto.word_shown(true) && !Look::Icon.word_shown(true));

	}
}
