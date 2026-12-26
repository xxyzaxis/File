use std::collections::HashSet;

use fw_win::toasts::{Access, Ago, Group, Toast};

use super::cc_model::Words;

pub const WIDTH: f32 = 380.0;
pub const PAD: f32 = 12.0;
pub const HEADER_H: f32 = 44.0;
pub const GROUP_H: f32 = 32.0;
pub const ITEM_H: f32 = 92.0;
pub const GAP: f32 = 4.0;

pub const LEAVE_MS: u32 = 220;
pub const LEAVE_APART_MS: u32 = 55;
pub const LEAVE_SPREAD_MS: u32 = 440;
pub const LEAVE_SLIDE: f32 = 72.0;
pub const LEAVE_HOLD_MS: u32 = 4000;

pub fn is_hidden_leaving(SinceMs: i64) -> bool {
	SinceMs >= i64::from(LEAVE_MS)
}

pub fn keep_group_order(PrevKeys: &[String], PrevIds: &HashSet<u32>, Toasts: &[Toast], NewGroups: Vec<Group>) -> Vec<Group> {

	if PrevKeys.is_empty() {
		return NewGroups;
	}
	let KeyOf = |G: &Group| G.items.first().map(|&I| fw_win::toasts::group_key(&Toasts[I])).unwrap_or_default();
	let mut Arrived = Vec::new();
	let mut Stayed = Vec::new();
	for G in NewGroups {
		let HasNew = G.items.iter().any(|&I| !PrevIds.contains(&Toasts[I].id));
		if HasNew {
			Arrived.push(G);
		} else {
			Stayed.push((KeyOf(&G), G));
		}
	}
	Stayed.sort_by_key(|(K, _)| PrevKeys.iter().position(|P| P == K).unwrap_or(usize::MAX));
	Arrived.extend(Stayed.into_iter().map(|(_, G)| G));
	Arrived

}

pub fn leave_delay(I: usize, N: usize) -> u32 {

	if N <= 1 {
		return 0;
	}
	let Apart = (LEAVE_SPREAD_MS / (N as u32 - 1)).min(LEAVE_APART_MS);
	Apart * I as u32

}

pub fn leave_total(N: usize) -> u32 {
	if N == 0 { 0 } else { leave_delay(N - 1, N) + LEAVE_MS }
}

pub fn leave_frame(SinceMs: i64) -> (f32, f32) {

	let T = (SinceMs as f32 / LEAVE_MS as f32).clamp(0.0, 1.0);
	(1.0 - T * T, LEAVE_SLIDE * T * T * T)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
	Loading { items: usize },
	NoAccess,
	Empty,
	List { groups: usize, items: usize },
}

pub fn height(C: Content) -> f32 {

	let Body = match C {
		Content::Loading { items: 0 } | Content::Empty => 96.0,
		Content::NoAccess => 120.0,
		Content::Loading { items: Items } => list(Items.div_ceil(2), Items),
		Content::List { groups: Groups, items: Items } => list(Groups, Items),
	};
	(HEADER_H + GAP + Body + 2.0 * PAD).clamp(190.0f32, 600.0f32)

}

fn list(Groups: usize, Items: usize) -> f32 {

	let Rows = Groups + Items;
	Groups as f32 * GROUP_H + Items as f32 * ITEM_H + Rows.saturating_sub(1) as f32 * GAP

}

pub fn time_text(ago: Ago, Date: &str, W: Words) -> String {

	let Tr = W.tr;
	match ago {
		Ago::Now => Tr("şimdi").to_string(),
		Ago::Minutes(N) => format!("{N} {}", Tr("dk")),
		Ago::Hours(N) => format!("{N} {}", Tr("sa")),
		Ago::Yesterday => Tr("dün").to_string(),
		Ago::Date => Date.to_string(),
	}

}

pub fn access_line(A: Access, W: Words) -> &'static str {

	let Tr = W.tr;
	match A {
		Access::Unavailable => Tr("Bildirimler okunamadı."),
		_ => Tr("Bildirimlere erişim kapalı. Windows'ta izin verin."),
	}

}

pub fn unknown_app(W: Words) -> &'static str {
	(W.tr)("Bilinmeyen uygulama")
}

pub fn step_cursor(Order: &[u32], Cursor: Option<u32>, Down: bool) -> Option<u32> {

	if Order.is_empty() {
		return None;
	}
	let At = Cursor.and_then(|C| Order.iter().position(|&I| I == C));
	let Next = match (At, Down) {
		(None, true) => 0,
		(None, false) => Order.len() - 1,
		(Some(I), true) => (I + 1).min(Order.len() - 1),
		(Some(I), false) => I.saturating_sub(1),
	};
	Some(Order[Next])

}

pub fn child_index(Groups: &[Group], Toasts: &[Toast], Id: u32) -> Option<usize> {

	let mut At = 0;
	for G in Groups {
		At += 1;
		for &I in &G.items {
			if Toasts[I].id == Id {
				return Some(At);
			}
			At += 1;
		}
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn notifications_leave_one_after_the_other_and_many_of_them_do_not_take_longer() {

		use super::{LEAVE_APART_MS, LEAVE_MS, LEAVE_SLIDE, LEAVE_SPREAD_MS, leave_delay, leave_frame, leave_total};
		assert_eq!((leave_delay(0, 1), leave_total(1)), (0, LEAVE_MS));
		assert_eq!([leave_delay(0, 4), leave_delay(1, 4), leave_delay(3, 4)], [0, LEAVE_APART_MS, 3 * LEAVE_APART_MS]);
		assert!(leave_delay(39, 40) <= LEAVE_SPREAD_MS && leave_delay(39, 40) > LEAVE_SPREAD_MS - 40, "{}", leave_delay(39, 40));
		assert!(leave_delay(1, 40) > 0 && leave_delay(1, 40) < LEAVE_APART_MS);
		assert!(leave_total(40) <= LEAVE_SPREAD_MS + LEAVE_MS);
		assert_eq!(leave_total(0), 0);
		assert_eq!(leave_frame(-30), (1.0, 0.0));
		assert_eq!(leave_frame(0), (1.0, 0.0));
		assert_eq!(leave_frame(i64::from(LEAVE_MS)), (0.0, LEAVE_SLIDE));
		assert_eq!(leave_frame(9_000), (0.0, LEAVE_SLIDE));
		let mut Last = (1.0f32, 0.0f32);
		for Ms in (0..=i64::from(LEAVE_MS)).step_by(10) {
			let F = leave_frame(Ms);
			assert!(F.0 <= Last.0 && F.1 >= Last.1, "at {Ms} ms");
			Last = F;
		}

	}

	use fw_win::toasts::group;

	fn tr_tr(S: &'static str) -> &'static str {
		S
	}

	fn tr_en(S: &'static str) -> &'static str {
		crate::i18n_en::EN.iter().find(|(K, _)| *K == S).map(|(_, V)| *V).unwrap_or_else(|| panic!("no English pair for {S:?}"))
	}

	const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
	const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

	fn toast(Id: u32, AppId: &str, Created: i64) -> Toast {
		Toast { id: Id, app_id: AppId.into(), app: AppId.into(), title: String::new(), body: String::new(), created: Created }
	}

	#[test]
	fn the_age_is_said_in_both_languages() {

		let Say = |A, W| time_text(A, "12.11.2026", W);
		assert_eq!(Say(Ago::Now, TR), "şimdi");
		assert_eq!(Say(Ago::Now, EN), "now");
		assert_eq!(Say(Ago::Minutes(5), TR), "5 dk");
		assert_eq!(Say(Ago::Minutes(5), EN), "5 min");
		assert_eq!(Say(Ago::Hours(2), TR), "2 sa");
		assert_eq!(Say(Ago::Hours(2), EN), "2 h");
		assert_eq!(Say(Ago::Yesterday, TR), "dün");
		assert_eq!(Say(Ago::Yesterday, EN), "yesterday");
		assert_eq!(Say(Ago::Date, TR), "12.11.2026");
		assert_eq!(Say(Ago::Date, EN), "12.11.2026", "the date is already in the user's own format");

	}

	#[test]
	fn the_missing_access_is_one_line_in_both_languages() {

		for A in [Access::Denied, Access::NotAsked, Access::Unavailable] {
			for W in [TR, EN] {
				let Line = access_line(A, W);
				assert!(!Line.is_empty() && !Line.contains('\n'), "{A:?}: {Line:?}");
			}
		}
		assert_ne!(access_line(Access::Denied, TR), access_line(Access::Unavailable, TR));
		assert_eq!(access_line(Access::Denied, EN), "Notification access is off. Allow it in Windows.");
		assert_eq!(unknown_app(EN), "Unknown app");
		for K in ["Bildirimler", "Bildirim yok", "Tümünü temizle", "Bu bildirimi kaldır", "Bu uygulamanın bildirimlerini temizle", "Bildirim ayarlarını aç"] {
			assert!(!tr_en(K).is_empty());
		}

	}

	#[test]
	fn the_panels_height_follows_what_it_shows_and_stays_between_its_limits() {

		let H = |C| height(C);
		assert_eq!(H(Content::Empty), H(Content::Loading { items: 0 }));
		assert!(H(Content::Empty) >= 190.0f32);
		assert!(H(Content::NoAccess) >= H(Content::Empty));
		assert!(H(Content::List { groups: 1, items: 1 }) > H(Content::Empty) - 1.0);
		assert!(H(Content::List { groups: 2, items: 3 }) > H(Content::List { groups: 1, items: 1 }));
		assert_eq!(H(Content::List { groups: 30, items: 90 }), 600.0f32, "a long list scrolls inside the largest panel");
		assert_eq!(H(Content::Loading { items: 4 }), H(Content::List { groups: 2, items: 4 }));
		assert!(H(Content::List { groups: 3, items: 6 }) <= 600.0f32);
		assert!(H(Content::List { groups: 1, items: 1 }) >= HEADER_H + GAP + GROUP_H + GAP + (16.0 + 4.0 + 20.0 + 2.0 + 3.0 * 16.0) + 2.0 * PAD);

	}

	#[test]
	fn the_arrows_walk_the_list_and_stop_at_its_ends() {

		let O = [5, 6, 7];
		assert_eq!(step_cursor(&O, None, true), Some(5));
		assert_eq!(step_cursor(&O, None, false), Some(7));
		assert_eq!(step_cursor(&O, Some(5), true), Some(6));
		assert_eq!(step_cursor(&O, Some(7), true), Some(7), "no wrapping");
		assert_eq!(step_cursor(&O, Some(5), false), Some(5));
		assert_eq!(step_cursor(&O, Some(7), false), Some(6));
		assert_eq!(step_cursor(&O, Some(99), true), Some(5), "a cursor that is gone starts over");
		assert_eq!(step_cursor(&[], Some(1), true), None);

	}

	#[test]
	fn the_scroll_target_counts_the_headings() {

		let List = vec![toast(1, "a", 100), toast(2, "b", 300), toast(3, "a", 200)];
		let G = group(&List);
		assert_eq!(child_index(&G, &List, 2), Some(1));
		assert_eq!(child_index(&G, &List, 3), Some(3));
		assert_eq!(child_index(&G, &List, 1), Some(4));
		assert_eq!(child_index(&G, &List, 9), None);

	}

	#[test]
	fn groups_keep_order_on_removal_and_move_to_top_on_arrival() {

		let Prev = vec![toast(1, "discord", 300), toast(2, "grok", 250), toast(3, "grok", 100), toast(4, "outlook", 200)];
		let PrevGroups = group(&Prev);
		let PrevKeys: Vec<String> = PrevGroups.iter().map(|G| fw_win::toasts::group_key(&Prev[G.items[0]])).collect();
		let PrevIds: HashSet<u32> = Prev.iter().map(|T| T.id).collect();
		assert_eq!(PrevKeys, ["discord", "grok", "outlook"]);

		let AfterRemove = vec![toast(1, "discord", 300), toast(3, "grok", 100), toast(4, "outlook", 200)];
		let Kept = keep_group_order(&PrevKeys, &PrevIds, &AfterRemove, group(&AfterRemove));
		assert_eq!(Kept.iter().map(|G| G.app_id.as_str()).collect::<Vec<_>>(), ["discord", "grok", "outlook"]);

		let AfterArrive = vec![toast(1, "discord", 300), toast(3, "grok", 100), toast(4, "outlook", 200), toast(5, "outlook", 400)];
		let Moved = keep_group_order(&PrevKeys, &PrevIds, &AfterArrive, group(&AfterArrive));
		assert_eq!(Moved.iter().map(|G| G.app_id.as_str()).collect::<Vec<_>>(), ["outlook", "discord", "grok"]);

		assert!(!is_hidden_leaving(0));
		assert!(!is_hidden_leaving(i64::from(LEAVE_MS) - 1));
		assert!(is_hidden_leaving(i64::from(LEAVE_MS)));
		assert!(LEAVE_HOLD_MS > 2000);

	}
}
