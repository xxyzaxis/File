use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::SystemTime;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::fastcopy::{Conflict, Resolve};

use crate::select_box::{Choice, select_box};
use crate::t;
use crate::theme::{self, Palette};

pub type Reply = Sender<Option<Vec<Resolve>>>;

pub(crate) fn cloud_folder(c: &Conflict) -> bool {
	(c.src_dir || c.dst_dir) && (fw_core::hyperdrive::is_cloud(&c.src) || fw_core::hyperdrive::is_cloud(&c.dst))
}

pub(crate) fn folder_note() -> &'static str {
	t!("Klasör değiştirilirse içindeki dosyaların üzerine tek tek sorulmadan yazılır.")
}

pub struct ConflictView {
	list: Vec<Conflict>,
	choice: Vec<Resolve>,
	each: bool,
	hl: usize,
	reply: Rc<RefCell<Option<Reply>>>,
	focus: FocusHandle,
	windowed: bool,
}

struct Host(Option<(AnyWindowHandle, Entity<ConflictView>, Option<FocusHandle>, Option<AnyWindowHandle>)>);
impl Global for Host {}

pub fn show_shared(List: Vec<Conflict>, Reply: Rc<RefCell<Option<Reply>>>, Window: Option<AnyWindowHandle>, Cx: &mut App) {

	let MainWins = crate::workspace::main_windows(Cx);
	let CoverIds = crate::shell::cover::window_ids(Cx);
	let CanRender = |W: AnyWindowHandle| MainWins.contains(&W) || CoverIds.contains(&W.window_id());
	let CoverWin = || Cx.windows().into_iter().find(|W| CoverIds.contains(&W.window_id()));
	let Target = Window
		.filter(|W| CanRender(*W))
		.or_else(|| Cx.active_window().filter(|W| CanRender(*W)))
		.or_else(|| MainWins.into_iter().next())
		.or_else(CoverWin)
		.or(Window)
		.or_else(|| Cx.active_window())
		.or_else(|| Cx.windows().first().copied());
	let Some(Target) = Target else {
		if let Some(r) = Reply.borrow_mut().take() {
			let _ = r.send(Some(vec![Resolve::KeepBoth; List.len()]));
		}
		return;
	};
	let R2 = Reply.clone();
	let Shown = Target.update(Cx, move |_, Window, Cx| {
		crate::hover_tip::dismiss(Cx);
		if let Some(Some((_, Old, _, Popup))) = Cx.try_global::<Host>().map(|H| H.0.clone()) {
			Old.update(Cx, |V, _| V.send(None));
			if let Some(Popup) = Popup {
				let _ = Popup.update(Cx, |_, W, _| W.remove_window());
			}
		}
		let Restore = Window.focused(Cx);
		let N = List.len();
		let Chosen = Cx.global::<crate::settings::Settings>().conflict_in_dialog.then(|| crate::transfer_view::primary_answer(Cx));
		let Hl = first_highlight(Chosen, List.iter().any(cloud_folder));
		let View = Cx.new(|Cx| ConflictView { list: List, choice: vec![Resolve::KeepBoth; N], each: false, hl: Hl, reply: R2, focus: Cx.focus_handle(), windowed: false });
		Window.focus(&View.read(Cx).focus.clone(), Cx);
		let Hwnd = crate::look::window::hwnd_of(Window);
		let Cover = fw_win::desktop::cover::is_cover(Hwnd);
		if Cover {
			fw_win::desktop::cover::activate(Hwnd);
		} else {
			Window.activate_window();
		}
		let Width = View.read(Cx).own_width();
		let Popup = if !Cover && crate::prompt::card_out_of_sight(Width, Window, Cx) { show_windowed(&View, Hwnd, Window, Cx) } else { None };
		Cx.set_global(Host(Some((Window.window_handle(), View, Restore, Popup))));
		Window.refresh();
	});
	if Shown.is_err() {
		drop(Reply.borrow_mut().take());
	}

}

fn show_windowed(View: &Entity<ConflictView>, OwnerHwnd: isize, Window: &mut Window, Cx: &mut App) -> Option<AnyWindowHandle> {

	let (Width, Height) = (View.read(Cx).own_width(), 400.);
	let Dark = Palette::for_window(Window).dark;
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(crate::prompt::origin_in_sight(Width, Height, Window, Cx), size(px(Width), px(Height))))),
		display_id: Window.display(Cx).map(|D| D.id()),
		titlebar: None,
		focus: true,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: WindowBackgroundAppearance::Opaque,
		..Default::default()
	};
	let Root = View.clone();
	let Opened = Cx.open_window_sync(Opts, move |W, Cx| {
		let Hwnd = theme::style_popup(W, Cx, Dark, false);
		fw_win::window::set_owner(Hwnd, OwnerHwnd);
		crate::glass::keep_out_of_capture(Hwnd);
		let Me = Root.downgrade();
		W.on_window_should_close(Cx, move |W, Cx| {
			let (Me, Popup) = (Me.clone(), W.window_handle());
			Cx.defer(move |Cx| {
				let _ = Popup.update(Cx, |_, W, Cx| Me.update(Cx, |V, Cx| V.answer(None, W, Cx)));
			});
			false
		});
		W.focus(&Root.read(Cx).focus.clone(), Cx);
		fw_win::window::bring_to_front(Hwnd);
		if fw_win::window::is_topmost(OwnerHwnd) {
			let _ = fw_win::window::set_topmost(Hwnd, true);
		}
		Root.update(Cx, |V, _| V.windowed = true);
		Root
	});
	match Opened {
		Ok(H) => Some(H.into()),
		Err(E) => {
			log::warn!("conflict window: {E:#}");
			None
		}
	}

}

pub fn dismiss_if(Reply: &Rc<RefCell<Option<Reply>>>, Cx: &mut App) {

	let Some(Some((Handle, View, _, _))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	if !Rc::ptr_eq(&View.read(Cx).reply, Reply) {
		return;
	}
	if Handle.update(Cx, |_, Window, Cx| close(Window, Cx)).is_err() {
		Cx.set_global(Host(None));
	}

}

pub fn is_open(Cx: &App) -> bool {

	let Some(Some((Owner, _, _, _))) = Cx.try_global::<Host>().map(|H| &H.0) else { return false };
	Cx.windows().iter().any(|W| W.window_id() == Owner.window_id())

}

pub fn bring_forward(Cx: &mut App) -> bool {

	if !is_open(Cx) {
		return false;
	}
	let Some((Owner, View, _, Popup)) = Cx.global::<Host>().0.clone() else { return false };
	Popup
		.unwrap_or(Owner)
		.update(Cx, |_, Window, Cx| {
			Window.activate_window();
			Window.focus(&View.read(Cx).focus.clone(), Cx);
		})
		.is_ok()

}

pub fn current(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let (Handle, View, _, Popup) = Cx.try_global::<Host>()?.0.as_ref()?;
	(*Handle == Window.window_handle()).then(|| match Popup {
		Some(Popup) => crate::prompt::veil(*Popup),
		None => View.clone().into_any_element(),
	})

}

fn close(Window: &mut Window, Cx: &mut App) {

	let Some(Some((Owner, _, Restore, Popup))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	Cx.set_global(Host(None));
	let Here = Window.window_handle();
	if let Some(Popup) = Popup {
		if Popup == Here {
			Window.remove_window();
		} else {
			let _ = Popup.update(Cx, |_, W, _| W.remove_window());
		}
	}
	let GiveBack = move |W: &mut Window, Cx: &mut App| {
		if let Some(F) = &Restore {
			W.focus(F, Cx);
		}
		W.refresh();
	};
	if Owner == Here {
		GiveBack(Window, Cx);
	} else {
		let _ = Owner.update(Cx, |_, W, Cx| {
			W.activate_window();
			GiveBack(W, Cx)
		});
	}
	Cx.defer(crate::status_center::ask_waiting);

}

fn ms(T: Option<SystemTime>) -> Option<i64> {
	T.and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map(|D| D.as_millis() as i64)
}

const BIG: [(Option<Resolve>, L); 4] = [
	(Some(Resolve::Replace), L::Replace),
	(Some(Resolve::Skip), L::SkipForward),
	(Some(Resolve::KeepBoth), L::CopyPlus),
	(None, L::ListChecks),
];

fn first_highlight(Chosen: Option<crate::settings::ConflictPrimary>, FolderConflict: bool) -> usize {

	let First = usize::from(FolderConflict);
	let Some(Chosen) = Chosen else { return First };
	let Chosen = crate::transfer_view::offered_primary(Chosen, FolderConflict);
	BIG.iter().position(|(r, _)| r.as_ref().is_some_and(|r| crate::transfer_view::is_primary(r, Chosen))).unwrap_or(First)

}

impl ConflictView {
	fn own_width(&self) -> f32 {
		if self.list.len() == 1 { 480.0f32 } else { 640.0f32 }
	}

	fn send(&mut self, Answer: Option<Vec<Resolve>>) {
		if let Some(r) = self.reply.borrow_mut().take() {
			let _ = r.send(Answer);
		}
	}

	fn answer(&mut self, Answer: Option<Vec<Resolve>>, Window: &mut Window, Cx: &mut Context<Self>) {

		self.send(Answer);
		close(Window, Cx);

	}

	fn all(&mut self, r: Resolve, Window: &mut Window, Cx: &mut Context<Self>) {

		let V = vec![r; self.list.len()];
		self.answer(Some(V), Window, Cx);

	}

	fn newer(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let V = self
			.list
			.iter()
			.map(|c| match (c.src_time, c.dst_time) {
				(Some(A), Some(B)) if A > B && !c.mismatched() && !cloud_folder(c) => Resolve::Replace,
				_ => Resolve::Skip,
			})
			.collect();
		self.answer(Some(V), Window, Cx);

	}

	fn pick_big(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {
		match BIG[Ix].0.clone() {
			Some(r) => self.all(r, Window, Cx),
			None => {
				self.each = true;
				Cx.notify();
			}
		}
	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let First = usize::from(self.list.iter().any(cloud_folder));
		let End = BIG.len() - usize::from(self.list.len() == 1);
		match Ev.keystroke.key.as_str() {
			"escape" if self.each => {
				self.each = false;
				Cx.notify();
			}
			"escape" => self.answer(None, Window, Cx),
			"enter" if self.each => {
				let c = self.choice.clone();
				self.answer(Some(c), Window, Cx);
			}
			"enter" => self.pick_big(self.hl, Window, Cx),
			"down" if !self.each => {
				self.hl = if self.hl + 1 == End { First } else { self.hl + 1 };
				Cx.notify();
			}
			"up" if !self.each => {
				self.hl = if self.hl == First { End - 1 } else { self.hl - 1 };
				Cx.notify();
			}
			_ => return,
		}
		Cx.stop_propagation();

	}
}

impl Drop for ConflictView {
	fn drop(&mut self) {
		self.send(None);
	}
}

fn label(r: &Resolve) -> &'static str {
	match r {
		Resolve::KeepBoth | Resolve::As(_) => t!("İkisini de tut"),
		Resolve::Replace => t!("Değiştir"),
		Resolve::Skip => t!("Atla"),
	}
}

fn facts(Size: u64, IsDir: bool, Time: Option<SystemTime>) -> String {

	let mut Parts = vec![if IsDir { t!("Klasör").to_string() } else { fw_core::format::size(Size) }];
	if let Some(ms) = ms(Time) {
		Parts.push(fw_core::format::datetime_full(ms));
	}
	Parts.join(" · ")

}

fn side(P: &Palette, Title: &str, Size: u64, IsDir: bool, Time: Option<SystemTime>, Newer: bool) -> Div {
	h_flex()
		.gap_1()
		.text_xs()
		.text_color(P.text_secondary)
		.child(div().w(px(56.)).flex_shrink_0().child(Title.to_string()))
		.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(facts(Size, IsDir, Time)))
		.when(Newer, |D| D.child(div().flex_shrink_0().px_1().rounded(px(3.)).bg(P.hover).text_color(P.accent).child(t!("daha yeni"))))
}

fn newer_flags(c: &Conflict) -> (bool, bool) {
	match (c.src_time, c.dst_time) {
		(Some(A), Some(B)) => (A > B, B > A),
		_ => (false, false),
	}
}

impl ConflictView {
	fn render_big(&self, P: &Palette, Cx: &mut Context<Self>) -> Div {

		let One = self.list.len() == 1;
		let Text = |r: Option<Resolve>| -> (&'static str, &'static str) {
			match (r, One) {
				(Some(Resolve::Replace), true) => (t!("Dosyayı değiştir"), t!("Gelen dosya, hedeftekinin yerine geçer")),
				(Some(Resolve::Replace), false) => (t!("Dosyaları değiştir"), t!("Gelenler, hedeftekilerin yerine geçer")),
				(Some(Resolve::Skip), true) => (t!("Bu dosyayı atla"), t!("Hedefteki olduğu gibi kalır")),
				(Some(Resolve::Skip), false) => (t!("Bu dosyaları atla"), t!("Hedeftekiler olduğu gibi kalır")),
				(Some(Resolve::KeepBoth | Resolve::As(_)), true) => (t!("İkisini de tut"), t!("Gelen dosya \"(2)\" gibi yeni bir adla eklenir")),
				(Some(Resolve::KeepBoth | Resolve::As(_)), false) => (t!("İkisini de tut"), t!("Gelenler \"(2)\" gibi yeni adlarla eklenir")),
				(None, _) => (t!("Her dosya için seç…"), t!("Boyutları ve tarihleri karşılaştırarak")),
			}
		};
		let mut Col = v_flex().px_4().gap_1();
		for (Ix, (r, icon)) in BIG.iter().enumerate() {
			if r.is_none() && One || Ix == 0 && self.list.iter().any(cloud_folder) {
				continue;
			}
			let (Title, Desc) = Text(r.clone());
			let On = Ix == self.hl;
			Col = Col.child(
				h_flex()
					.id(("big", Ix))
					.px_3()
					.py_2p5()
					.gap_3()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.border_1()
					.border_color(if On { P.border } else { gpui::transparent_black() })
					.when(On, |D| D.bg(P.hover))
					.hover(|S| S.bg(P.hover))
					.active(|S| S.bg(P.pressed))
					.cursor_pointer()
					.child(div().w(px(3.)).h(px(28.)).rounded_full().when(On, |D| D.bg(P.accent)))
					.child(Icon::new(*icon).size(icon::XL).text_color(if On { P.accent } else { P.text_secondary }))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(Title))
							.child(div().text_xs().text_color(P.text_secondary).child(Desc)),
					)
					.when(r.is_none(), |D| D.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(P.text_secondary)))
					.on_hover(Cx.listener(move |V, On: &bool, _, Cx| {
						if *On && V.hl != Ix {
							V.hl = Ix;
							Cx.notify();
						}
					}))
					.on_click(Cx.listener(move |V, _, Window, Cx| V.pick_big(Ix, Window, Cx))),
			);
		}
		Col

	}

	fn render_each(&self, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let Me = Cx.entity();
		let mut Rows = v_flex().id("conflict-list").flex_1().min_h_0().overflow_y_scroll().gap_1().px_4();
		for (I, c) in self.list.iter().take(200usize).enumerate() {
			let Name = fw_core::history::display_name(&c.src);
			let (SrcNewer, DstNewer) = newer_flags(c);
			let Options: Vec<Resolve> = if c.mismatched() || cloud_folder(c) { vec![Resolve::KeepBoth, Resolve::Skip] } else { vec![Resolve::KeepBoth, Resolve::Replace, Resolve::Skip] };
			let Current = self.choice[I].clone();
			let Me2 = Me.clone();
			Rows = Rows.child(
				h_flex()
					.px_3()
					.py_2()
					.gap_3()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.bg(P.content_bg)
					.child(Icon::new(if c.src_dir { L::Folder } else { L::File }).size(icon::LG).text_color(P.text_secondary))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.gap(px(2.))
							.child(div().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Name))
							.child(side(P, t!("Gelen"), c.src_size, c.src_dir, c.src_time, SrcNewer))
							.child(side(P, t!("Hedefte"), c.dst_size, c.dst_dir, c.dst_time, DstNewer)),
					)
					.child(div().w(px(170.)).flex_shrink_0().child(select_box(SharedString::from(format!("conflict-{I}")), P, label(&Current), move |_| {
						Options
							.iter()
							.map(|r| {
								let Me3 = Me2.clone();
								let r = r.clone();
								Choice::new(label(&r), r == Current, move |_, Cx| {
									Me3.update(Cx, |V, Cx| {
										V.choice[I] = r.clone();
										Cx.notify();
									})
								})
							})
							.collect()
					}))),
			);
		}
		if self.list.len() > 200usize {
			Rows = Rows.child(div().px_3().py_2().text_xs().text_color(P.text_secondary).child(format!("+{} · {}", self.list.len() - 200usize, t!("diğerlerinde ikisi de tutulur"))));
		}
		Rows

	}
}

fn button(P: &Palette, Id: &'static str, Text: &'static str, Primary: bool) -> Stateful<Div> {
	div()
		.id(Id)
		.min_w(px(96.))
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.cursor_pointer()
		.bg(if Primary { P.accent } else { P.hover })
		.text_color(if Primary { P.accent_text } else { P.text })
		.when(Primary, |D| D.border_2().border_color(transparent_black()))
		.when(!Primary, |D| D.border_1().border_color(P.border))
		.when(Primary, |D| D.hover(|S| P.dialog_primary_hover(S)).active(|S| S.bg(P.dialog_colored_button(P.accent, true))))
		.when(!Primary, |D| D.hover(|S| S.bg(P.dialog_button_hover())).active(|S| S.bg(P.dialog_button_pressed())))
		.child(Text)
}

impl Render for ConflictView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let N = self.list.len();
		let Folders = self.list.iter().any(cloud_folder);
		let Place = |c: Option<&Conflict>, Dst: bool| {
			if let Some(P) = c.and_then(|c| fw_core::hyperdrive::CloudPath::parse(if Dst { &c.dst } else { &c.src })).and_then(|P| P.parent()) {
				return P.name().to_owned();
			}
			c.and_then(|c| if Dst { c.dst.parent() } else { c.src.parent() }).map(fw_core::history::display_name).unwrap_or_default()
		};
		let Route = format!("{} → {}", Place(self.list.first(), false), Place(self.list.first(), true));
		let Title = if N == 1 { t!("Bu ad hedefte zaten var").to_string() } else { format!("{} {}", N, t!("öğe hedefte zaten var")) };

		let Single = (N == 1).then(|| {
			let c = &self.list[0];
			let (SrcNewer, DstNewer) = newer_flags(c);
			let Name = fw_core::history::display_name(&c.src);
			h_flex()
				.mx_6()
				.mb_3()
				.px_3()
				.py_2()
				.gap_3()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.bg(P.content_bg)
				.child(Icon::new(if c.src_dir { L::Folder } else { L::File }).size(px(22.)).text_color(P.text_secondary))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap(px(2.))
						.child(div().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Name))
						.child(side(&P, t!("Gelen"), c.src_size, c.src_dir, c.src_time, SrcNewer))
						.child(side(&P, t!("Hedefte"), c.dst_size, c.dst_dir, c.dst_time, DstNewer)),
				)
		});

		let Windowed = self.windowed;
		let Body: AnyElement = if self.each {
			self.render_each(&P, Cx).into_any_element()
		} else if Windowed {
			v_flex().id("conflict-big").min_h_0().overflow_y_scroll().child(self.render_big(&P, Cx)).into_any_element()
		} else {
			self.render_big(&P, Cx).into_any_element()
		};
		let Room = if Windowed { Window.display(Cx).map(|D| D.visible_bounds().size.height) } else { None };

		let Footer = if self.each {
			h_flex()
				.gap_2()
				.child(
					button(&P, "cf-back", t!("Geri"), false).on_click(Cx.listener(|V, _, _, Cx| {
						V.each = false;
						Cx.notify();
					})),
				)
				.child(div().flex_1())
				.child(button(&P, "cf-cancel", t!("İptal"), false).on_click(Cx.listener(|V, _, Window, Cx| V.answer(None, Window, Cx))))
				.child(button(&P, "cf-go", t!("Devam"), true).on_click(Cx.listener(|V, _, Window, Cx| {
					let c = V.choice.clone();
					V.answer(Some(c), Window, Cx);
				})))
		} else {
			h_flex()
				.gap_2()
				.items_center()
				.when(!Folders, |D| D.child(
					div()
						.id("cf-newer")
						.text_sm()
						.text_color(P.accent)
						.cursor_pointer()
						.hover(|S| S.underline())
						.child(t!("Yalnızca daha yenileri değiştir"))
						.on_click(Cx.listener(|V, _, Window, Cx| V.newer(Window, Cx))),
				))
				.child(div().flex_1())
				.child(button(&P, "cf-cancel", t!("İptal"), false).on_click(Cx.listener(|V, _, Window, Cx| V.answer(None, Window, Cx))))
		};

		div()
			.id("conflict-layer")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.when(!Windowed, |D| D.bg(hsla(0., 0., 0., 0.35)))
			.when(Windowed, |D| D.items_start())
			.occlude()
			.track_focus(&self.focus)
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_key_down(Cx.listener(|V, Ev: &KeyDownEvent, Window, Cx| V.on_key(Ev, Window, Cx)))
			.child(
				v_flex()
					.bg(P.card_bg)
					.when(!Windowed, |D| {
						D.w(px(if self.each { 640.0f32 } else { 480.0f32 })).max_h(relative(0.85f32)).rounded(theme::RADIUS).border_1().border_color(P.border).shadow_lg()
					})
					.when(Windowed, |D| {
						let Fit = |B: Bounds<Pixels>, Window: &mut Window, Cx: &mut App| {
							crate::prompt::fit_window(B, false, Window, Cx);
						};
						D.relative().w(px(self.own_width())).when_some(Room, |D, H| D.max_h(H * 0.85f32)).child(canvas(Fit, |_, _, _, _| {}).absolute().size_full())
					})
					.overflow_hidden()
					.text_color(P.text)
					.child(
						v_flex()
							.px_6()
							.pt_6()
							.pb_4()
							.gap_1()
							.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(Title))
							.child(div().text_sm().text_color(P.text_secondary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Route)),
					)
					.when(Folders, |D| D.child(div().px_6().pb_2().text_xs().text_color(P.text_secondary).child(folder_note())))
					.children(Single)
					.child(v_flex().min_h_0().flex_1().child(Body))
					.child(div().px_6().py_4().mt_3().bg(P.hover).border_t_1().border_color(P.divider).child(Footer))
					.with_animation("conflict-in", Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()), move |El, T| {
						if Windowed { El.opacity(T) } else { El.opacity(T).mt(px(10. * (1. - T))) }
					}),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{BIG, first_highlight};
	use crate::settings::ConflictPrimary as C;
	use fw_win::fastcopy::Resolve as R;

	#[test]
	fn enter_gives_the_answer_chosen_in_settings_when_every_question_is_asked_here() {

		let Lit = |Chosen, Folders| BIG[first_highlight(Chosen, Folders)].0.clone();
		assert_eq!([C::KeepBoth, C::Replace, C::Skip].map(|c| Lit(Some(c), false)), [Some(R::KeepBoth), Some(R::Replace), Some(R::Skip)]);
		assert_eq!([C::KeepBoth, C::Replace, C::Skip].map(|c| Lit(Some(c), true)), [Some(R::KeepBoth), Some(R::KeepBoth), Some(R::Skip)]);
		assert_eq!([Lit(None, false), Lit(None, true)], [Some(R::Replace), Some(R::Skip)]);

	}
}
