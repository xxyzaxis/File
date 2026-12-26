use std::sync::mpsc::Sender;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::t;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
	pub name: String,
	pub depth: usize,
	pub files: std::ops::Range<usize>,
	pub end: Option<usize>,
	pub bytes: u64,
}

impl Node {
	pub fn is_folder(&self) -> bool {
		self.end.is_some()
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
	None,
	Some,
	All,
}

pub(crate) struct Tree {
	pub order: Vec<usize>,
	pub nodes: Vec<Node>,
	pub checked: Vec<bool>,
	pub open: Vec<bool>,
	pub sizes: Vec<u64>,
}

fn parts(Path: &str) -> Vec<&str> {
	Path.split(['/', '\\']).filter(|S| !S.is_empty()).collect()
}

impl Tree {
	pub fn new(Files: &[(String, u64)], Suggested: &[usize]) -> Tree {

		let mut Order: Vec<usize> = (0..Files.len()).collect();
		Order.sort_by(|&A, &B| {
			let (Pa, Pb) = (parts(&Files[A].0), parts(&Files[B].0));
			let N = Pa.len().min(Pb.len());
			for I in 0..N {
				let LastA = I + 1 == Pa.len();
				let LastB = I + 1 == Pb.len();
				if LastA != LastB {
					return if LastA { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Less };
				}
				let C = fw_core::sort::natural_cmp(&Pa[I].to_lowercase(), &Pb[I].to_lowercase());
				if C != std::cmp::Ordering::Equal {
					return C;
				}
			}
			Pa.len().cmp(&Pb.len())
		});
		let mut Nodes: Vec<Node> = Vec::new();
		let mut Stack: Vec<(String, usize)> = Vec::new();
		for (Pos, &Ix) in Order.iter().enumerate() {
			let P = parts(&Files[Ix].0);
			let Dirs = &P[..P.len().saturating_sub(1)];
			let mut Keep = 0;
			while Keep < Stack.len() && Keep < Dirs.len() && Stack[Keep].0 == Dirs[Keep] {
				Keep += 1;
			}
			while Stack.len() > Keep {
				let (_, N) = Stack.pop().expect("a folder");
				Nodes[N].end = Some(Nodes.len());
			}
			for D in &Dirs[Keep..] {
				Nodes.push(Node { name: D.to_string(), depth: Stack.len(), files: Pos..Pos, end: Some(0), bytes: 0 });
				Stack.push((D.to_string(), Nodes.len() - 1));
			}
			let Bytes = Files[Ix].1;
			for (_, N) in &Stack {
				Nodes[*N].files.end = Pos + 1;
				Nodes[*N].bytes += Bytes;
			}
			let Name = P.last().map(|S| S.to_string()).unwrap_or_else(|| Files[Ix].0.clone());
			Nodes.push(Node { name: Name, depth: Stack.len(), files: Pos..Pos + 1, end: None, bytes: Bytes });
		}
		while let Some((_, N)) = Stack.pop() {
			Nodes[N].end = Some(Nodes.len());
		}
		let mut Checked = vec![false; Files.len()];
		for &I in Suggested {
			if let Some(C) = Checked.get_mut(I) {
				*C = true;
			}
		}
		let mut Open = vec![false; Nodes.len()];
		let Top = Nodes.iter().filter(|N| N.depth == 0).count();
		let mut I = if Top == 1 { 0 } else { Nodes.len() };
		while I < Nodes.len() && Nodes[I].is_folder() {
			Open[I] = true;
			let End = Nodes[I].end.expect("a folder");
			let Children = (I + 1..End).filter(|&C| Nodes[C].depth == Nodes[I].depth + 1).count();
			if Children != 1 {
				break;
			}
			I += 1;
		}
		Tree { order: Order, nodes: Nodes, checked: Checked, open: Open, sizes: Files.iter().map(|F| F.1).collect() }

	}

	pub fn rows(&self) -> Vec<usize> {

		let mut Out = Vec::new();
		let mut I = 0;
		while I < self.nodes.len() {
			Out.push(I);
			I = match self.nodes[I].end {
				Some(End) if !self.open[I] => End,
				_ => I + 1,
			};
		}
		Out

	}

	pub fn mark(&self, Node: usize) -> Mark {

		let R = self.nodes[Node].files.clone();
		let On = self.order[R.clone()].iter().filter(|&&F| self.checked[F]).count();
		if On == 0 {
			Mark::None
		} else if On == R.len() {
			Mark::All
		} else {
			Mark::Some
		}

	}

	pub fn toggle(&mut self, Node: usize) {

		let To = self.mark(Node) != Mark::All;
		for &F in &self.order[self.nodes[Node].files.clone()] {
			self.checked[F] = To;
		}

	}

	pub fn set_all(&mut self, On: bool) {
		self.checked.iter_mut().for_each(|C| *C = On);
	}

	pub fn chosen_bytes(&self) -> u64 {
		self.checked.iter().zip(&self.sizes).filter(|(C, _)| **C).map(|(_, B)| *B).sum()
	}

	pub fn chosen(&self) -> Vec<usize> {
		(0..self.checked.len()).filter(|&I| self.checked[I]).collect()
	}
}

struct Host(Option<(AnyWindowHandle, Entity<ChoiceView>, Option<FocusHandle>)>);
impl Global for Host {}

pub fn open(Name: String, Files: Vec<(String, u64)>, Suggested: Vec<usize>, Reply: Sender<Option<Vec<usize>>>, Window: &mut Window, Cx: &mut App) {

	if is_open(Window, Cx) {
		close(Window, Cx);
	}
	crate::hover_tip::dismiss(Cx);
	let Restore = Window.focused(Cx);
	let View = Cx.new(|Cx| ChoiceView { tree: Tree::new(&Files, &Suggested), name: Name.into(), reply: Some(Reply), error: None, scroll: UniformListScrollHandle::new(), focus: Cx.focus_handle() });
	let Focus = View.read(Cx).focus.clone();
	Window.focus(&Focus, Cx);
	Cx.set_global(Host(Some((Window.window_handle(), View, Restore))));
	Window.refresh();

}

fn close(Window: &mut Window, Cx: &mut App) {

	let Some(Some((_, _, Restore))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	Cx.set_global(Host(None));
	if let Some(F) = Restore {
		Window.focus(&F, Cx);
	}
	Window.refresh();

}

pub fn overlay(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let (Handle, View, _) = Cx.try_global::<Host>()?.0.as_ref()?;
	(*Handle == Window.window_handle()).then(|| View.clone().into_any_element())

}

pub fn is_open(Window: &Window, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.0.as_ref()).is_some_and(|(Handle, _, _)| *Handle == Window.window_handle())
}

struct ChoiceView {
	tree: Tree,
	name: SharedString,
	reply: Option<Sender<Option<Vec<usize>>>>,
	error: Option<SharedString>,
	scroll: UniformListScrollHandle,
	focus: FocusHandle,
}

impl ChoiceView {
	fn answer(&mut self, Chosen: Option<Vec<usize>>) {
		if let Some(Tx) = self.reply.take() {
			let _ = Tx.send(Chosen);
		}
	}

	fn download(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Chosen = self.tree.chosen();
		if Chosen.is_empty() {
			self.error = Some(t!("En az bir dosya seçin").into());
			Cx.notify();
			return;
		}
		self.answer(Some(Chosen));
		close(Window, Cx);

	}

	fn render_rows(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let P = Palette::for_window(Window);
		let Rows = self.tree.rows();
		let mut Out = Vec::new();
		for R in Range {
			let Some(&N) = Rows.get(R) else { break };
			let Node = &self.tree.nodes[N];
			let folder = Node.is_folder();
			let mark = self.tree.mark(N);
			let Open = self.tree.open[N];
			let On = mark != Mark::None;
			let BoxEl = div()
				.size(px(16.))
				.flex_shrink_0()
				.rounded(px(4.))
				.border_1()
				.border_color(if On { P.accent } else { P.border })
				.flex()
				.items_center()
				.justify_center()
				.when(On, |D| D.bg(P.accent))
				.when(mark == Mark::All, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text)))
				.when(mark == Mark::Some, |D| D.child(Icon::new(L::Minus).size(icon::XS).text_color(P.accent_text)));
			let Chevron = div()
				.id(("tc-chev", N))
				.size(px(18.))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.when(folder, |D| {
					D.hover(|S| S.bg(P.hover))
						.child(Icon::new(if Open { L::ChevronDown } else { L::ChevronRight }).size(icon::SM).text_color(P.text_secondary))
						.on_click(Cx.listener(move |V, _, _, Cx| {
							Cx.stop_propagation();
							V.tree.open[N] = !V.tree.open[N];
							Cx.notify();
						}))
				});
			Out.push(
				h_flex()
					.id(("tc-row", N))
					.w_full()
					.h(px(30.))
					.pl(px(8. + 18. * Node.depth as f32))
					.pr_2()
					.gap_2()
					.items_center()
					.cursor_pointer()
					.rounded(theme::RADIUS_SM)
					.hover(|S| S.bg(P.hover))
					.child(Chevron)
					.child(BoxEl)
					.child(Icon::new(if folder { L::Folder } else { L::File }).size(px(15.)).text_color(if folder { P.accent } else { P.text_secondary }))
					.child(div().flex_1().min_w_0().truncate().text_sm().child(Node.name.clone()))
					.child(div().flex_shrink_0().text_xs().text_color(P.text_secondary).child(fw_core::format::size(Node.bytes)))
					.on_click(Cx.listener(move |V, _, _, Cx| {
						V.tree.toggle(N);
						V.error = None;
						Cx.notify();
					}))
					.into_any_element(),
			);
		}
		Out

	}
}

impl Drop for ChoiceView {
	fn drop(&mut self) {
		self.answer(None);
	}
}

impl Render for ChoiceView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let N = self.tree.rows().len();
		let Chosen = self.tree.chosen();
		let Bytes = self.tree.chosen_bytes();
		let Summary = format!("{} / {} · {}", Chosen.len(), self.tree.checked.len(), fw_core::format::size(Bytes));
		let List = uniform_list("tc-list", N, Cx.processor(|This, Range, Window, Cx| This.render_rows(Range, Window, Cx))).track_scroll(&self.scroll).flex_1().px_2();
		let Small = |Id: &'static str, Label: SharedString| {
			div().id(Id).px_2().py_1().rounded(theme::RADIUS_SM).text_xs().cursor_pointer().bg(P.hover).hover(|S| S.bg(P.border)).child(Label)
		};
		let Button = |Id: &'static str, Label: SharedString, Primary: bool| {
			div()
				.id(Id)
				.px_4()
				.py_1p5()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.cursor_pointer()
				.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).border_2().border_color(transparent_black()))
				.when(!Primary, |D| D.bg(P.hover))
				.when(Primary, |D| D.hover(|S| P.dialog_primary_hover(S)).active(|S| S.bg(P.dialog_colored_button(P.accent, true))))
				.when(!Primary, |D| D.hover(|S| S.bg(P.dialog_button_hover())).active(|S| S.bg(P.dialog_button_pressed())))
				.child(Label)
		};
		div()
			.id("torrent-choice-layer")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.bg(hsla(0., 0., 0., 0.35))
			.occlude()
			.track_focus(&self.focus)
			.capture_key_down(Cx.listener(|V, Ev: &KeyDownEvent, Window, Cx| match Ev.keystroke.key.as_str() {
				"escape" => {
					Cx.stop_propagation();
					V.answer(None);
					close(Window, Cx);
				}
				"enter" => {
					Cx.stop_propagation();
					V.download(Window, Cx);
				}
				_ => {}
			}))
			.child(
				v_flex()
					.id("torrent-choice")
					.w(px(620.))
					.h(px(560.))
					.max_h(relative(0.9))
					.max_w(relative(0.95))
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.overflow_hidden()
					.text_color(P.text)
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(
						v_flex()
							.p_4()
							.gap_1()
							.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).truncate().child(self.name.clone()))
							.child(div().text_sm().text_color(P.text_secondary).child(t!("İndirilecek dosyaları seçin"))),
					)
					.child(
						h_flex()
							.px_4()
							.pb_2()
							.gap_2()
							.items_center()
							.child(Small("tc-all", t!("Tümünü seç").into()).on_click(Cx.listener(|V, _, _, Cx| {
								V.tree.set_all(true);
								V.error = None;
								Cx.notify();
							})))
							.child(Small("tc-none", t!("Seçimi kaldır").into()).on_click(Cx.listener(|V, _, _, Cx| {
								V.tree.set_all(false);
								Cx.notify();
							})))
							.child(div().flex_1())
							.child(div().text_xs().text_color(P.text_secondary).child(Summary)),
					)
					.child(div().mx_4().flex_1().min_h_0().flex().flex_col().rounded(theme::RADIUS_SM).border_1().border_color(P.border).bg(P.content_bg).py_1().child(List))
					.child(
						h_flex()
							.p_4()
							.gap_2()
							.items_center()
							.children(self.error.clone().map(|E| div().flex_1().text_sm().text_color(P.danger).child(E)))
							.when(self.error.is_none(), |D| D.child(div().flex_1()))
							.child(Button("tc-cancel", t!("İptal").into(), false).on_click(Cx.listener(|V, _, Window, Cx| {
								V.answer(None);
								close(Window, Cx);
							})))
							.child(Button("tc-download", t!("İndir").into(), true).on_click(Cx.listener(|V, _, Window, Cx| V.download(Window, Cx)))),
					),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{Mark, Tree};

	fn files(Paths: &[&str]) -> Vec<(String, u64)> {
		Paths.iter().map(|P| (P.to_string(), 10)).collect()
	}

	fn names(T: &Tree) -> Vec<String> {
		T.rows().iter().map(|&N| format!("{}{}", "  ".repeat(T.nodes[N].depth), T.nodes[N].name)).collect()
	}

	#[test]
	fn a_torrents_files_become_a_tree() {

		let F = files(&["Show/S01/E10.mkv", "Show/S01/E2.mkv", "Show/readme.txt", "Show/S02/E1.mkv"]);
		let mut T = Tree::new(&F, &[0, 1, 2, 3]);
		T.open.iter_mut().for_each(|O| *O = true);
		assert_eq!(names(&T), ["Show", "  S01", "    E2.mkv", "    E10.mkv", "  S02", "    E1.mkv", "  readme.txt"]);
		assert_eq!(T.nodes[0].bytes, 40);

	}

	#[test]
	fn a_folder_opens_down_to_where_it_branches_and_hides_its_rows_when_closed() {

		let F = files(&["Show/S01/E1.mkv", "Show/S02/E1.mkv"]);
		let mut T = Tree::new(&F, &[]);
		assert_eq!(names(&T), ["Show", "  S01", "  S02"], "the single top folder is open, the season folders closed");
		T.open[0] = false;
		assert_eq!(names(&T), ["Show"]);

	}

	#[test]
	fn a_folders_box_ticks_or_clears_all_of_it_and_shows_a_part() {

		let F = files(&["A/x", "A/y", "B/z"]);
		let mut T = Tree::new(&F, &[0]);
		let A = 0;
		assert_eq!(T.mark(A), Mark::Some);
		T.toggle(A);
		assert_eq!(T.mark(A), Mark::All);
		assert_eq!(T.chosen(), [0, 1]);
		T.toggle(A);
		assert_eq!(T.mark(A), Mark::None);
		T.set_all(true);
		assert_eq!(T.chosen(), [0, 1, 2]);
		assert_eq!(T.chosen_bytes(), 30);

	}

	#[test]
	fn several_things_at_the_top_start_closed() {

		let T = Tree::new(&files(&["Extras/a.jpg", "Extras/b.jpg", "Season 1/e1.mkv", "readme.txt"]), &[]);
		assert_eq!(names(&T), ["Extras", "Season 1", "readme.txt"]);

	}

	#[test]
	fn a_torrent_of_one_file_and_backslashes_work() {

		let T = Tree::new(&files(&["movie.mkv"]), &[0]);
		assert_eq!(names(&T), ["movie.mkv"]);
		let T = Tree::new(&files(&[r"Pack\a.txt", r"Pack\b.txt"]), &[]);
		assert_eq!(names(&T), ["Pack", "  a.txt", "  b.txt"]);

	}

	#[test]
	fn ten_thousand_files_are_quick() {

		let Paths: Vec<String> = (0..10_000).map(|I| format!("Big/part{}/file{I}.bin", I / 100)).collect();
		let F: Vec<(String, u64)> = Paths.iter().map(|P| (P.clone(), 1)).collect();
		let T0 = std::time::Instant::now();
		let mut T = Tree::new(&F, &(0..10_000).collect::<Vec<_>>());
		T.toggle(0);
		let _ = T.rows();
		let _ = T.chosen_bytes();
		assert!(T0.elapsed() < std::time::Duration::from_millis(500), "{:?}", T0.elapsed());
		assert_eq!(T.chosen().len(), 0);

	}
}
