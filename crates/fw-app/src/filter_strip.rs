use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use fw_core::Location;
use fw_core::entry::{Picks, Tagged};
use fw_ui::tokens::icon;
use fw_ui::{Icon, IconName as L, h_flex};

use super::Workspace;
use crate::fluent_menu::{Item, Menu, MenuIcon};
use crate::folder_view::{RecentSize, RecentWhen};
use crate::icons::{Category, KNOWN_EXTS, category_for_ext};
use crate::t;
use crate::theme::{self, Palette};

const MODEL_EXTS: &[&str] = &[
	"glb", "gltf", "fbx", "obj", "stl", "ply", "step", "stp", "iges", "igs", "brep", "dae", "3ds", "3mf", "off", "usd", "usda", "usdc", "usdz", "abc", "wrl",
	"vrml", "blend", "drc", "splat", "spz",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileType {
	Picture,
	Video,
	Sound,
	Model,
	Document,
}

impl FileType {
	const ALL: [Self; 5] = [Self::Picture, Self::Video, Self::Sound, Self::Model, Self::Document];

	fn look(self) -> (L, &'static str) {
		match self {
			Self::Picture => (L::Image, t!("Resimler")),
			Self::Video => (L::FileVideoCamera, t!("Videolar")),
			Self::Sound => (L::Music, t!("Sesler")),
			Self::Model => (L::Package, t!("3B modeller")),
			Self::Document => (L::FileText, t!("Belgeler")),
		}
	}

	fn has(self, Ext: &str) -> bool {

		let Model = MODEL_EXTS.contains(&Ext);
		match self {
			Self::Model => Model,
			Self::Picture => !Model && category_for_ext(Ext) == Category::Image,
			Self::Video => category_for_ext(Ext) == Category::Video,
			Self::Sound => category_for_ext(Ext) == Category::Audio,
			Self::Document => !Model && matches!(category_for_ext(Ext), Category::Document | Category::Spreadsheet | Category::Pdf | Category::Text),
		}

	}
}

#[derive(Clone, Default, PartialEq, Debug)]
pub(crate) struct Choices {
	types: Vec<FileType>,
	when: RecentWhen,
	since_ms: Option<i64>,
	size: RecentSize,
	tags: Vec<u32>,
}

impl Choices {
	fn picks(&self, location: &Location, tags: &fw_core::tags::TagStore) -> Picks {

		let Exts = if self.types.is_empty() { BTreeSet::new() } else { self.exts() };
		let Tagged = (!self.tags.is_empty()).then(|| self.tagged(location, tags));
		Picks { exts: Exts, since_ms: self.since_ms, sizes: self.size.range(), tagged: Tagged }

	}

	fn tagged(&self, location: &Location, tags: &fw_core::tags::TagStore) -> Tagged {

		if let Location::Path(Dir) = location {
			let Chosen = tags.tagged_in(Dir).filter(|item| item.tags.iter().any(|Id| self.tags.contains(Id)));
			return Tagged::Names(Arc::new(Chosen.filter_map(|item| item.path.file_name().map(|N| N.to_string_lossy().to_lowercase())).collect()));
		}
		let Paths = self.tags.iter().flat_map(|Id| tags.paths_with(*Id));
		Tagged::Paths(Arc::new(Paths.map(|P| fw_core::navtree::norm(&P)).collect()))

	}

	fn exts(&self) -> BTreeSet<String> {

		let Known = KNOWN_EXTS.iter().chain(MODEL_EXTS);
		Known.filter(|E| self.types.iter().any(|t| t.has(E))).map(|E| E.to_string()).collect()

	}

	fn choose_when(&mut self, When: RecentWhen, NowMs: i64) {

		self.when = When;
		self.since_ms = When.span_ms().map(|Span| NowMs - Span);

	}
}

fn toggle<T: PartialEq>(List: &mut Vec<T>, item: T) {
	match List.iter().position(|X| *X == item) {
		Some(I) => {
			List.remove(I);
		}
		None => List.push(item),
	}
}

impl Workspace {
	fn choose(&mut self, F: impl FnOnce(&mut Choices), Cx: &mut Context<Self>) {

		self.active_tab().clone().update(Cx, |V, _| F(&mut V.choices));
		Cx.notify();

	}

	pub(super) fn apply_choices(&mut self, Cx: &mut Context<Self>) {

		let Tab = self.active_tab().clone();
		let MadeFor = {
			let V = Tab.read(Cx);
			(V.choices.clone(), V.location().clone())
		};
		if Tab.read(Cx).picks_made_for.as_ref() == Some(&MadeFor) {
			return;
		}
		let Picks = MadeFor.0.picks(&MadeFor.1, &Cx.global::<crate::tags::Tags>().0);
		Tab.update(Cx, |V, Cx| {
			V.set_picks(Picks, Cx);
			V.picks_made_for = Some(MadeFor);
		});

	}

	pub(super) fn clear_choices(&mut self, Cx: &mut Context<Self>) {

		let Views: Vec<_> = self.tabs.iter().flat_map(|t| [Some(t.left.clone()), t.right.clone()]).flatten().collect();
		for View in Views {
			View.update(Cx, |V, Cx| {
				V.choices = Choices::default();
				V.picks_made_for = None;
				V.set_picks(Picks::default(), Cx);
			});
		}

	}

	pub(super) fn render_choices(&mut self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Now = self.active_tab().read(Cx).choices.clone();
		let mut Row = h_flex().flex_wrap().gap_1().items_center();
		for (I, Kind) in FileType::ALL.into_iter().enumerate() {
			let (Sign, Name) = Kind.look();
			let On = Now.types.contains(&Kind);
			let Button = chip(("filter-type", I).into(), Name, On, P, Cx).child(Icon::new(Sign).size(icon::MD).text_color(if On { P.accent } else { P.text_secondary }));
			Row = Row.child(Button.on_click(Cx.listener(move |This, _, _, Cx| This.choose(|c| toggle(&mut c.types, Kind), Cx))));
		}
		Row = Row.child(divider(P));
		let WhenOn = Now.when != RecentWhen::Any;
		Row = Row.child(
			menu_chip("filter-when", L::CalendarDays, t!("Değiştirme tarihi"), WhenOn.then(|| Now.when.label()), P, Cx)
				.on_click(Cx.listener(|This, _, Window, Cx| This.when_menu(Window, Cx))),
		);
		let SizeOn = Now.size != RecentSize::Any;
		Row = Row.child(
			menu_chip("filter-size", L::HardDrive, t!("Boyut"), SizeOn.then(|| Now.size.label()), P, Cx).on_click(Cx.listener(|This, _, Window, Cx| This.size_menu(Window, Cx))),
		);
		let tags: Vec<_> = Cx.global::<crate::tags::Tags>().0.defs.iter().take(12usize).cloned().collect();
		if !tags.is_empty() {
			Row = Row.child(divider(P));
		}
		for Tag in tags {
			let On = Now.tags.contains(&Tag.id);
			let Dot = div().size(px(12.)).rounded_full().bg(crate::tags::color(Tag.color));
			let Id = Tag.id;
			Row = Row.child(
				chip(("filter-tag", Id as usize).into(), crate::i18n::td(&Tag.name), On, P, Cx)
					.child(Dot)
					.on_click(Cx.listener(move |This, _, _, Cx| This.choose(|c| toggle(&mut c.tags, Id), Cx))),
			);
		}
		let Clear = (Now != Choices::default()).then(|| {
			chip("filter-clear".into(), t!("Temizle"), false, P, Cx)
				.child(Icon::new(L::X).size(icon::SM).text_color(P.text_secondary))
				.on_click(Cx.listener(|This, _, _, Cx| This.choose(|c| *c = Choices::default(), Cx)))
		});
		Row.children(Clear).into_any_element()

	}

	fn when_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Now = self.active_tab().read(Cx).choices.when;
		let Me = Cx.entity().downgrade();
		let Items = RecentWhen::ALL.into_iter().map(|When| {
			let Me = Me.clone();
			Item::action(When.label(), MenuIcon::None, move |_, Cx| {
				let At = chrono::Utc::now().timestamp_millis();
				let _ = Me.update(Cx, |Ws, Cx| Ws.choose(|c| c.choose_when(When, At), Cx));
			})
			.checked(When == Now)
		});
		let menu = Menu { quick: Vec::new(), items: Items.collect() };
		crate::fluent_menu::show_context(menu, Window.mouse_position(), Window, Cx);

	}

	fn size_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Now = self.active_tab().read(Cx).choices.size;
		let Me = Cx.entity().downgrade();
		let Items = RecentSize::ALL.into_iter().map(|Size| {
			let Me = Me.clone();
			Item::action(Size.label(), MenuIcon::None, move |_, Cx| {
				let _ = Me.update(Cx, |Ws, Cx| Ws.choose(|c| c.size = Size, Cx));
			})
			.checked(Size == Now)
		});
		let menu = Menu { quick: Vec::new(), items: Items.collect() };
		crate::fluent_menu::show_context(menu, Window.mouse_position(), Window, Cx);

	}
}

fn divider(P: &Palette) -> Div {
	div().w(px(1.)).h(px(18.)).mx_1().bg(P.divider)
}

fn chip(Id: ElementId, Name: impl Into<SharedString>, On: bool, P: &Palette, Cx: &App) -> Stateful<Div> {

	let Name = Name.into();
	let Hover = P.hover;
	h_flex()
		.id(Id)
		.role(Role::Button)
		.aria_label(Name.clone())
		.h(px(28.))
		.min_w(px(28.))
		.px_1p5()
		.gap_1p5()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.border_1()
		.border_color(if On { P.accent } else { gpui::transparent_black() })
		.when(On, |D| D.bg(P.selection))
		.hover(move |D| D.bg(Hover))
		.when(!crate::fluent_menu::is_open(Cx), |D| D.tooltip(move |_, Cx| fw_ui::tooltip::text(&Name, Cx)))

}

fn menu_chip(Id: &'static str, Sign: L, Name: &'static str, Chosen: Option<&'static str>, P: &Palette, Cx: &App) -> Stateful<Div> {

	let On = Chosen.is_some();
	chip(Id.into(), Name, On, P, Cx)
		.child(Icon::new(Sign).size(icon::MD).text_color(if On { P.accent } else { P.text_secondary }))
		.when_some(Chosen, |D, Text| D.child(div().text_xs().child(Text)))
		.child(Icon::new(L::ChevronDown).size(icon::XS).text_color(P.text_tertiary))

}

#[cfg(test)]
mod tests {
	use super::{Choices, FileType};
	use crate::folder_view::{RecentSize, RecentWhen};
	use fw_core::{Entry, EntryKind, Location, entry::Filter};

	fn kept(Choices: &Choices, tags: &fw_core::tags::TagStore, Name: &str, Size: u64, Modified: i64) -> bool {

		let Filter = Filter { picks: Choices.picks(&Location::Path("C:\\a".into()), tags), ..Default::default() };
		Filter.accepts(&Entry::new(Name, EntryKind::File, Size, Modified, 0, 0))

	}

	#[test]
	fn types_add_up_and_the_other_choices_narrow() {

		let none = fw_core::tags::TagStore::default();
		let mut c = Choices { types: vec![FileType::Sound, FileType::Model], ..Default::default() };
		assert!(kept(&c, &none, "a.wav", 1, 0) && kept(&c, &none, "a.FBX", 1, 0) && kept(&c, &none, "a.step", 1, 0));
		assert!(!kept(&c, &none, "a.png", 1, 0));
		c.size = RecentSize::Large;
		assert!(!kept(&c, &none, "a.wav", 1, 0) && kept(&c, &none, "a.wav", 200 << 20, 0));
		c.choose_when(RecentWhen::Day, 100_000_000);
		assert!(!kept(&c, &none, "a.wav", 200 << 20, 1_000) && kept(&c, &none, "a.wav", 200 << 20, 99_000_000));
		c.choose_when(RecentWhen::Any, 100_000_000);
		assert!(kept(&c, &none, "a.wav", 200 << 20, 1_000));

	}

	#[test]
	fn a_tag_counts_for_the_file_in_this_folder() {

		let mut tags = fw_core::tags::TagStore::default();
		let Id = tags.add("Good", 0xFF0000);
		tags.toggle(&["C:\\a\\One.wav".into(), "C:\\b\\two.wav".into()], Id);
		let c = Choices { tags: vec![Id], ..Default::default() };
		assert!(kept(&c, &tags, "One.wav", 1, 0));
		assert!(!kept(&c, &tags, "two.wav", 1, 0));

	}

	#[test]
	fn a_tag_counts_in_every_folder_of_a_search() {

		let mut tags = fw_core::tags::TagStore::default();
		let Id = tags.add("Good", 0xFF0000);
		tags.toggle(&["C:\\a\\deep\\One.wav".into()], Id);
		let c = Choices { tags: vec![Id], ..Default::default() };
		let Picks = c.picks(&Location::Search { root: "C:\\a".into(), query: "one".into() }, &tags);
		let Paths = Picks.tagged_paths().expect("compared by path");
		assert!(Paths.contains(&fw_core::navtree::norm("c:\\A\\deep\\one.wav".as_ref())));
		assert!(!Paths.contains(&fw_core::navtree::norm("C:\\a\\other\\One.wav".as_ref())), "a file of the same name without the tag");

	}
}
