use std::path::PathBuf;
use std::sync::Arc;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_core::treemap::{Rect, squarify};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::diskusage::{DiskScan, DiskTree, Metric};

use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::icons;
use crate::t;
use crate::theme::{self, Palette};

#[derive(Clone)]
struct ListResize;
struct ListGhost;
impl Render for ListGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

const NEST_MIN: (f32, f32) = (70., 46.);

pub fn title(Root: &std::path::Path) -> String {
	format!("{} — {}", t!("Disk kullanımı"), fw_core::history::display_name(Root))
}

pub enum DiskEvent {
	ShowInFolder(PathBuf),
	OpenInNewTab(PathBuf),
	Delete(Vec<PathBuf>),
}

impl EventEmitter<DiskEvent> for DiskUsageView {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
	Usage,
	Duplicates,
}

struct Cell {
	id: u32,
	rect: Rect,
	head: bool,
	nested: bool,
}

pub struct DiskUsageView {
	root: PathBuf,
	scan: Option<DiskScan>,
	progress: (u64, u64),
	tree: Option<Arc<DiskTree>>,
	tab: Tab,
	dupes: Option<Entity<crate::disk_dupes::DupesView>>,
	_dupes_sub: Option<Subscription>,
	cur: u32,
	metric: Metric,
	kids: Vec<u32>,
	selected: Vec<u32>,
	anchor: Option<u32>,
	hover: Option<u32>,
	list_width: Option<f32>,
	area: Size<Pixels>,
	cells: Option<((u32, Metric, i32, i32), Vec<Cell>)>,
	started: std::time::Instant,
	ahead: Vec<u32>,
	reopen: Option<PathBuf>,
	_poll: Option<Task<()>>,
}

impl DiskUsageView {
	pub fn new(Root: PathBuf, Cx: &mut Context<Self>) -> Self {

		let mut This = Self {
			scan: Some(DiskScan::start_with(Root.clone(), crate::admin_helper::fast_tree)),
			root: Root,
			progress: (0, 0),
			tree: None,
			tab: Tab::Usage,
			dupes: None,
			_dupes_sub: None,
			cur: 0,
			metric: Metric::Logical,
			kids: Vec::new(),
			selected: Vec::new(),
			anchor: None,
			hover: None,
			list_width: None,
			area: size(px(600.), px(400.)),
			cells: None,
			started: std::time::Instant::now(),
			ahead: Vec::new(),
			reopen: None,
			_poll: None,
		};
		This.poll(Cx);
		This

	}

	pub fn rescan(&mut self, Cx: &mut Context<Self>) {

		if self.scan.is_some() {
			return;
		}
		self.reopen = self.tree.as_ref().map(|T| T.path(self.cur));
		self.scan = Some(DiskScan::start_with(self.root.clone(), crate::admin_helper::fast_tree));
		self.tree = None;
		self.progress = (0, 0);
		self.cur = 0;
		self.kids.clear();
		self.selected.clear();
		self.hover = None;
		self.cells = None;
		self.ahead.clear();
		self.started = std::time::Instant::now();
		self.poll(Cx);
		Cx.notify();

	}

	pub fn root(&self) -> &std::path::Path {
		&self.root
	}

	fn poll(&mut self, Cx: &mut Context<Self>) {
		self._poll = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
				let Ok(Done) = This.update(Cx, |V, Cx| {
					let Some(Scan) = &V.scan else { return true };
					V.progress = Scan.progress();
					if let Some(T) = Scan.take() {
						V.cur = V.reopen.take().and_then(|P| T.find(&P)).unwrap_or(0);
						V.tree = Some(Arc::new(T));
						V.scan = None;
						V.refresh_kids();
						Cx.notify();
						return true;
					}
					Cx.notify();
					false
				}) else {
					return;
				};
				if Done {
					return;
				}
			}
		}));
	}

	pub(crate) fn search_target(&self) -> Option<(Arc<DiskTree>, u32, PathBuf)> {

		let T = self.tree.as_ref()?;
		Some((T.clone(), self.cur, T.path(self.cur)))

	}

	fn set_tab(&mut self, Tab: Tab, Cx: &mut Context<Self>) {

		if Tab == Tab::Duplicates && self.dupes.is_none() {
			let Me = Cx.entity().downgrade();
			let View = Cx.new(|_| crate::disk_dupes::DupesView::new(Me));
			self._dupes_sub = Some(Cx.subscribe(&View, |_, _, Ev: &DiskEvent, Cx| match Ev {
				DiskEvent::ShowInFolder(P) => Cx.emit(DiskEvent::ShowInFolder(P.clone())),
				DiskEvent::OpenInNewTab(P) => Cx.emit(DiskEvent::OpenInNewTab(P.clone())),
				DiskEvent::Delete(P) => Cx.emit(DiskEvent::Delete(P.clone())),
			}));
			self.dupes = Some(View);
		}
		self.tab = Tab;
		Cx.notify();

	}

	fn refresh_kids(&mut self) {

		self.cells = None;
		self.kids = self.tree.as_ref().map(|T| T.sorted_children(self.cur, self.metric)).unwrap_or_default();

	}

	fn go(&mut self, Id: u32, Cx: &mut Context<Self>) {

		self.ahead.clear();
		self.cur = Id;
		self.selected.clear();
		self.anchor = None;
		self.refresh_kids();
		Cx.notify();

	}

	fn up(&mut self, Cx: &mut Context<Self>) {
		if let Some(P) = self.tree.as_ref().and_then(|T| T.parent(self.cur)) {
			let From = self.cur;
			self.go(P, Cx);
			self.selected = vec![From];
		}
	}

	pub(crate) fn can_back(&self) -> bool {
		self.tree.as_ref().and_then(|T| T.parent(self.cur)).is_some()
	}

	pub(crate) fn can_forward(&self) -> bool {
		self.ahead.last().is_some_and(|&Next| self.tree.as_ref().and_then(|T| T.parent(Next)) == Some(self.cur))
	}

	pub(crate) fn back(&mut self, Cx: &mut Context<Self>) {

		let From = self.cur;
		let mut Ahead = std::mem::take(&mut self.ahead);
		self.up(Cx);
		if self.cur != From {
			Ahead.push(From);
		}
		self.ahead = Ahead;

	}

	pub(crate) fn forward(&mut self, Cx: &mut Context<Self>) {

		let Some(&Next) = self.ahead.last() else { return };
		if self.tree.as_ref().and_then(|T| T.parent(Next)) != Some(self.cur) {
			self.ahead.clear();
			return;
		}
		let mut Ahead = std::mem::take(&mut self.ahead);
		Ahead.pop();
		self.go(Next, Cx);
		self.ahead = Ahead;

	}

	fn set_metric(&mut self, M: Metric, Cx: &mut Context<Self>) {
		if self.metric != M {
			self.metric = M;
			self.refresh_kids();
			Cx.notify();
		}
	}

	fn activate(&mut self, Id: u32, Clicks: usize, Cx: &mut Context<Self>) {

		let Some(T) = &self.tree else { return };
		if T.is_dir(Id) {
			self.go(Id, Cx);
		} else if Clicks >= 2 {
			crate::folder_view::open_in_background(T.path(Id), Cx);
		} else {
			self.selected = vec![Id];
			self.anchor = Some(Id);
			Cx.notify();
		}

	}

	fn click(&mut self, Id: u32, Ev: &ClickEvent, Cx: &mut Context<Self>) {

		let M = Ev.modifiers();
		if M.control {
			self.toggle(Id, Cx);
		} else if M.shift {
			let At = |Of: u32| self.kids.iter().position(|&K| K == Of);
			match (self.anchor.and_then(At), At(Id)) {
				(Some(A), Some(B)) => {
					self.selected = self.kids[A.min(B)..=A.max(B)].to_vec();
					Cx.notify();
				}
				_ => self.toggle(Id, Cx),
			}
		} else {
			self.activate(Id, Ev.click_count(), Cx);
		}

	}

	fn toggle(&mut self, Id: u32, Cx: &mut Context<Self>) {

		match self.selected.iter().position(|&S| S == Id) {
			Some(I) => {
				self.selected.remove(I);
			}
			None => self.selected.push(Id),
		}
		self.anchor = Some(Id);
		Cx.notify();

	}

	pub(crate) fn select_all(&mut self, Cx: &mut Context<Self>) {

		if self.tab != Tab::Usage {
			return;
		}
		self.selected = self.kids.iter().take(400usize).copied().collect();
		Cx.notify();

	}

	fn select_none(&mut self, Cx: &mut Context<Self>) {

		self.selected.clear();
		Cx.notify();

	}

	fn picked(&self) -> Vec<u32> {

		let Some(T) = &self.tree else { return Vec::new() };
		self.selected.iter().copied().filter(|&Id| !self.selected.iter().any(|&Other| Other != Id && T.lies_in(Id, Other))).collect()

	}

	fn show_in_folder(&mut self, Id: u32, Cx: &mut Context<Self>) {
		if let Some(T) = &self.tree {
			Cx.emit(DiskEvent::ShowInFolder(T.path(Id)));
		}
	}

	fn open_in_new_tab(&mut self, Id: u32, Cx: &mut Context<Self>) {
		if let Some(T) = &self.tree
			&& T.is_dir(Id)
		{
			Cx.emit(DiskEvent::OpenInNewTab(T.path(Id)));
		}
	}

	pub(crate) fn selected_paths(&self) -> Vec<PathBuf> {

		let Some(T) = self.tree.as_ref().filter(|_| self.tab == Tab::Usage) else { return Vec::new() };
		self.picked().into_iter().map(|Id| T.path(Id)).collect()

	}

	fn drop_gone(&mut self, Gone: &[PathBuf], Cx: &mut Context<Self>) {

		let Some(Tree) = self.tree.as_mut() else { return };
		let Ids: Vec<u32> = Gone.iter().filter_map(|P| Tree.find(P)).filter(|&Id| Id != 0).collect();
		if Ids.is_empty() {
			return;
		}
		let T = Arc::make_mut(Tree);
		for Id in Ids {
			if T.lies_in(self.cur, Id) {
				self.cur = T.parent(Id).unwrap_or(0);
			}
			T.remove(Id);
		}
		self.ahead.clear();
		self.selected.clear();
		self.anchor = None;
		self.hover = None;
		self.refresh_kids();
		Cx.notify();

	}

	fn context_menu(&mut self, Id: u32, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(T) = &self.tree else { return };
		let IsDir = T.is_dir(Id);
		if !self.selected.contains(&Id) {
			self.selected = vec![Id];
			self.anchor = Some(Id);
		}
		Cx.notify();
		let Me = Cx.entity().downgrade();
		let mut Items = Vec::new();
		{
			let Me = Me.clone();
			let Label = if IsDir { t!("Bu klasöre git") } else { t!("Aç") };
			Items.push(Item::action(Label, MenuIcon::Lucide(if IsDir { L::FolderOpen } else { L::SquareArrowOutUpRight }), move |_, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.activate(Id, 2, Cx));
			}));
		}
		if IsDir {
			let Me = Me.clone();
			Items.push(Item::action(t!("Yeni sekmede aç"), MenuIcon::Lucide(L::SquarePlus), move |_, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.open_in_new_tab(Id, Cx));
			}));
		}
		Items.push(Item::action(t!("Klasörde göster"), MenuIcon::Lucide(L::FolderSearch), {
			let Me = Me.clone();
			move |_, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.show_in_folder(Id, Cx));
			}
		}));
		Items.push(Item::Separator);
		let Delete = Item::action(t!("Sil"), MenuIcon::Lucide(L::Trash), move |_, Cx| {
			let _ = Me.update(Cx, |V, Cx| Cx.emit(DiskEvent::Delete(V.selected_paths())));
		});
		Items.push(Delete.hint("Del"));
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn layout(&mut self, W: f32, H: f32) -> &[Cell] {

		let Key = (self.cur, self.metric, W as i32, H as i32);
		if self.cells.as_ref().is_none_or(|(K, _)| *K != Key) {
			let Cells = self.tree.as_ref().map(|T| build_cells(T, self.metric, &self.kids, W, H)).unwrap_or_default();
			self.cells = Some((Key, Cells));
		}
		self.cells.as_ref().map(|(_, C)| C.as_slice()).unwrap_or(&[])

	}
}

pub(crate) fn forget_deleted(Cx: &mut App, Paths: Vec<PathBuf>) {

	let Open = crate::workspace::open_analyses(Cx);
	if Open.is_empty() {
		return;
	}
	Cx.spawn(async move |Cx| {
		let Gone: Vec<PathBuf> =
			Cx.background_spawn(async move { Paths.into_iter().filter(|P| std::fs::symlink_metadata(P).is_err()).collect() }).await;
		for View in Open {
			let _ = View.update(Cx, |V, Cx| V.drop_gone(&Gone, Cx));
		}
	})
	.detach();

}

fn build_cells(T: &DiskTree, M: Metric, Kids: &[u32], W: f32, H: f32) -> Vec<Cell> {

	let mut Out = Vec::new();
	let Weights: Vec<u64> = Kids.iter().map(|&K| T.weight(K, M)).collect();
	let Rects = squarify(&Weights, Rect::new(0., 0., W, H));
	for (&Id, R) in Kids.iter().zip(Rects) {
		if R.w < 3.0f32 || R.h < 3.0f32 {
			continue;
		}
		let R = R.inset(1.);
		Out.push(Cell { id: Id, rect: R, head: false, nested: false });
		if !T.is_dir(Id) || R.w < NEST_MIN.0 || R.h < NEST_MIN.1 {
			continue;
		}
		let Inner = Rect::new(R.x + 3., R.y + 17.0f32, (R.w - 6.).max(0.), (R.h - 17.0f32 - 3.).max(0.));
		let Sub = T.sorted_children(Id, M);
		let Sw: Vec<u64> = Sub.iter().map(|&K| T.weight(K, M)).collect();
		Out.push(Cell { id: Id, rect: Rect::new(R.x, R.y, R.w, 17.0f32), head: true, nested: false });
		for (&C, Cr) in Sub.iter().zip(squarify(&Sw, Inner)) {
			if Cr.w >= 3.0f32 && Cr.h >= 3.0f32 {
				Out.push(Cell { id: C, rect: Cr.inset(0.5), head: false, nested: true });
			}
		}
	}
	Out

}

fn check_box(Id: impl Into<ElementId>, On: bool, some: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.size(px(16.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(4.))
		.border_1()
		.cursor_pointer()
		.when(On || some, |D| D.bg(P.accent).border_color(P.accent))
		.when(!On && !some, |D| D.bg(P.card_bg).border_color(P.text_tertiary))
		.when(On, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
		.when(some, |D| D.child(Icon::new(L::Minus).size(px(11.)).text_color(P.accent_text)))
}

fn category_of(T: &DiskTree, Id: u32) -> icons::Category {

	if T.is_dir(Id) {
		return icons::Category::Folder;
	}
	let Name = T.name(Id);
	Name.rsplit_once('.').map_or(icons::Category::Other, |(_, E)| icons::category_for_ext(&E.to_ascii_lowercase()))

}

fn count(N: u64) -> String {
	crate::bench_view::count(N)
}

impl Render for DiskUsageView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Some(T) = self.tree.as_ref() else {
			return self.render_scanning(&P).into_any_element();
		};
		let Metric = self.metric;
		let Cur = self.cur;
		let Total = T.weight(Cur, Metric).max(1);

		let mut Crumbs = Vec::new();
		let mut C = Cur;
		loop {
			Crumbs.push(C);
			match T.parent(C) {
				Some(Par) => C = Par,
				None => break,
			}
		}
		Crumbs.reverse();
		let RootName = {
			let N = fw_core::history::display_name(&self.root);
			if N.is_empty() { self.root.to_string_lossy().into_owned() } else { N }
		};
		let mut PathRow = h_flex().gap_1().items_center().min_w_0().overflow_hidden();
		for (I, &C) in Crumbs.iter().enumerate() {
			let Label = if I == 0 { RootName.clone() } else { T.name(C).to_string() };
			let Last = I + 1 == Crumbs.len();
			if I > 0 {
				PathRow = PathRow.child(Icon::new(L::ChevronRight).size(icon::XS).text_color(P.text_tertiary));
			}
			PathRow = PathRow.child(
				div()
					.id(("crumb", I))
					.px_1p5()
					.py_0p5()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.whitespace_nowrap()
					.when(Last, |D| D.font_weight(FontWeight::SEMIBOLD).text_color(P.text))
					.when(!Last, |D| D.text_color(P.text_secondary).cursor_pointer().hover(|S| S.bg(P.hover)).on_click(Cx.listener(move |V, _, _, Cx| V.go(C, Cx))))
					.child(Label),
			);
		}
		let CanUp = T.parent(Cur).is_some();
		let UpBtn = div()
			.id("du-up")
			.size(px(28.))
			.flex()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.when(CanUp, |D| D.cursor_pointer().hover(|S| S.bg(P.hover)).on_click(Cx.listener(|V, _, _, Cx| V.up(Cx))))
			.child(Icon::new(L::ArrowUp).size(icon::MD).text_color(if CanUp { P.text } else { P.text_tertiary }));
		let Seg = |Id: &'static str, Label: &'static str, M: Metric| {
			let On = Metric == M;
			div()
				.id(Id)
				.px_2()
				.py_0p5()
				.rounded(theme::RADIUS_SM)
				.text_xs()
				.cursor_pointer()
				.when(On, |D| D.bg(P.selection).text_color(P.text))
				.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.bg(P.hover)))
				.on_click(Cx.listener(move |V, _, _, Cx| V.set_metric(M, Cx)))
				.child(Label)
		};
		let Tab = self.tab;
		let TabSeg = |Id: &'static str, Label: &'static str, Which: Tab| {
			let On = Tab == Which;
			div()
				.id(Id)
				.px_2()
				.py_0p5()
				.rounded(theme::RADIUS_SM)
				.text_xs()
				.cursor_pointer()
				.when(On, |D| D.bg(P.selection).text_color(P.text))
				.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.bg(P.hover)))
				.on_click(Cx.listener(move |V, _, _, Cx| V.set_tab(Which, Cx)))
				.child(Label)
		};
		let Tabs = h_flex()
			.gap_0p5()
			.p_0p5()
			.rounded(theme::RADIUS_SM)
			.bg(P.pressed)
			.child(TabSeg("t-usage", t!("Kullanım"), Tab::Usage))
			.child(TabSeg("t-dupes", t!("Kopyalar"), Tab::Duplicates));
		let Summary = format!(
			"{} · {}",
			format::size(T.weight(Cur, Metric)),
			format!("{} {}", count(T.files(Cur) as u64), t!("dosya"))
		);
		let Header = h_flex()
			.px_3()
			.py_2()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Tabs)
			.child(UpBtn)
			.child(div().flex_1().min_w_0().child(PathRow))
			.child(div().text_xs().text_color(P.text_secondary).whitespace_nowrap().child(Summary))
			.when(Tab == Tab::Usage, |D| D.child(
				h_flex()
					.gap_0p5()
					.p_0p5()
					.rounded(theme::RADIUS_SM)
					.bg(P.pressed)
					.child(Seg("m-logical", t!("Boyut"), Metric::Logical))
					.child(Seg("m-disk", t!("Diskteki boyut"), Metric::OnDisk)),
			));
		if Tab == Tab::Duplicates
			&& let Some(D) = self.dupes.clone()
		{
			return v_flex()
				.size_full()
				.on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), Cx.listener(|V, _: &MouseDownEvent, _, Cx| if V.can_back() { V.back(Cx); Cx.stop_propagation(); }))
				.on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), Cx.listener(|V, _: &MouseDownEvent, _, Cx| if V.can_forward() { V.forward(Cx); Cx.stop_propagation(); }))
				.child(Header)
				.child(div().flex_1().min_h_0().child(D))
				.into_any_element();
		}

		let Images = crate::look::LookManager::images(Cx);
		let folder = T.path(Cur);
		let mut List = v_flex().id("du-list").flex_1().min_h_0().overflow_y_scroll().p_1();
		for (I, &Id) in self.kids.iter().take(400usize).enumerate() {
			let W = T.weight(Id, Metric);
			let Frac = W as f32 / Total as f32;
			let Cat = category_of(T, Id);
			let IsDir = T.is_dir(Id);
			let Sel = self.selected.contains(&Id);
			let Real = Images.update(Cx, |C, Cx| C.path_icon(folder.join(T.name(Id)), Cx));
			let Hov = self.hover == Some(Id);
			List = List.child(
				h_flex()
					.id(("du-row", I))
					.relative()
					.h(theme::ROW_H)
					.px_2()
					.gap_2()
					.items_center()
					.flex_shrink_0()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.cursor_pointer()
					.when(Sel, |D| D.bg(P.selection).child(theme::selection_pill(&P)))
					.when(!Sel && Hov, |D| D.bg(P.hover))
					.on_hover(Cx.listener(move |V, On: &bool, _, Cx| {
						let Want = On.then_some(Id);
						if *On && V.hover != Want || !*On && V.hover == Some(Id) {
							V.hover = Want;
							Cx.notify();
						}
					}))
					.on_click(Cx.listener(move |V, Ev: &ClickEvent, _, Cx| V.click(Id, Ev, Cx)))
					.on_mouse_down(MouseButton::Right, Cx.listener(move |V, _, Window, Cx| V.context_menu(Id, Window, Cx)))
					.on_mouse_down(MouseButton::Middle, Cx.listener(move |V, _, _, Cx| V.open_in_new_tab(Id, Cx)))
					.child(
						check_box(("du-chk", I), Sel, false, &P)
							.on_mouse_down(MouseButton::Left, Cx.listener(move |V, _: &MouseDownEvent, _, Cx| {
								Cx.stop_propagation();
								V.toggle(Id, Cx);
							}))
							.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation()),
					)
					.child(match Real {
						Some(Picture) => img(Picture).size(px(16.)).flex_shrink_0().into_any_element(),
						None => Icon::new(icons::icon_for(Cat)).size(icon::MD).text_color(theme::kind_color(Cat, P.dark)).into_any_element(),
					})
					.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(T.name(Id).to_string()))
					.child(div().min_w(px(76.)).flex_shrink_0().text_right().whitespace_nowrap().text_color(P.text_secondary).child(format::size(W)))
					.child(
						div()
							.w(px(64.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.gap_1()
							.child(div().h(px(4.)).flex_1().rounded_full().bg(P.pressed).child(div().h_full().rounded_full().bg(P.accent).w(relative(Frac.clamp(0.0, 1.0)))))
							.child(div().w(px(34.)).text_xs().text_right().text_color(P.text_tertiary).child(crate::i18n::pct(Frac * 100.))),
					)
					.child(div().w(px(54.)).flex_shrink_0().text_xs().text_right().text_color(P.text_tertiary).when(IsDir, |D| D.child(count(T.files(Id) as u64)))),
			);
		}
		let Hidden = self.kids.len().saturating_sub(400usize);
		if Hidden > 0 {
			List = List.child(div().px_2().py_1().text_xs().text_color(P.text_tertiary).child(format!("+{} {}", count(Hidden as u64), t!("öğe daha"))));
		}
		if self.kids.is_empty() {
			List = List.child(div().p_4().text_sm().text_color(P.text_tertiary).child(t!("Bu klasör boş")));
		}

		let Picked = self.picked();
		let PickedWeight: u64 = Picked.iter().map(|&Id| T.weight(Id, Metric)).sum();
		let Shown = self.kids.len().min(400usize);
		let All = Shown > 0 && self.kids.iter().take(400usize).all(|K| self.selected.contains(K));
		let Any = !self.selected.is_empty();
		let SelectBar = h_flex()
			.px_3()
			.py_1()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.text_sm()
			.child(
				check_box("du-chk-all", All, Any && !All, &P).on_mouse_down(
					MouseButton::Left,
					Cx.listener(move |V, _: &MouseDownEvent, _, Cx| if All { V.select_none(Cx) } else { V.select_all(Cx) }),
				),
			)
			.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(P.text_secondary).child(if Any {
				format!("{}  ·  {}", crate::i18n::items_selected(Picked.len()), format::size(PickedWeight))
			} else {
				t!("Tümünü seç").to_string()
			}))
			.when(Any, |D| {
				D.child(
					h_flex()
						.id("du-delete")
						.px_2()
						.py_0p5()
						.gap_1()
						.items_center()
						.rounded(theme::RADIUS_SM)
						.bg(P.pressed)
						.cursor_pointer()
						.hover(|S| S.bg(P.hover))
						.child(Icon::new(L::Trash).size(px(13.)))
						.child(t!("Sil"))
						.on_click(Cx.listener(|V, _, _, Cx| Cx.emit(DiskEvent::Delete(V.selected_paths())))),
				)
			});

		let (Aw, Ah) = (f32::from(self.area.width), f32::from(self.area.height));
		let Hover = self.hover;
		let Selected = self.selected.clone();
		let Dark = P.dark;
		let FolderBg = if Dark { hsla(0., 0., 1., 0.07) } else { hsla(0., 0., 0., 0.06) };
		let FolderHead = if Dark { hsla(0., 0., 1., 0.12) } else { hsla(0., 0., 0., 0.10) };
		let Cells: Vec<(u32, Rect, bool, bool)> = self.layout(Aw, Ah).iter().map(|C| (C.id, C.rect, C.head, C.nested)).collect();
		let T = self.tree.as_ref().expect("tree");
		let mut Map = div().relative().size_full().overflow_hidden();
		let Xs = px(f32::from(Window.rem_size()) * 0.75);
		let Style = Window.text_style();
		let Measure = |S: &str| f32::from(Window.text_system().layout_line(S, Xs, &[Style.to_run(S.len())], None).width);
		for (I, &(Id, R, Head, Nested)) in Cells.iter().enumerate() {
			let IsDir = T.is_dir(Id);
			let Cat = category_of(T, Id);
			let Lit = Hover == Some(Id) || Selected.contains(&Id);
			let Base = if IsDir {
				if Head { FolderHead } else { FolderBg }
			} else {
				let mut C = theme::kind_color(Cat, Dark);
				C.a = if Lit { 1.0 } else { 0.82 };
				C
			};
			let mut Cell = div()
				.id(("du-cell", I))
				.absolute()
				.left(px(R.x))
				.top(px(R.y))
				.w(px(R.w))
				.h(px(R.h))
				.rounded(px(if R.w > 14. && R.h > 14. { 4. } else { 1.5 }))
				.overflow_hidden()
				.bg(Base)
				.when(!Head, |D| {
					D.border_1().border_color(if Lit {
						P.text_secondary
					} else if IsDir && !Nested {
						P.border
					} else {
						gpui::transparent_black()
					})
				})
				.cursor_pointer()
				.on_hover(Cx.listener(move |V, On: &bool, _, Cx| {
					let Want = On.then_some(Id);
					if *On && V.hover != Want || !*On && V.hover == Some(Id) {
						V.hover = Want;
						Cx.notify();
					}
				}))
				.on_click(Cx.listener(move |V, Ev: &ClickEvent, _, Cx| V.click(Id, Ev, Cx)))
				.on_mouse_down(MouseButton::Right, Cx.listener(move |V, _, Window, Cx| V.context_menu(Id, Window, Cx)))
				.on_mouse_down(MouseButton::Middle, Cx.listener(move |V, _, _, Cx| V.open_in_new_tab(Id, Cx)));
			let LabelColor = if IsDir { P.text } else { gpui::white() };
			let Weight = T.weight(Id, Metric);
			let Share = || T.parent(Id).and_then(|Up| share_text(Weight, T.weight(Up, Metric)));
			let Fits = |Room: f32, Share: Option<&str>| {
				let (Name, Size) = (Measure(T.name(Id)), Measure(&format::size(Weight)));
				label_parts(Name + 4., Size, Share.map_or(f32::INFINITY, Measure), 6., Room)
			};
			if Head {
				let Share = Share();
				let (_, WithShare) = Fits(R.w - 12., Share.as_deref());
				Cell = Cell.px_1p5().flex().items_center().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(LabelColor).whitespace_nowrap().child(div().min_w_0().overflow_hidden().text_ellipsis().child(T.name(Id).to_string()))
					.child(div().flex_shrink_0().ml_1p5().child(format::size(Weight)))
					.when_some(Share.filter(|_| WithShare), |D, S| D.child(div().flex_shrink_0().ml_1p5().opacity(0.7).child(S)));
			} else if !IsDir && R.w > 44. && R.h > 20. {
				let Two = R.h > 36.;
				Cell = Cell
					.p_1()
					.text_xs()
					.text_color(LabelColor)
					.child(div().overflow_hidden().whitespace_nowrap().child(format::size(T.weight(Id, Metric))))
					.when(Two, |D| D.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().opacity(0.85).child(T.name(Id).to_string())));
			} else if IsDir && !Head && !Cells.iter().any(|&(I2, _, H2, _)| H2 && I2 == Id) && R.w > 44. && R.h > 20. {
				let Share = Share();
				let (WithSize, WithShare) = Fits(R.w - 10., Share.as_deref());
				Cell = Cell
					.p_1()
					.flex()
					.items_start()
					.text_xs()
					.text_color(LabelColor)
					.whitespace_nowrap()
					.child(div().min_w_0().overflow_hidden().text_ellipsis().child(T.name(Id).to_string()))
					.when(WithSize, |D| D.child(div().flex_shrink_0().ml_1p5().child(format::size(Weight))))
					.when_some(Share.filter(|_| WithShare), |D, S| D.child(div().flex_shrink_0().ml_1p5().opacity(0.7).child(S)));
			}
			let Tree = Arc::downgrade(T);
			Cell = Cell.tooltip(move |_, Cx| {
				let Some(T) = Tree.upgrade() else { return Cx.new(|_| gpui::EmptyView).into() };
				let Tip = match T.parent(Id).and_then(|Up| share_text(Weight, T.weight(Up, Metric))) {
					Some(Share) => format!("{}\n{}  ·  {Share}", T.name(Id), format::size(Weight)),
					None => format!("{}\n{}", T.name(Id), format::size(Weight)),
				};
				fw_ui::tooltip::text(Tip, Cx)
			});
			Map = Map.child(Cell);
		}
		let This = Cx.entity();
		let Probe = canvas(
			move |Bounds, Window, Cx| {
				let Changed = This.update(Cx, |V, Cx| {
					let Ch = V.area != Bounds.size;
					if Ch {
						V.area = Bounds.size;
						Cx.notify();
					}
					Ch
				});
				if Changed {
					Window.request_animation_frame();
				}
			},
			|_, _, _, _| {},
		)
		.absolute()
		.size_full();

		let Focus = Hover.or(Selected.last().copied()).unwrap_or(Cur);
		let Foot = {
			let Path = T.path(Focus);
			let mut S = format!("{}  ·  {}", Path.to_string_lossy(), crate::rtl::size_after_name(&format::size(T.weight(Focus, Metric))));
			if T.is_dir(Focus) {
				S.push_str(&format!("  ·  {}", format!("{} {}", count(T.files(Focus) as u64), t!("dosya"))));
			}
			if T.skipped() > 0 && Focus == 0 {
				S.push_str(&format!("  ·  {} {}", T.skipped(), t!("klasör okunamadı")));
			}
			S
		};

		v_flex()
			.size_full()
			.on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), Cx.listener(|V, _: &MouseDownEvent, _, Cx| if V.can_back() { V.back(Cx); Cx.stop_propagation(); }))
			.on_mouse_down(MouseButton::Navigate(NavigationDirection::Forward), Cx.listener(|V, _: &MouseDownEvent, _, Cx| if V.can_forward() { V.forward(Cx); Cx.stop_propagation(); }))
			.child(Header)
			.child(
				h_flex()
					.flex_1()
					.min_h_0()
					.on_drag_move(Cx.listener(|V, E: &DragMoveEvent<ListResize>, _, Cx| {
						let Wanted = f32::from(E.event.position.x - E.bounds.left());
						let Most = (f32::from(E.bounds.size.width) - 200.0f32).max(300.0f32);
						let Width = Wanted.clamp(300.0f32, Most).round();
						if V.list_width != Some(Width) {
							V.list_width = Some(Width);
							Cx.notify();
						}
					}))
					.on_drop(Cx.listener(|V, _: &ListResize, _, Cx| {
						if let Some(Width) = V.list_width.take() {
							crate::settings::update(Cx, |S| S.disk_list_width = Width);
						}
					}))
					.child(v_flex().w(px(self.list_width.unwrap_or(Cx.global::<crate::settings::Settings>().disk_list_width))).flex_shrink_0().h_full().border_r_1().border_color(P.divider).child(SelectBar).child(List))
					.child(
						div()
							.id("du-divider")
							.w(px(5.))
							.ml(px(-3.))
							.flex_shrink_0()
							.h_full()
							.cursor_col_resize()
							.hover(|S| S.bg(P.accent))
							.on_drag(ListResize, |_, _, _, Cx| Cx.new(|_| ListGhost)),
					)
					.child(div().relative().flex_1().min_w_0().h_full().p_2().child(div().relative().size_full().child(Probe).child(Map))),
			)
			.child(
				div()
					.px_3()
					.py_1p5()
					.border_t_1()
					.border_color(P.divider)
					.text_xs()
					.text_color(P.text_secondary)
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.child(Foot),
			)
			.into_any_element()

	}
}

impl DiskUsageView {
	fn render_scanning(&self, P: &Palette) -> impl IntoElement {

		let (Entries, Bytes) = self.progress;
		let Secs = self.started.elapsed().as_secs();
		v_flex()
			.size_full()
			.items_center()
			.justify_center()
			.gap_2()
			.child(Icon::new(L::ChartPie).size(px(40.)).text_color(P.accent))
			.child(div().text_color(P.text).child(t!("Disk kullanımı hesaplanıyor…")))
			.child(div().text_sm().text_color(P.text_secondary).child(format!("{} {} · {} · {} s", count(Entries), t!("öğe"), format::size(Bytes), Secs)))
			.child(div().text_xs().text_color(P.text_tertiary).child(t!("Sekmeyi kapatmak taramayı durdurur")))

	}
}

fn label_parts(Name: f32, Size: f32, Share: f32, Gap: f32, Room: f32) -> (bool, bool) {

	let WithSize = Name + Gap + Size;
	let SizeFits = WithSize <= Room;
	(SizeFits, SizeFits && WithSize + Gap + Share <= Room)

}

fn share_text(Part: u64, Whole: u64) -> Option<String> {

	if Whole == 0 {
		return None;
	}
	let Pct = Part as f64 * 100.0 / Whole as f64;
	Some(if Part > 0 && Pct < 1.0 { format!("<{}", crate::i18n::pct(1.0)) } else { crate::i18n::pct(Pct.round() as f32) })

}

#[cfg(test)]
mod share_tests {
	#[test]
	fn a_tile_share_is_in_whole_percents_and_a_sliver_is_not_zero() {

		use super::share_text;
		use crate::i18n::pct;
		assert_eq!(share_text(9, 100), Some(pct(9.0)));
		assert_eq!(share_text(1, 1000), Some(format!("<{}", pct(1.0))));
		assert_eq!(share_text(0, 1000), Some(pct(0.0)));
		assert_eq!(share_text(5, 5), Some(pct(100.0)));
		assert_eq!(share_text(994, 1000), Some(pct(99.0)), "rounded, not cut");
		assert_eq!(share_text(5, 0), None);

	}

	#[test]
	fn a_folder_label_drops_the_share_then_the_size_and_keeps_the_name() {

		use super::label_parts;
		assert_eq!(label_parts(20., 40., 20., 6., 200.), (true, true));
		assert_eq!(label_parts(20., 40., 20., 6., 92.), (true, true), "exactly enough");
		assert_eq!(label_parts(20., 40., 20., 6., 91.), (true, false));
		assert_eq!(label_parts(20., 40., 20., 6., 66.), (true, false));
		assert_eq!(label_parts(20., 40., 20., 6., 65.), (false, false), "too short for both keeps the name");
		assert_eq!(label_parts(20., 40., f32::INFINITY, 6., 1000.), (true, false), "no share to show");

	}
}
