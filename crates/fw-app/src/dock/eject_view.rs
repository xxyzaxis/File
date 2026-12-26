use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::panel::{self as geo, CloseCause};

use super::panel_parts::Look;
use crate::glass_watch::{self, PopupGlass};
use crate::t;

pub const WIDTH: f32 = 300.0;
pub const ROW_H: f32 = 48.0;
pub const PAD: f32 = 8.0;
pub const EMPTY_H: f32 = 44.0;
pub const FAILED_FOR: Duration = Duration::from_secs(6);

#[derive(Default)]
pub struct Removables {
	pub drives: Vec<(char, String)>,
	pub busy: Option<char>,
	pub failed: Option<(char, Instant)>,
}

impl Global for Removables {}

pub fn drives(Cx: &App) -> Vec<(char, String)> {
	Cx.try_global::<Removables>().map_or_else(Vec::new, |R| R.drives.clone())
}

pub fn set_drives(Drives: Vec<(char, String)>, Cx: &mut App) -> bool {

	if !Cx.has_global::<Removables>() {
		Cx.set_global(Removables::default());
	}
	let FailedOver = Cx.global::<Removables>().failed.is_some_and(|(_, At)| At.elapsed() >= FAILED_FOR);
	if Cx.global::<Removables>().drives == Drives && !FailedOver {
		return false;
	}
	Cx.update_global::<Removables, _>(|R, _| {
		R.drives = Drives;
		if FailedOver {
			R.failed = None;
		}
	});
	true

}

pub fn read_drives() -> Vec<(char, String)> {

	if std::env::var_os("FOLDWICK_EJECT_FAKE").is_some() {
		return vec![('Z', "DENEME".to_string())];
	}
	fw_win::volume::removable_drives()

}

pub fn size_for(Count: usize) -> (f32, f32) {
	(WIDTH, 2.0 * PAD + if Count == 0 { EMPTY_H } else { Count as f32 * ROW_H })
}

pub fn row_title(Letter: char, Label: &str) -> String {

	let Label = Label.trim();
	if Label.is_empty() { format!("{Letter}:") } else { format!("{Label} ({Letter}:)") }

}

pub struct EjectView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	reported: (f32, f32),
	_obs: Subscription,
}

impl EjectView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		if !Cx.has_global::<Removables>() {
			Cx.set_global(Removables::default());
		}
		let Obs = Cx.observe_global::<Removables>(|This: &mut Self, Cx| {
			if This.shown {
				This.refit(Cx);
				Cx.notify();
			}
		});
		EjectView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			focus: Cx.focus_handle(),
			reported: size_for(drives(Cx).len()),
			_obs: Obs,
		}

	}

	pub fn size(&self, Cx: &App) -> (f32, f32) {
		size_for(drives(Cx).len())
	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn refit(&mut self, Cx: &mut Context<Self>) {

		let Size = self.size(Cx);
		if Size != self.reported {
			self.reported = Size;
			super::panel::relayout_sized(super::panel::EJECT, Size, Cx);
		}

	}

	pub fn on_open(&mut self, _dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self.reported = self.size(Cx);
		Cx.notify();

	}

	pub fn on_reopen(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = None;
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(match super::grow_host::shape_for_attach(super::panel::EJECT, Cx) {
				Some((Shape, Radius)) => PopupGlass::start_dock_panel_shaped(self.hwnd, Dark, Shape, Radius),
				None => PopupGlass::start_dock_panel(self.hwnd, Dark),
			});
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_close(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.closing = true;
		self.anim = Some((Instant::now(), false));
		Cx.notify();

	}

	pub fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = false;
		self.closing = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		Cx.notify();

	}

	fn eject(&mut self, Letter: char, Cx: &mut Context<Self>) {

		if !self.live() || Cx.global::<Removables>().busy.is_some() {
			return;
		}
		Cx.update_global::<Removables, _>(|R, _| {
			R.busy = Some(Letter);
			R.failed = None;
		});
		let Label = drives(Cx).into_iter().find(|(L, _)| *L == Letter).map(|(_, N)| N).unwrap_or_default();
		Cx.spawn(async move |_, Cx| {
			let Done = Cx
				.background_executor()
				.spawn(async move { fw_win::sta::call(Duration::from_secs(30), move || fw_win::volume::eject(Letter).map_err(|E| E.to_string())) })
				.await;
			let Failed = !matches!(Done, Some(Ok(())));
			if Failed {
				log::warn!("dock: a drive could not be removed safely: {Done:?}");
				crate::log_drive_holders(Letter);
			}
			let Now = Cx
				.background_executor()
				.spawn(async move {
					let mut Now = read_drives();
					let Until = Instant::now() + Duration::from_secs(6);
					while !Failed && Now.iter().any(|(L, _)| *L == Letter) && Instant::now() < Until {
						std::thread::sleep(Duration::from_millis(250));
						Now = read_drives();
					}
					Now
				})
				.await;
			Cx.update(|Cx| {
				let Still = Now.iter().any(|(L, _)| *L == Letter);
				let Left = Now.len();
				if !Failed && !Still {
					super::hyperisland::sources::push(fw_win::dock::hyperisland::Activity::SafeToRemove { letter: Letter, label: Label.clone() }, Cx);
				}
				Cx.update_global::<Removables, _>(|R, _| {
					R.busy = None;
					R.failed = (Failed || Still).then(|| (Letter, Instant::now()));
					R.drives = Now;
				});
				for Island in super::host::right_islands(Cx) {
					Island.update(Cx, |Me, Cx| Me.drives_changed(Cx));
				}
				if Left == 0 {
					super::panel::close(CloseCause::Chosen, Cx);
				}
			});
		})
		.detach();
		Cx.notify();

	}
}

impl Render for EjectView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Pal = super::panel::palette(Cx);
		let look = Look::of(Pal);
		let Grown = super::grow_host::view_frame(super::panel::EJECT, Window, Cx);
		let Fill = glass_watch::dock_panel_fill(look.dark, Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain));
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, Opening)), None) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
		};
		if !Frame.done || Grown.is_some_and(|G| G.moving) {
			Window.request_animation_frame();
		}
		let State = Cx.global::<Removables>();
		let (Busy, Failed) = (State.busy, State.failed.filter(|(_, At)| At.elapsed() < FAILED_FOR).map(|(L, _)| L));
		let List = State.drives.clone();
		let (Text, Secondary) = (look.pal.text().hsla(), look.pal.text_secondary().hsla());
		let (Hover, Pressed, Field) = (look.pal.hover_fill().hsla(), look.pal.press_plate().hsla(), look.pal.field_fill().hsla());
		let Danger: Hsla = gpui::rgb(0xE5484D).into();

		let mut Body = v_flex().size_full().p(px(PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px));
		if List.is_empty() {
			Body = Body.child(div().h(px(EMPTY_H)).flex().items_center().justify_center().text_color(Secondary).child(t!("Çıkarılabilecek aygıt yok")));
		}
		for (Letter, Label) in List {
			let IsBusy = Busy == Some(Letter);
			let IsFailed = Failed == Some(Letter);
			let Under = if IsBusy {
				t!("Çıkarılıyor…")
			} else if IsFailed {
				t!("Kullanımda: açık dosyaları kapatıp yeniden deneyin")
			} else {
				t!("Çıkarılabilir sürücü")
			};
			let Button = div()
				.id(("eject", Letter as usize))
				.h(px(30.))
				.px(px(12.))
				.flex()
				.items_center()
				.rounded(px(8.))
				.bg(Field)
				.when(Busy.is_none(), |D| D.cursor_pointer().hover(move |S| S.bg(Hover)).active(move |S| S.bg(Pressed)))
				.when(Busy.is_some(), |D| D.opacity(0.5))
				.child(t!("Güvenle çıkar"))
				.on_click(Cx.listener(move |This, _, _, Cx| This.eject(Letter, Cx)));
			Body = Body.child(
				h_flex()
					.h(px(ROW_H))
					.px(px(8.))
					.gap(px(10.))
					.items_center()
					.child(Icon::new(L::HardDrive).size(icon::LG).text_color(Text))
					.child(
						v_flex()
							.flex_1()
							.min_w_0()
							.child(div().truncate().child(row_title(Letter, &Label)))
							.child(div().text_size(px(11.)).truncate().text_color(if IsFailed { Danger } else { Secondary }).child(Under)),
					)
					.child(Button),
			);
		}
		div()
			.id("eject-panel")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.children(Grown.map(|G| super::grow_view::wash(&G, Fill)))
			.children(Grown.and_then(|G| super::grow_view::hairline(&G, look.pal)))
			.text_color(Text)
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				if This.live() && Ev.keystroke.key == "escape" {
					Cx.stop_propagation();
					Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx));
				}
			}))
			.child(match Grown {
				Some(G) => super::grow_view::body(&G, Body).into_any_element(),
				None => Body.into_any_element(),
			})
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{EMPTY_H, PAD, ROW_H, WIDTH, row_title, size_for};

	#[test]
	fn the_panel_is_as_high_as_its_rows_and_a_row_names_its_drive() {

		assert_eq!(size_for(0), (WIDTH, 2.0 * PAD + EMPTY_H));
		assert_eq!(size_for(1), (WIDTH, 2.0 * PAD + ROW_H));
		assert_eq!(size_for(3), (WIDTH, 2.0 * PAD + 3.0 * ROW_H));
		assert_eq!(row_title('E', "KINGSTON"), "KINGSTON (E:)");
		assert_eq!(row_title('F', "  "), "F:");

	}
}
