use std::path::PathBuf;

use gpui::*;
use fw_core::tags::TagStore;

use crate::t;

pub struct Tags(pub TagStore);
impl Global for Tags {}

fn path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("tags.json"))
}

pub fn load() -> Tags {
	Tags(path().map(|P| TagStore::load(&P)).unwrap_or_default())
}

pub fn under(Cx: &App, Roots: &[PathBuf]) -> Vec<PathBuf> {
	Cx.try_global::<Tags>().map(|T| T.0.under(Roots)).unwrap_or_default()
}

pub fn follow(Cx: &mut App, Moves: &[(PathBuf, PathBuf)]) {
	if !Moves.is_empty() {
		let mut Moves: Vec<&(PathBuf, PathBuf)> = Moves.iter().collect();
		Moves.sort_by_key(|(From, _)| std::cmp::Reverse(From.components().count()));
		update(Cx, |T| Moves.iter().for_each(|(From, To)| T.moved(From, To)));
	}
}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut TagStore)) {

	static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	Cx.update_global::<Tags, _>(|T, _| F(&mut T.0));
	let Snapshot = Cx.global::<Tags>().0.clone();
	let Seq = GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
	std::thread::spawn(move || {
		if GEN.load(std::sync::atomic::Ordering::SeqCst) != Seq {
			return;
		}
		if let Some(P) = path() {
			if let Err(E) = Snapshot.save(&P) {
				log::warn!("tags save: {E}");
			}
		}
	});
	Cx.refresh_windows();

}

pub fn forget_deleted(Cx: &mut App, Paths: Vec<PathBuf>) {

	let Store = &Cx.global::<Tags>().0;
	let Tagged: Vec<PathBuf> = Paths.into_iter().filter(|P| Store.holds(P)).collect();
	if Tagged.is_empty() {
		return;
	}
	Cx.spawn(async move |Cx| {
		let Gone: Vec<PathBuf> =
			Cx.background_spawn(async move { Tagged.into_iter().filter(|P| std::fs::symlink_metadata(P).is_err()).collect() }).await;
		if !Gone.is_empty() {
			let _ = Cx.update(|Cx| update(Cx, |T| T.forget(&Gone)));
		}
	})
	.detach();

}

pub fn prune_gone(Cx: &mut App) {

	let Paths = Cx.global::<Tags>().0.all_paths();
	if Paths.is_empty() {
		return;
	}
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
		let Gone: Vec<PathBuf> = Cx.background_spawn(async move { Paths.into_iter().filter(|P| is_gone(P)).collect() }).await;
		if !Gone.is_empty() {
			log::info!("tags: {} tagged item(s) no longer on the disk were forgotten", Gone.len());
			let _ = Cx.update(|Cx| update(Cx, |T| T.forget(&Gone)));
		}
	})
	.detach();

}

fn is_gone(P: &std::path::Path) -> bool {

	let S = P.to_string_lossy();
	if S.starts_with("\\\\") || S.starts_with("//") || fw_win::drives::is_network_path(P) {
		return false;
	}
	let Root: PathBuf = P.components().take(2).collect();
	Root.exists() && std::fs::symlink_metadata(P).is_err()

}

pub fn color(C: u32) -> Hsla {
	rgb(C).into()
}

pub fn first_color(Path: &std::path::Path, Cx: &App) -> Option<Hsla> {
	Cx.global::<Tags>().0.first_color(Path).map(color)
}

pub fn corner_dot(TagColor: Hsla, Ring: Hsla) -> Div {
	div()
		.absolute()
		.top(px(-2.))
		.right(px(-2.))
		.size(px(7.))
		.rounded_full()
		.bg(TagColor)
		.border_1()
		.border_color(Ring)
}

pub fn menu_items(Paths: &[PathBuf], Cx: &App) -> Vec<crate::fluent_menu::Item> {

	use crate::fluent_menu::{Item, MenuIcon};
	let Store = &Cx.global::<Tags>().0;
	Store
		.defs
		.iter()
		.map(|D| {
			let All = !Paths.is_empty() && Paths.iter().all(|P| Store.has(P, D.id));
			let (Paths, Id) = (Paths.to_vec(), D.id);
			Item::action(crate::i18n::td(&D.name), MenuIcon::Dot(color(D.color)), move |_, Cx| {
				update(Cx, |T| T.toggle(&Paths, Id));
			})
			.checked(All)
		})
		.collect()

}

pub(crate) const COLORS: [(&str, u32); 8] = [
	("Kırmızı", 0xFF453A),
	("Turuncu", 0xFF9F0A),
	("Sarı", 0xFFD60A),
	("Yeşil", 0x30D158),
	("Turkuaz", 0x40C8E0),
	("Mavi", 0x0A84FF),
	("Mor", 0xBF5AF2),
	("Gri", 0x8E8E93),
];

pub fn name_dialog(Existing: Option<(u32, String)>, Done: impl Fn(&mut App) + 'static, Window: &mut Window, Cx: &mut App) {

	let Title = if Existing.is_some() { t!("Etiketi yeniden adlandır") } else { t!("Yeni etiket") };
	let Initial = Existing.as_ref().map(|E| E.1.clone()).unwrap_or_default();
	crate::prompt::show(
		Title,
		None,
		Some((Initial, t!("Etiket adı").to_string())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |value, _, Cx| {
				let name = value.unwrap_or_default().trim().to_string();
				if name.is_empty() {
					return Err(t!("Bir ad yazın").to_string());
				}
				match &Existing {
					Some((_, shown)) if *shown == name => {}
					Some((id, _)) => update(Cx, |t| t.rename(*id, &name)),
					None => {
						update(Cx, |t| {
							t.add(&name, COLORS[t.defs.len() % COLORS.len()].1);
						});
						Done(Cx);
					}
				}
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

pub fn delete_dialog(Id: u32, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Etiket silinsin mi?"),
		Some(t!("Etiket tüm öğelerden kaldırılır. Dosyalar silinmez.").to_string()),
		None,
		vec![
			crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				update(Cx, |t| t.remove(Id));
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	)
}

pub fn color_items(Id: u32, Now: u32) -> Vec<crate::fluent_menu::Item> {

	use crate::fluent_menu::{Item, MenuIcon};
	COLORS
		.iter()
		.map(|(N, C)| {
			let C = *C;
			Item::action(crate::i18n::t(N), MenuIcon::Dot(color(C)), move |_, Cx| update(Cx, |T| T.recolor(Id, C))).checked(C == Now)
		})
		.chain([
			Item::Separator,
			Item::action(t!("Kendi rengim…"), MenuIcon::Lucide(fw_ui::IconName::Palette), move |Window, Cx| tag_color_dialog(Id, Now, Window, Cx))
				.checked(own_tag_color(Now)),
		])
		.collect()

}

pub(crate) fn own_tag_color(Color: u32) -> bool {
	COLORS.iter().all(|(_, C)| *C != Color)
}

fn tag_color_dialog(Id: u32, Color: u32, Window: &mut gpui::Window, Cx: &mut gpui::App) {
	crate::prompt::show(
		t!("Etiket rengi"),
		Some(t!("Rengi #RRGGBB biçiminde yazın, örneğin #F7630C.").to_string()),
		Some((fw_win::accent::to_hex(Color), "#F7630C".to_string())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let text = crate::settings_view::accent_answer(&text.unwrap_or_default())?;
				if let Some(c) = fw_win::accent::parse_hex(&text) {
					update(Cx, |t| t.recolor(Id, c));
				}
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);
}

pub fn sidebar_menu(Id: u32, Store: &TagStore) -> Option<Vec<crate::fluent_menu::Item>> {

	use crate::fluent_menu::{Item, MenuIcon};
	use fw_ui::IconName as L;
	let Def = Store.def(Id)?;
	let (Shown, Now) = (crate::i18n::td(&Def.name), Def.color);
	Some(vec![
		Item::action(t!("Yeniden adlandır"), MenuIcon::Lucide(L::Pencil), move |window, cx| {
			name_dialog(Some((Id, Shown.to_string())), |_| {}, window, cx)
		}),
		Item::sub(t!("Renk"), MenuIcon::Dot(color(Now)), color_items(Id, Now)),
		Item::Separator,
		Item::action(t!("Sil"), MenuIcon::Lucide(L::Trash), move |window, cx| delete_dialog(Id, window, cx)),
	])

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
	And,
	Or,
	Not,
}

pub fn parse_query(Text: &str) -> Vec<(Join, String)> {

	let mut Out: Vec<(Join, String)> = Vec::new();
	let mut Join = Join::Or;
	let mut Name = String::new();
	let Flush = |Join: Join, Name: &mut String, Out: &mut Vec<(Join, String)>| {
		if !Name.is_empty() {
			Out.push((Join, std::mem::take(Name)));
		}
	};
	for Word in Text.split_whitespace() {
		let Op = match Word {
			"and" | "ve" | "&" | "&&" => Some(Join::And),
			"or" | "veya" | "|" | "||" => Some(Join::Or),
			"not" | "değil" | "degil" | "!" => Some(Join::Not),
			_ => None,
		};
		match Op {
			Some(Op) => {
				Flush(Join, &mut Name, &mut Out);
				Join = Op;
			}
			None => {
				if !Name.is_empty() {
					Name.push(' ');
				}
				Name.push_str(Word);
			}
		}
	}
	Flush(Join, &mut Name, &mut Out);
	Out

}

pub fn eval_query(Terms: &[(Join, String)], With: &dyn Fn(&str) -> Vec<PathBuf>, All: &dyn Fn() -> Vec<PathBuf>) -> Vec<PathBuf> {

	use std::collections::BTreeSet;
	let mut Set: BTreeSet<PathBuf> = BTreeSet::new();
	for (I, (Join, Name)) in Terms.iter().enumerate() {
		let Tagged: BTreeSet<PathBuf> = With(Name).into_iter().collect();
		match Join {
			Join::Or => Set.extend(Tagged),
			Join::And => Set.retain(|P| Tagged.contains(P)),
			Join::Not => {
				if I == 0 {
					Set = All().into_iter().collect();
				}
				Set.retain(|P| !Tagged.contains(P));
			}
		}
	}
	Set.into_iter().collect()

}

#[cfg(test)]
mod tests {
	use super::{Join, eval_query, parse_query};
	use std::path::PathBuf;

	#[test]
	fn tag_queries_with_and_or_not() {

		assert_eq!(parse_query("kırmızı"), vec![(Join::Or, "kırmızı".into())]);
		assert_eq!(parse_query("kırmızı and iş dosyası"), vec![(Join::Or, "kırmızı".into()), (Join::And, "iş dosyası".into())]);
		assert_eq!(parse_query("kırmızı veya mavi değil bitti"), vec![(Join::Or, "kırmızı".into()), (Join::Or, "mavi".into()), (Join::Not, "bitti".into())]);
		assert_eq!(parse_query("not bitti"), vec![(Join::Not, "bitti".into())]);
		assert_eq!(parse_query("  "), vec![]);

		let P = |S: &str| PathBuf::from(S);
		let With = |Name: &str| -> Vec<PathBuf> {
			match Name {
				"kırmızı" => vec![P("a"), P("b")],
				"mavi" => vec![P("b"), P("c")],
				"bitti" => vec![P("c")],
				_ => Vec::new(),
			}
		};
		let All = || vec![P("a"), P("b"), P("c")];
		let Run = |Q: &str| eval_query(&parse_query(Q), &With, &All);
		assert_eq!(Run("kırmızı"), vec![P("a"), P("b")]);
		assert_eq!(Run("kırmızı and mavi"), vec![P("b")]);
		assert_eq!(Run("kırmızı or mavi"), vec![P("a"), P("b"), P("c")]);
		assert_eq!(Run("kırmızı or mavi not bitti"), vec![P("a"), P("b")]);
		assert_eq!(Run("not kırmızı"), vec![P("c")]);
		assert!(Run("kırmızı and yok").is_empty());
		assert_eq!(Run("kırmızı or yok"), vec![P("a"), P("b")]);

	}
}

#[cfg(test)]
mod sidebar_tests {
	use super::{COLORS, sidebar_menu};
	use crate::fluent_menu::{Item, Sub};
	use fw_core::tags::TagStore;

	#[test]
	fn a_tag_in_the_sidebar_has_its_own_menu() {

		let mut Store = TagStore::default();
		let Id = Store.add("iş", COLORS[2].1);
		let Menu = sidebar_menu(Id, &Store).unwrap();
		assert!(matches!(&Menu[..], [Item::Action { .. }, Item::Sub { .. }, Item::Separator, Item::Action { .. }]));
		let Item::Sub { items: Sub::Items(Colors), .. } = &Menu[1] else { panic!("the colours are a submenu") };
		let Ticked: Vec<usize> = Colors.iter().enumerate().filter(|(_, I)| matches!(I, Item::Action { checked: true, .. })).map(|(N, _)| N).collect();
		assert_eq!((Colors.len(), Ticked), (COLORS.len() + 2, vec![2]));
		Store.remove(Id);
		assert!(sidebar_menu(Id, &Store).is_none());

	}
}

#[cfg(test)]
mod prune_tests {
	use super::is_gone;

	#[test]
	fn only_an_item_missing_from_a_present_drive_is_gone() {

		let Dir = std::env::temp_dir().join(format!("fw-tags-prune-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("etiketli.txt");
		std::fs::write(&File, b"x").unwrap();
		assert!(!is_gone(&File));
		std::fs::remove_file(&File).unwrap();
		assert!(is_gone(&File));
		assert!(!is_gone(std::path::Path::new(r"\\server\share\yok.txt")));
		let Absent = ('D'..='Z').map(|L| format!("{L}:\\")).find(|R| !std::path::Path::new(R).exists());
		if let Some(Root) = Absent {
			assert!(!is_gone(&std::path::Path::new(&Root).join("yok.txt")), "an unplugged drive keeps its tags");
		}
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}
