use std::collections::HashSet;

use super::model::{IconId, StableKey, TrayIcon};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arranged {
	pub visible: Vec<IconId>,
	pub overflow: Vec<IconId>,
}

pub fn arrange(Icons: &[TrayIcon], Order: &[StableKey], InOverflow: &HashSet<StableKey>) -> Arranged {

	let mut Shown: Vec<&TrayIcon> = Icons.iter().filter(|I| !I.hidden()).collect();
	Shown.sort_by_key(|I| {
		let K = I.stable_key();
		(Order.iter().position(|O| *O == K).unwrap_or(usize::MAX), I.added_seq)
	});
	let mut Out = Arranged::default();
	for I in Shown {
		if InOverflow.contains(&I.stable_key()) {
			Out.overflow.push(I.id);
		} else {
			Out.visible.push(I.id);
		}
	}
	Out

}

pub fn move_key(Order: &[StableKey], All: &[StableKey], From: &StableKey, To: &StableKey) -> Vec<StableKey> {

	let mut List: Vec<StableKey> = Order.to_vec();
	for K in All {
		if !List.contains(K) {
			List.push(K.clone());
		}
	}
	let (Some(A), Some(b)) = (List.iter().position(|K| K == From), List.iter().position(|K| K == To)) else { return List };
	let K = List.remove(A);
	List.insert(b, K);
	List

}

#[cfg(test)]
mod tests {
	use super::super::model::{Prepared, TrayModel, test_util::*};
	use super::*;
	use crate::tray_wire::notify::{Nim, nif};

	fn model_with(Items: &[(u32, u32, &str, bool)]) -> TrayModel {

		let mut M = TrayModel::new();
		for (Hwnd, Uid, Exe, Hidden) in Items {
			let mut D = data(*Hwnd, *Uid, nif::MESSAGE | nif::STATE);
			if *Hidden {
				D.state = 1;
				D.state_mask = 1;
			}
			M.apply(&req(Nim::Add, D), Prepared { owner: Some((1, Exe.to_string())), ..Default::default() });
		}
		M

	}

	fn key(Exe: &str, Uid: u32) -> StableKey {
		StableKey::ExeUid { exe: Exe.into(), uid: Uid }
	}

	#[test]
	fn default_order_is_arrival_order() {

		let M = model_with(&[(1, 1, "a.exe", false), (2, 1, "b.exe", false), (3, 1, "c.exe", false)]);
		let A = arrange(M.icons(), &[], &HashSet::new());
		assert_eq!(A.visible, M.icons().iter().map(|i| i.id).collect::<Vec<_>>());
		assert!(A.overflow.is_empty());

	}

	#[test]
	fn the_users_order_comes_first_and_new_icons_follow() {

		let M = model_with(&[(1, 1, "a.exe", false), (2, 1, "b.exe", false), (3, 1, "c.exe", false)]);
		let Ids: Vec<IconId> = M.icons().iter().map(|I| I.id).collect();
		let A = arrange(M.icons(), &[key("c.exe", 1), key("a.exe", 1)], &HashSet::new());
		assert_eq!(A.visible, vec![Ids[2], Ids[0], Ids[1]]);

	}

	#[test]
	fn overflow_and_hidden() {

		let M = model_with(&[(1, 1, "a.exe", false), (2, 1, "b.exe", true), (3, 1, "c.exe", false)]);
		let Ids: Vec<IconId> = M.icons().iter().map(|I| I.id).collect();
		let Over: HashSet<StableKey> = [key("c.exe", 1)].into_iter().collect();
		let A = arrange(M.icons(), &[], &Over);
		assert_eq!(A.visible, vec![Ids[0]]);
		assert_eq!(A.overflow, vec![Ids[2]]);

	}

	#[test]
	fn the_order_survives_a_program_restart() {

		let Order = [key("b.exe", 1), key("a.exe", 1)];
		let M = model_with(&[(900, 1, "a.exe", false), (901, 1, "B.EXE", false)]);
		let Ids: Vec<IconId> = M.icons().iter().map(|I| I.id).collect();
		assert_eq!(arrange(M.icons(), &Order, &HashSet::new()).visible, vec![Ids[1], Ids[0]]);

	}

	#[test]
	fn moving_an_icon_in_the_list() {

		let All = [key("a.exe", 1), key("b.exe", 1), key("c.exe", 1)];
		let L = move_key(&[], &All, &key("c.exe", 1), &key("a.exe", 1));
		assert_eq!(L, vec![key("c.exe", 1), key("a.exe", 1), key("b.exe", 1)]);
		let L = move_key(&L, &All, &key("c.exe", 1), &key("b.exe", 1));
		assert_eq!(L, vec![key("a.exe", 1), key("b.exe", 1), key("c.exe", 1)]);
		assert_eq!(move_key(&L, &All, &key("zzz", 1), &key("a.exe", 1)), L);

	}
}
