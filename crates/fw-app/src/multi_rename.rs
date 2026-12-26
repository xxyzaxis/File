use fw_ui::input::{InputEvent, InputState};
use gpui::*;
use fw_core::rename::{self, RenameError};

use crate::folder_view::{FolderView, RenameInput};
use crate::t;

pub struct Item {
	pub ei: u32,
	pub old: String,
	pub text: String,
	pub hidden_ext: Option<String>,
	shown_ext: String,
}

pub struct Multi {
	pub lead: u32,
	pub items: Vec<Item>,
	before: String,
	tokens: bool,
}

impl Multi {
	pub fn shown_named(&self, Old: &str, ModifiedMs: i64, CreatedMs: i64) -> Option<String> {

		let Ei = self.items.iter().find(|I| I.old == Old)?.ei;
		self.shown(Ei, ModifiedMs, CreatedMs)

	}

	pub fn shown(&self, Ei: u32, ModifiedMs: i64, CreatedMs: i64) -> Option<String> {

		let K = self.items.iter().position(|I| I.ei == Ei)?;
		let Text = &self.items[K].text;
		Some(if self.tokens { rename::fill_tokens(Text, K as i64 + 1, ModifiedMs, CreatedMs) } else { Text.clone() })

	}
}

#[derive(Clone, Copy)]
enum Token {
	Number,
	Today,
	Created,
	Modified,
}

impl FolderView {
	pub(crate) fn begin_multi_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		if self.shell_read_only(Cx) {
			return false;
		}
		let Order: Vec<u32> = self.visible.iter().copied().filter(|Ei| self.selected.contains(Ei)).collect();
		if Order.len() < 2 {
			return false;
		}
		let Some(Dir) = self.parent_of(Order[0]).map(|D| D.to_path_buf()) else { return false };
		if fw_win::ftp::is_remote(&Dir)
			|| Order.iter().any(|&Ei| self.parent_of(Ei) != Some(Dir.as_path()))
			|| crate::archive_view::split_inside(&Dir.join(&*self.entry(Order[0]).name)).is_some()
		{
			return false;
		}
		let Lead = self.cursor_entry().filter(|Ei| Order.contains(Ei)).unwrap_or(Order[0]);
		let Items: Vec<Item> = Order
			.iter()
			.map(|&Ei| {
				let HiddenExt = self.hidden_extension(Ei, Cx);
				let Name = self.entry(Ei).name.to_string();
				let Text = match &HiddenExt {
					Some(Ext) => Name[..Name.len() - Ext.len()].to_string(),
					None => Name,
				};
				let E = self.entry(Ei);
				let ShownExt = if E.is_dir() || HiddenExt.is_some() { String::new() } else { E.name[E.stem_len()..].to_string() };
				Item { ei: Ei, old: E.name.to_string(), text: Text, hidden_ext: HiddenExt, shown_ext: ShownExt }
			})
			.collect();
		let LeadText = Items.iter().find(|I| I.ei == Lead).map(|I| I.text.clone()).unwrap_or_default();
		let E = self.entry(Lead);
		let At = if E.is_dir() || self.hidden_extension(Lead, Cx).is_some() { LeadText.len() } else { E.stem_len().min(LeadText.len()) };
		let (LeadShown, NameAt) = crate::rtl::edit_text(&LeadText);
		let (Input, Sub) = if self.uses_multiline_rename() {
			let MaxRows = self.grid_rename_max_rows();
			let Inp = Cx.new(|Cx| crate::text_menu::rename_area(LeadShown.clone(), MaxRows, Window, Cx));
			let Sub = Cx.subscribe_in(&Inp, Window, |This, State, Ev: &InputEvent, Window, Cx| match Ev {
				InputEvent::Change => {
					crate::rtl::keep_edit_isolate(State, Window, Cx);
					This.multi_sync(Cx);
				}
				InputEvent::PressEnter { .. } => This.commit_multi_rename(Window, Cx),
				InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_multi_rename(Window, Cx),
				_ => {}
			});
			(RenameInput::Multi(Inp), Sub)
		} else {
			let Inp = Cx.new(|Cx| InputState::new(Window, Cx).default_value(LeadShown.clone()));
			let Sub = Cx.subscribe_in(&Inp, Window, |This, State, Ev: &InputEvent, Window, Cx| match Ev {
				InputEvent::Change => {
					crate::rtl::keep_edit_isolate(State, Window, Cx);
					This.multi_sync(Cx);
				}
				InputEvent::PressEnter { .. } => This.commit_multi_rename(Window, Cx),
				InputEvent::Blur if !crate::fluent_menu::is_open(Cx) => This.commit_multi_rename(Window, Cx),
				_ => {}
			});
			(RenameInput::Single(Inp), Sub)
		};
		Input.set_context_menu_enabled(false, Cx);
		Input.focus(Window, Cx);
		if Cx.global::<crate::settings::Settings>().rename_several_select_all {
			Input.set_selected_range(NameAt..NameAt + At, Cx);
		} else {
			Input.set_selected_range(NameAt + At..NameAt + At, Cx);
		}
		self.set_renaming(Some((Lead, Input)), Some(Sub));
		self.multi = Some(Multi { lead: Lead, items: Items, before: LeadText, tokens: false });
		Cx.notify();
		true

	}

	fn multi_sync(&mut self, Cx: &mut Context<Self>) {

		let Own = |Text: &str| crate::rtl::strip_edit_marks(&crate::folder_view::strip_rename_newlines(Text));
		let Some((Now, Replaced)) = self.renaming.as_ref().map(|(_, I)| (Own(&I.value(Cx)), I.replaced(Cx).map(|T| Own(&T)))) else { return };
		let Some(M) = self.multi.as_mut() else { return };
		if Now == M.before {
			return;
		}
		let LeadExt = M.items.iter().find(|I| I.ei == M.lead).map(|I| I.shown_ext.clone()).unwrap_or_default();
		for It in &mut M.items {
			It.text = if It.ei == M.lead { Now.clone() } else { rename::carry_edit(&It.text, &It.shown_ext, &M.before, &Now, &LeadExt, Replaced.as_deref()) };
		}
		M.before = Now;
		Cx.notify();

	}

	pub(crate) fn multi_rename_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item as MenuItem, Menu, MenuIcon};
		use fw_ui::IconName as L;
		let Me = Cx.entity().downgrade();
		let Row = |Label: &'static str, Icon: L, Token: Token| {
			let Me = Me.clone();
			MenuItem::action(crate::i18n::t(Label), MenuIcon::Lucide(Icon), move |Window, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.multi_insert(Token, Window, Cx));
			})
		};
		let Items = vec![
			Row("Sıra numarası ekle", L::Hash, Token::Number),
			Row("Bugünün tarihini ekle", L::Calendar, Token::Today),
			Row("Oluşturma tarihini ekle", L::CalendarPlus, Token::Created),
			Row("Değiştirme tarihini ekle", L::CalendarClock, Token::Modified),
		];
		crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn multi_insert(&mut self, Token: Token, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Count) = self.multi.as_ref().map(|M| M.items.len()) else { return };
		let Some(Input) = self.renaming.as_ref().map(|(_, I)| I.clone()) else { return };
		let Text = match Token {
			Token::Number => format!("{{n:0{}}}", Count.to_string().len().max(2)),
			Token::Today => "{today}".to_string(),
			Token::Created => "{created}".to_string(),
			Token::Modified => "{date}".to_string(),
		};
		Input.focus(Window, Cx);
		Input.insert(Text, Window, Cx);
		if let Some(M) = self.multi.as_mut() {
			M.tokens = true;
		}
		self.multi_sync(Cx);

	}

	pub(crate) fn commit_multi_rename(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.multi_sync(Cx);
		let Some(M) = self.multi.take() else { return };
		self.set_renaming(None, None);
		Window.focus(&self.focus, Cx);
		let Some(Dir) = self.parent_of(M.lead).map(|D| D.to_path_buf()) else { return };
		let Fix = Cx.global::<crate::settings::Settings>().fix_name_characters;
		let mut Pairs: Vec<(String, String)> = Vec::new();
		let mut Problems: Vec<String> = Vec::new();
		for It in &M.items {
			let E = self.entry(It.ei);
			let Old = E.name.to_string();
			let Shown = M.shown(It.ei, E.modified_ms, E.created_ms).unwrap_or_default();
			let mut Text = Shown.trim().to_string();
			if Fix {
				Text = rename::tidy_name(&Text);
			}
			let New = match &It.hidden_ext {
				Some(Ext) if !Text.is_empty() => format!("{Text}{Ext}"),
				_ => Text,
			};
			if let Err(Failure) = rename::validate(&New) {
				Problems.push(format!("{Old} → {New}: {}", crate::i18n::td(&Failure.to_string())));
			}
			Pairs.push((Old, New));
		}
		let Lower = |S: &str| S.to_lowercase();
		let Olds: std::collections::HashSet<String> = Pairs.iter().map(|(O, _)| Lower(O)).collect();
		let News: Vec<String> = Pairs.iter().map(|(_, N)| N.clone()).collect();
		let Style = Cx.global::<crate::settings::Settings>().same_name_number;
		if let Some(Numbered) = rename::number_same_names(&News, |N| Style.text(N), |N| !Olds.contains(&Lower(N)) && Dir.join(N).exists()) {
			Problems.clear();
			for ((Old, New), N) in Pairs.iter_mut().zip(Numbered) {
				*New = N;
				if let Err(Failure) = rename::validate(New) {
					Problems.push(format!("{Old} → {New}: {}", crate::i18n::td(&Failure.to_string())));
				}
			}
		}
		let mut Seen = std::collections::HashSet::new();
		for (Old, New) in &Pairs {
			if New.is_empty() {
				continue;
			}
			if !Seen.insert(Lower(New)) {
				Problems.push(format!("{Old} → {New}: {}", crate::i18n::td(&RenameError::Duplicate.to_string())));
			} else if !Olds.contains(&Lower(New)) && Dir.join(New).exists() {
				Problems.push(format!("{Old} → {New}: {}", crate::i18n::td(&RenameError::Exists.to_string())));
			}
		}
		Pairs.retain(|(O, N)| O != N);
		if !Problems.is_empty() {
			Problems.dedup();
			let More = Problems.len().saturating_sub(8);
			let mut Msg = Problems.into_iter().take(8).collect::<Vec<_>>().join("\n");
			if More > 0 {
				Msg.push_str(&format!("\n… +{More}"));
			}
			Msg.push_str("\n\n");
			Msg.push_str(t!("Hiçbir öğe yeniden adlandırılmadı."));
			crate::prompt::notice(t!("Yeniden adlandır").to_string(), Msg, Window, Cx);
			Cx.notify();
			return;
		}
		if Pairs.is_empty() {
			Cx.notify();
			return;
		}
		let Names: Vec<String> = Pairs.iter().map(|(_, N)| N.clone()).collect();
		self.select_when_listed(Names, Cx);
		let Work = Cx.background_spawn(async move { crate::bulk_rename::run_plan(&Dir, &Pairs) });
		Cx.spawn_in(Window, async move |_, Cx| {
			let Errors = Work.await;
			if !Errors.is_empty() {
				let _ = Cx.update(|Window, Cx| {
					crate::prompt::notice(t!("Yeniden adlandır").to_string(), Errors.join("\n"), Window, Cx);
				});
			}
		})
		.detach();
		Cx.notify();

	}

	pub(crate) fn row_label(&self, E: &fw_core::Entry, Ext: crate::folder_view::ExtDisplay, Renamed: Option<&(std::sync::Arc<str>, std::sync::Arc<str>)>) -> String {
		self.multi
			.as_ref()
			.and_then(|M| M.shown_named(&E.name, E.modified_ms, E.created_ms))
			.unwrap_or_else(|| crate::folder_view::row_name(E, Ext, Renamed))
	}

	pub(crate) fn cancel_multi_rename(&mut self) {
		self.multi = None;
	}

	pub(crate) fn rebind_multi_after_swap(&mut self) {

		let Some(M) = self.multi.as_mut() else { return };
		if !rebind_multi_indices(M, &self.entries) {
			self.multi = None;
			self.set_renaming(None, None);
		}

	}
}

fn rebind_multi_indices(M: &mut Multi, Entries: &[fw_core::Entry]) -> bool {

	let LeadOld = M.items.iter().find(|I| I.ei == M.lead).map(|I| I.old.as_str());
	let Some(LeadIdx) = LeadOld.and_then(|N| Entries.iter().position(|E| E.name.as_ref() == N)) else {
		return false;
	};
	let mut NewEis = Vec::with_capacity(M.items.len());
	for It in &M.items {
		let Some(Idx) = Entries.iter().position(|E| E.name.as_ref() == It.old.as_str()) else {
			return false;
		};
		NewEis.push(Idx as u32);
	}
	for (It, Ei) in M.items.iter_mut().zip(NewEis) {
		It.ei = Ei;
	}
	M.lead = LeadIdx as u32;
	true

}

#[cfg(test)]
mod tests {
	use fw_core::{Entry, EntryKind};

	use super::{Item, Multi, rebind_multi_indices};

	fn entry(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 0, 0, 0, 0)
	}

	#[test]
	fn rebind_multi_indices_updates_on_reorder_and_cancels_on_delete() {

		let mut M = Multi {
			lead: 0,
			items: vec![
				Item { ei: 0, old: "a.txt".into(), text: "x".into(), hidden_ext: None, shown_ext: ".txt".into() },
				Item { ei: 1, old: "b.txt".into(), text: "y".into(), hidden_ext: None, shown_ext: ".txt".into() },
			],
			before: "x".into(),
			tokens: false,
		};
		let Reordered = vec![entry("other.txt"), entry("b.txt"), entry("a.txt")];
		assert!(rebind_multi_indices(&mut M, &Reordered));
		assert_eq!(M.lead, 2);
		assert_eq!(M.items[0].ei, 2);
		assert_eq!(M.items[1].ei, 1);

		let Deleted = vec![entry("other.txt"), entry("a.txt")];
		assert!(!rebind_multi_indices(&mut M, &Deleted));

	}
}
