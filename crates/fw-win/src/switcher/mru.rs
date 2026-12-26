use std::sync::Mutex;

use super::rules::WindowFacts;

static RECENT: Mutex<Vec<isize>> = Mutex::new(Vec::new());

pub fn used(Hwnd: isize) {

	if Hwnd == 0 {
		return;
	}
	let mut R = RECENT.lock().unwrap_or_else(|E| E.into_inner());
	record(&mut R, Hwnd);

}

pub fn last_used_first(Windows: &[isize]) -> Vec<isize> {
	by_use(Windows, &RECENT.lock().unwrap_or_else(|E| E.into_inner()))
}

fn by_use(Windows: &[isize], Recent: &[isize]) -> Vec<isize> {

	let mut Out = Windows.to_vec();
	Out.sort_by_key(|W| Recent.iter().position(|R| R == W).unwrap_or(usize::MAX));
	Out

}

fn record(R: &mut Vec<isize>, Hwnd: isize) {

	R.retain(|&H| H != Hwnd);
	R.insert(0, Hwnd);
	R.truncate(256usize);

}

pub fn order(Facts: Vec<WindowFacts>) -> Vec<WindowFacts> {

	let R = RECENT.lock().unwrap_or_else(|E| E.into_inner()).clone();
	sorted(Facts, &R)

}

fn sorted(mut Facts: Vec<WindowFacts>, Recent: &[isize]) -> Vec<WindowFacts> {

	if Recent.is_empty() {
		return Facts;
	}
	let Rank = |F: &WindowFacts| {
		let Own = Recent.iter().position(|&H| H == F.hwnd || (F.last_popup != 0 && H == F.last_popup));
		let Root = if F.root_owner != 0 && F.root_owner != F.hwnd { Recent.iter().position(|&H| H == F.root_owner) } else { None };
		match (Own, Root) {
			(Some(a), Some(B)) => a.min(B),
			(a, B) => a.or(B).unwrap_or(usize::MAX),
		}
	};
	for F in &mut Facts {
		F.last_used = Rank(F) != usize::MAX;
	}
	Facts.sort_by_key(|F| Rank(F));
	Facts

}

#[cfg(test)]
mod tests {
	use super::{WindowFacts, by_use, record, sorted};

	#[test]
	fn an_app_s_windows_come_by_last_use() {

		assert_eq!(by_use(&[3, 5, 7], &[9, 7, 3]), [7, 3, 5]);
		assert_eq!(by_use(&[3, 5], &[]), [3, 5], "nothing recorded yet: the z-order");
		assert!(by_use(&[], &[9]).is_empty());

	}

	fn w(Hwnd: isize, Minimized: bool) -> WindowFacts {
		WindowFacts { hwnd: Hwnd, root_owner: Hwnd, minimized: Minimized, visible: true, ..Default::default() }
	}

	#[test]
	fn the_last_used_windows_come_first_whatever_the_z_order_says() {

		let (Browser, Steam, Chat) = (1, 2, 3);
		let Z = vec![w(Browser, false), w(Steam, false), w(Chat, true)];
		let mut R = Vec::new();
		record(&mut R, Steam);
		record(&mut R, Chat);
		record(&mut R, Browser);
		let Order: Vec<isize> = sorted(Z.clone(), &R).iter().map(|F| F.hwnd).collect();
		assert_eq!(Order, [Browser, Chat, Steam]);
		assert_eq!(sorted(Z, &[]).iter().map(|F| F.hwnd).collect::<Vec<_>>(), [Browser, Steam, Chat]);

	}

	#[test]
	fn unrecorded_windows_follow_in_z_order_and_an_owner_counts_by_its_dialog() {

		let mut Owned = w(10, false);
		Owned.last_popup = 11;
		let Z = vec![w(1, false), w(2, false), Owned, w(3, false)];
		let mut R = Vec::new();
		record(&mut R, 11);
		let Order: Vec<isize> = sorted(Z, &R).iter().map(|F| F.hwnd).collect();
		assert_eq!(Order, [10, 1, 2, 3]);
		record(&mut R, 11);
		assert_eq!(R, [11]);

	}
}
