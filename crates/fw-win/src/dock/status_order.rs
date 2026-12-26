#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
	Eject,
	Security,
	Language,
	Network,
	Volume,
	Battery,
	ImeMode,
}

impl Status {
	pub const ALL: [Status; 6] = [Status::Eject, Status::Security, Status::Language, Status::Network, Status::Volume, Status::Battery];

	pub fn key(self) -> &'static str {
		match self {
			Status::Eject => "eject",
			Status::Security => "security",
			Status::Language => "language",
			Status::Network => "network",
			Status::Volume => "volume",
			Status::Battery => "battery",
			Status::ImeMode => "ime-mode",
		}
	}

	pub fn from_key(Key: &str) -> Option<Status> {
		Status::ALL.into_iter().find(|s| s.key() == Key.trim())
	}
}

pub fn order(Saved: &[String]) -> [Status; 6] {

	let mut Out: Vec<Status> = Vec::with_capacity(6);
	for s in Saved.iter().filter_map(|K| Status::from_key(K)).chain(Status::ALL) {
		if !Out.contains(&s) {
			Out.push(s);
		}
	}
	[Out[0], Out[1], Out[2], Out[3], Out[4], Out[5]]

}

pub fn is_hidden(Hidden: &[String], Which: Status) -> bool {
	Hidden.iter().any(|K| Status::from_key(K) == Some(Which))
}

pub fn shown(Saved: &[String], Hidden: &[String], Removable: bool, Languages: bool, Battery: bool) -> Vec<Status> {
	order(Saved)
		.into_iter()
		.filter(|s| !is_hidden(Hidden, *s) && (*s != Status::Eject || Removable) && (*s != Status::Language || Languages) && (*s != Status::Battery || Battery))
		.collect()
}

pub fn drawn(Saved: &[String], Hidden: &[String], Removable: bool, Languages: bool, Mode: bool, Battery: bool) -> Vec<Status> {

	let mut Out = shown(Saved, Hidden, Removable, Languages || Mode, Battery);
	if let Some(At) = Out.iter().position(|s| *s == Status::Language) {
		match (Mode, Languages) {
			(true, true) => Out.insert(At, Status::ImeMode),
			(true, false) => Out[At] = Status::ImeMode,
			(false, _) => {}
		}
	}
	Out

}

pub fn moved(Saved: &[String], Which: Status, By: i32) -> Vec<String> {

	let mut All = order(Saved).to_vec();
	if let Some(I) = All.iter().position(|s| *s == Which) {
		let J = (I as i32 + By.signum()).clamp(0, All.len() as i32 - 1) as usize;
		All.swap(I, J);
	}
	All.into_iter().map(|s| s.key().to_string()).collect()

}

pub fn placed(Saved: &[String], Which: Status, To: usize) -> Vec<String> {

	let mut All: Vec<Status> = order(Saved).into_iter().filter(|s| *s != Which).collect();
	All.insert(To.min(All.len()), Which);
	All.into_iter().map(|s| s.key().to_string()).collect()

}

pub fn drop_index(FirstLeft: i32, Gap: i32, Widths: &[i32], X: i32) -> usize {

	let mut Left = FirstLeft;
	Widths
		.iter()
		.filter(|&&W| {
			let Middle = Left + W / 2;
			Left += W + Gap;
			X > Middle
		})
		.count()

}

pub fn drop_moves(At: usize, Insert: usize) -> bool {
	Insert != At && Insert != At + 1
}

pub fn dropped(Saved: &[String], Shown: &[Status], Which: Status, Insert: usize) -> Option<Vec<String>> {

	if Shown.contains(&Status::ImeMode) {
		let Pair = Shown.contains(&Status::Language);
		let Insert = if Pair { Shown[..Insert.min(Shown.len())].iter().filter(|s| **s != Status::ImeMode).count() } else { Insert };
		let Which = if Which == Status::ImeMode { Status::Language } else { Which };
		let Shown: Vec<Status> = Shown.iter().filter(|s| !Pair || **s != Status::ImeMode).map(|s| if *s == Status::ImeMode { Status::Language } else { *s }).collect();
		return dropped(Saved, &Shown, Which, Insert);
	}
	let At = Shown.iter().position(|s| *s == Which)?;
	if !drop_moves(At, Insert) {
		return None;
	}
	let Before = order(Saved).to_vec();
	let mut All: Vec<Status> = Before.iter().copied().filter(|s| *s != Which).collect();
	let Pos = match Shown.get(Insert) {
		Some(Next) => All.iter().position(|s| s == Next)?,
		None => {
			let Last = Shown.iter().rev().find(|s| **s != Which)?;
			All.iter().position(|s| s == Last)? + 1
		}
	};
	All.insert(Pos, Which);
	(All != Before).then(|| All.into_iter().map(|s| s.key().to_string()).collect())

}

pub fn with_hidden(Hidden: &[String], Which: Status, Show: bool) -> Vec<String> {
	Status::ALL.into_iter().filter(|s| if *s == Which { !Show } else { is_hidden(Hidden, *s) }).map(|s| s.key().to_string()).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn keys(List: &[&str]) -> Vec<String> {
		List.iter().map(|s| s.to_string()).collect()
	}

	const E: Status = Status::Eject;
	const S: Status = Status::Security;
	const L: Status = Status::Language;
	const N: Status = Status::Network;
	const V: Status = Status::Volume;
	const B: Status = Status::Battery;

	#[test]
	fn with_nothing_saved_the_buttons_stand_in_the_usual_order() {

		assert_eq!(order(&[]), Status::ALL);
		assert_eq!(Status::ALL, [E, S, L, N, V, B]);
		assert_eq!(shown(&[], &[], true, true, true), Status::ALL.to_vec());
		assert_eq!(shown(&[], &[], true, true, false), [E, S, L, N, V], "no battery: no battery button");
		assert_eq!(shown(&[], &[], false, true, false), [S, L, N, V]);
		assert_eq!(shown(&[], &[], true, false, false), [E, S, N, V]);
		assert_eq!(shown(&[], &[], false, false, false), [S, N, V], "what the island always had");

	}

	#[test]
	fn a_saved_order_is_followed_and_a_list_from_another_version_loses_no_button() {

		assert_eq!(order(&keys(&["volume", "network", "language", "security", "eject"])), [V, N, L, S, E, B]);
		assert_eq!(order(&keys(&["volume", "network", "security", "eject"])), [V, N, S, E, L, B]);
		assert_eq!(order(&keys(&["volume"])), [V, E, S, L, N, B]);
		assert_eq!(order(&keys(&["bluetooth", "network", " volume ", "network"])), [N, V, E, S, L, B]);

	}

	#[test]
	fn hidden_buttons_are_left_out_and_the_others_keep_their_order() {

		let Order = keys(&["volume", "security", "network", "eject", "language"]);
		assert_eq!(shown(&Order, &keys(&["security"]), true, true, false), [V, N, E, L]);
		assert_eq!(shown(&Order, &keys(&["security", "nonsense", "volume"]), false, false, false), [N]);
		assert_eq!(shown(&Order, &keys(&["language"]), true, true, false), [V, S, N, E], "a hidden language button stays hidden with two layouts");
		assert!(shown(&Order, &keys(&["eject", "security", "network", "volume", "language"]), true, true, false).is_empty());
		assert_eq!(shown(&Order, &keys(&["eject", "security", "network", "volume", "language"]), true, true, true), [B], "a battery shows unless hidden");
		assert!(is_hidden(&keys(&["volume"]), V) && !is_hidden(&keys(&["volume"]), N));

	}

	#[test]
	fn a_button_moves_one_place_and_stays_at_an_end() {

		assert_eq!(moved(&[], V, -1), keys(&["eject", "security", "language", "volume", "network", "battery"]));
		assert_eq!(moved(&[], E, 1), keys(&["security", "eject", "language", "network", "volume", "battery"]));
		assert_eq!(moved(&[], E, -1), keys(&["eject", "security", "language", "network", "volume", "battery"]), "the first stays first");
		assert_eq!(moved(&[], B, 1), keys(&["eject", "security", "language", "network", "volume", "battery"]), "the last stays last");
		let Once = moved(&[], V, -5);
		assert_eq!(moved(&Once, V, -1), keys(&["eject", "security", "volume", "language", "network", "battery"]));
		assert_eq!(moved(&keys(&["x", "volume"]), S, 1), keys(&["volume", "eject", "language", "security", "network", "battery"]));

	}

	#[test]
	fn hiding_and_showing_write_a_clean_list() {

		assert_eq!(with_hidden(&[], N, false), keys(&["network"]));
		assert_eq!(with_hidden(&keys(&["network", "volume", "nonsense", "network"]), N, true), keys(&["volume"]));
		assert_eq!(with_hidden(&keys(&["volume"]), E, false), keys(&["eject", "volume"]));
		assert_eq!(with_hidden(&keys(&["volume"]), L, false), keys(&["language", "volume"]), "in the usual order");
		assert!(with_hidden(&keys(&["volume"]), V, true).is_empty());
		assert_eq!(with_hidden(&keys(&["volume"]), V, false), keys(&["volume"]), "hidden twice is hidden once");

	}

	#[test]
	fn a_row_dragged_onto_another_takes_its_place() {

		assert_eq!(placed(&[], V, 0), keys(&["volume", "eject", "security", "language", "network", "battery"]));
		assert_eq!(placed(&[], E, 4), keys(&["security", "language", "network", "volume", "eject", "battery"]));
		assert_eq!(placed(&[], E, 2), keys(&["security", "language", "eject", "network", "volume", "battery"]), "down: it stands where the row it was dropped on stood");
		assert_eq!(placed(&[], V, 1), keys(&["eject", "volume", "security", "language", "network", "battery"]), "up: the same");
		assert_eq!(placed(&[], N, 3), keys(&["eject", "security", "language", "network", "volume", "battery"]), "onto its own row: as it was");
		assert_eq!(placed(&[], N, 99), keys(&["eject", "security", "language", "volume", "battery", "network"]), "past the end is the end");
		assert_eq!(placed(&keys(&["x", "volume"]), E, 0), keys(&["eject", "volume", "security", "language", "network", "battery"]), "written back whole and clean");

	}

	#[test]
	fn the_pointer_puts_a_dragged_button_before_the_first_button_whose_middle_it_has_not_passed() {

		let At = |X: i32| drop_index(100, 4, &[32; 4], X);
		assert_eq!((At(0), At(100), At(116)), (0, 0, 0), "left of the first middle (and far left of the island): the first place");
		assert_eq!((At(117), At(152)), (1, 1));
		assert_eq!((At(153), At(188)), (2, 2));
		assert_eq!((At(189), At(224)), (3, 3));
		assert_eq!((At(225), At(5000)), (4, 4), "past the last middle: the end");
		assert_eq!(drop_index(100, 4, &[], 150), 0, "no buttons: one place");
		let Wide = |X: i32| drop_index(100, 4, &[32, 100, 32], X);
		assert_eq!((Wide(117), Wide(186), Wide(187), Wide(256), Wide(257)), (1, 1, 2, 2, 3));
		assert!(!drop_moves(1, 1) && !drop_moves(1, 2));
		assert!(drop_moves(1, 0) && drop_moves(1, 3) && drop_moves(0, 2) && drop_moves(3, 0));

	}

	#[test]
	fn a_dropped_button_stands_where_it_was_dropped_and_the_others_keep_their_order() {

		let All = Status::ALL.to_vec();
		assert_eq!(dropped(&[], &All, V, 0), Some(keys(&["volume", "eject", "security", "language", "network", "battery"])));
		assert_eq!(dropped(&[], &All, E, 5), Some(keys(&["security", "language", "network", "volume", "eject", "battery"])));
		assert_eq!(dropped(&[], &All, S, 3), Some(keys(&["eject", "language", "security", "network", "volume", "battery"])));
		assert_eq!(dropped(&[], &All, S, 1), None);
		assert_eq!(dropped(&[], &All, S, 2), None);
		assert_eq!(dropped(&[], &[S, N, V], E, 0), None);
		let Saved = keys(&["volume", "network", "security", "eject", "language"]);
		assert_eq!(dropped(&Saved, &[V, N, S, E, L], E, 1), Some(keys(&["volume", "eject", "network", "security", "language", "battery"])));

	}

	#[test]
	fn buttons_that_are_not_shown_keep_their_places_when_another_is_dropped() {

		let Shown = [S, N, V];
		assert_eq!(dropped(&[], &Shown, V, 0), Some(keys(&["eject", "volume", "security", "language", "network", "battery"])));
		assert_eq!(dropped(&[], &Shown, S, 3), Some(keys(&["eject", "language", "network", "volume", "security", "battery"])));
		let Shown = [N, V];
		let Saved = keys(&["network", "security", "volume", "eject", "language"]);
		assert_eq!(dropped(&Saved, &Shown, N, 2), Some(keys(&["security", "volume", "network", "eject", "language", "battery"])));
		assert_eq!(dropped(&Saved, &Shown, V, 0), Some(keys(&["volume", "network", "security", "eject", "language", "battery"])));
		for Which in Shown {
			for Insert in 0..=Shown.len() {
				if let Some(New) = dropped(&Saved, &Shown, Which, Insert) {
					assert_eq!(order(&New).map(|s| s.key().to_string()).to_vec(), New, "whole and clean");
					let Now: Vec<Status> = shown(&New, &keys(&["security"]), false, false, false);
					assert_eq!(Now.len(), 2);
					let At = Now.iter().position(|s| *s == Which).unwrap();
					assert_eq!(At, if Insert == 0 { 0 } else { 1 }, "{Which:?} dropped at {Insert} stands there");
				}
			}
		}

	}

	#[test]
	fn every_key_is_read_back_as_its_button() {

		for s in Status::ALL {
			assert_eq!(Status::from_key(s.key()), Some(s));
		}
		assert_eq!(Status::from_key("clock"), None);
		let Unique: std::collections::HashSet<&str> = Status::ALL.iter().map(|s| s.key()).collect();
		assert_eq!(Unique.len(), Status::ALL.len());

	}

	#[test]
	fn the_ime_mode_goes_with_the_input_language() {

		const M: Status = Status::ImeMode;
		assert_eq!(drawn(&[], &[], false, true, true, false), [S, M, L, N, V], "the mode, then the input methods' button");
		assert_eq!(drawn(&[], &[], false, false, true, false), [S, M, N, V], "one input method: the mode alone, where the pair stands");
		assert_eq!(drawn(&[], &[], false, true, false, false), [S, L, N, V], "a keyboard without an IME in front: no mode");
		assert_eq!(drawn(&[], &[], false, false, false, false), [S, N, V]);
		assert_eq!(drawn(&[], &keys(&["language"]), false, true, true, false), [S, N, V], "hidden with it");
		assert!(Status::from_key("ime-mode").is_none() && !Status::ALL.contains(&M), "not a row of its own");
		let Pair = drawn(&[], &[], false, true, true, false);
		let Last = Some(keys(&["eject", "security", "network", "volume", "language", "battery"]));
		assert_eq!(dropped(&[], &Pair, M, 5), Last, "the mode dragged: the pair moves");
		assert_eq!(dropped(&[], &Pair, L, 5), Last);
		assert_eq!(dropped(&[], &Pair, N, 1), Some(keys(&["eject", "security", "network", "language", "volume", "battery"])), "before the pair");
		let Alone = drawn(&[], &[], false, false, true, false);
		assert_eq!(dropped(&[], &Alone, M, 4), Last, "the mode alone moves the language's place");

	}
}
