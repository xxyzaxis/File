use std::sync::mpsc::Sender;

use gpui::{App, Window};
use fw_archive::{CaseConflict, CollisionChoice};

use crate::t;

pub struct Ask {
	pub conflicts: Vec<CaseConflict>,
	pub reply: Sender<Option<CollisionChoice>>,
}

pub fn prompt(
	Conflicts: &[CaseConflict],
	window: &mut Window,
	Cx: &mut App,
) -> futures::channel::oneshot::Receiver<usize> {

	let mut Lines: Vec<String> = Conflicts
		.iter()
		.take(5usize)
		.map(|C| C.entries.iter().map(|E| E.path.as_str()).collect::<Vec<_>>().join("  ↔  "))
		.collect();
	if Conflicts.len() > 5usize {
		Lines.push(format!("… +{}", Conflicts.len() - 5usize));
	}
	let List = Lines.join("\n");
	let Body = t!(
		"{list}\n\nİkisini de tut: ikisi de çıkarılır, biri adına \" (2)\" eklenir.\nİlkini tut: yalnız ilk girdi çıkarılır.\nSonunkini tut: yalnız son girdi çıkarılır.\nİptal için Esc."
	)
	.replace("{list}", &List);
	let Labels = vec![
		(t!("İkisini de tut").into(), crate::prompt::Kind::Primary),
		(t!("İlkini tut").into(), crate::prompt::Kind::Normal),
		(t!("Sonunkini tut").into(), crate::prompt::Kind::Normal),
	];
	crate::prompt::pick_rich(t!("Arşivde ad çakışması"), Body, None, Labels, window, Cx)

}

pub fn choice(Index: usize) -> Option<CollisionChoice> {
	match Index {
		0 => Some(CollisionChoice::KeepBoth),
		1 => Some(CollisionChoice::KeepFirst),
		2 => Some(CollisionChoice::KeepLast),
		_ => None,
	}
}

pub(crate) fn choice_when_no_window() -> Option<CollisionChoice> {
	Some(CollisionChoice::KeepBoth)
}

pub(crate) fn choice_leaves_entries_out(Answer: Option<CollisionChoice>) -> bool {
	Answer != Some(CollisionChoice::KeepBoth)
}

pub fn notify_skipped_links(N: u64, Cx: &mut App) {

	if N == 0 {
		return;
	}
	let Mains = crate::workspace::main_windows(Cx);
	let Some(W) = Cx.active_window().filter(|W| Mains.iter().any(|M| M.window_id() == W.window_id())).or_else(|| Mains.first().copied()) else {
		return;
	};
	let Title = t!("Arşivdeki bağlantılar");
	let Body = t!("Windows bu arşivdeki sembolik bağlantıları yeniden oluşturamıyor; atlanan bağlantı: {n}.").replace("{n}", &N.to_string());
	let _ = W.update(Cx, move |_, window, Cx| crate::prompt::notice(Title, Body, window, Cx));

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_buttons_map_to_the_extraction_choices_and_escape_cancels() {

		assert_eq!(choice(0), Some(CollisionChoice::KeepBoth));
		assert_eq!(choice(1), Some(CollisionChoice::KeepFirst));
		assert_eq!(choice(2), Some(CollisionChoice::KeepLast));
		assert_eq!(choice(3), None);

	}

	#[test]
	fn no_window_keeps_both_instead_of_cancelling_the_extraction() {
		assert_eq!(choice_when_no_window(), Some(CollisionChoice::KeepBoth));
	}

	#[test]
	fn only_keep_both_leaves_nothing_out_for_the_recycle_decision() {

		assert!(!choice_leaves_entries_out(Some(CollisionChoice::KeepBoth)));
		assert!(choice_leaves_entries_out(Some(CollisionChoice::KeepFirst)));
		assert!(choice_leaves_entries_out(Some(CollisionChoice::KeepLast)));
		assert!(choice_leaves_entries_out(None), "a cancelled answer wrote nothing");

	}
}
