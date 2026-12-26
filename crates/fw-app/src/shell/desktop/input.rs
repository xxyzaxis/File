use std::path::PathBuf;

use gpui::*;
use fw_core::desktop::items::{ItemId, Origin};

use super::drop::{self, Accepts, DropAction, Effect, Over, Where, Why};
use super::menupoint::Via;
use super::policy::Refusal;
use super::select::{Dir, Mods, item_at, rect_of};
use super::view::{Band, BandFade, DesktopView, Drag, Press};
use super::{ExtendEnd, ExtendHome, ExtendLeft, ExtendRight, IconsLarge, IconsMedium, IconsSmall};
use crate::actions::*;

impl DesktopView {
	pub(super) fn bind_actions(&mut self, Root: Stateful<Div>, Cx: &mut Context<Self>) -> Stateful<Div> {
		Root.on_action(Cx.listener(|This, _: &SelectNext, _, Cx| This.key_move(Dir::Down, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectPrev, _, Cx| This.key_move(Dir::Up, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectLeft, _, Cx| This.key_move(Dir::Left, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectRight, _, Cx| This.key_move(Dir::Right, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectFirst, _, Cx| This.key_move(Dir::Home, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectLast, _, Cx| This.key_move(Dir::End, false, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendNext, _, Cx| This.key_move(Dir::Down, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendPrev, _, Cx| This.key_move(Dir::Up, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendLeft, _, Cx| This.key_move(Dir::Left, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendRight, _, Cx| This.key_move(Dir::Right, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendHome, _, Cx| This.key_move(Dir::Home, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendEnd, _, Cx| This.key_move(Dir::End, true, Cx)))
			.on_action(Cx.listener(|This, _: &SelectAll, _, Cx| {
				if This.renaming.is_none() {
					This.sel.select_all(&This.placed);
					Cx.notify();
				}
			}))
			.on_action(Cx.listener(|This, _: &ToggleSelection, _, Cx| {
				if let Some(c) = This.sel.cursor.clone() {
					if !This.sel.selected.remove(&c) {
						This.sel.selected.insert(c);
					}
					Cx.notify();
				}
			}))
			.on_action(Cx.listener(|This, _: &ClearSelection, Window, Cx| {
				if This.band.is_some() || This.drag.is_some() || This.press.is_some() {
					This.cancel_pointer(Cx);
					return;
				}
				if This.renaming.is_some() {
					This.cancel_rename(Window, Cx);
				} else if crate::cut_marks::cancel() {
					Cx.notify();
				} else {
					This.sel.clear();
					This.notice = None;
					This.menu_at.clear();
					Cx.notify();
				}
			}))
			.on_action(Cx.listener(|This, _: &OpenSelected, Window, Cx| {
				if This.renaming.is_some() {
					This.commit_rename(Window, Cx);
				} else {
					This.open_selection(Window, Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &Properties, _, Cx| This.properties(Cx)))
			.on_action(Cx.listener(|This, _: &CopyItems, _, Cx| This.copy_selection(fw_win::fileops::Transfer::Copy, Cx)))
			.on_action(Cx.listener(|This, _: &CutItems, _, Cx| This.copy_selection(fw_win::fileops::Transfer::Move, Cx)))
			.on_action(Cx.listener(|This, _: &PasteItems, Window, Cx| This.paste(Via::Keyboard, Window, Cx)))
			.on_action(Cx.listener(|This, _: &DeleteItems, Window, Cx| This.delete_selection(false, Window, Cx)))
			.on_action(Cx.listener(|This, _: &DeletePermanently, Window, Cx| This.delete_selection(true, Window, Cx)))
			.on_action(Cx.listener(|This, _: &RenameItem, Window, Cx| This.begin_rename(Window, Cx)))
			.on_action(Cx.listener(|This, _: &NewFolder, _, Cx| This.new_item(true, Via::Keyboard, Cx)))
			.on_action(Cx.listener(|This, _: &NewTextFile, _, Cx| This.new_item(false, Via::Keyboard, Cx)))
			.on_action(Cx.listener(|This, _: &CopyPath, _, Cx| This.copy_paths_as_text(Cx)))
			.on_action(Cx.listener(|This, _: &Undo, _, Cx| {
				if This.renaming.is_none() && !This.read_only() {
					crate::undo::undo(Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &Redo, _, Cx| {
				if This.renaming.is_none() && !This.read_only() {
					crate::undo::redo(Cx);
				}
			}))
			.on_action(Cx.listener(|This, _: &Refresh, _, Cx| This.refresh(Cx)))
			.on_action(Cx.listener(|This, _: &IconsLarge, _, Cx| This.set_icon_size(fw_core::desktop::grid::IconSize::Large, Cx)))
			.on_action(Cx.listener(|This, _: &IconsMedium, _, Cx| This.set_icon_size(fw_core::desktop::grid::IconSize::Medium, Cx)))
			.on_action(Cx.listener(|This, _: &IconsSmall, _, Cx| This.set_icon_size(fw_core::desktop::grid::IconSize::Small, Cx)))
			.on_action(Cx.listener(|This, _: &ZoomIn, _, Cx| This.step_icon_size(true, Cx)))
			.on_action(Cx.listener(|This, _: &ZoomOut, _, Cx| This.step_icon_size(false, Cx)))
			.on_action(Cx.listener(|This, _: &ShowContextMenu, Window, Cx| {
				This.menu_at.clear();
				if This.sel.selected.is_empty() {
					This.show_background_menu(Window, Cx);
				} else {
					This.show_item_menu(Window, Cx);
				}
			}))
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| This.on_key(Ev, Window, Cx)))
	}

	fn key_move(&mut self, dir: Dir, Extend: bool, Cx: &mut Context<Self>) {

		if self.renaming.is_some() {
			return;
		}
		self.typing.reset();
		self.sel.move_cursor(dir, Extend, &self.placed);
		Cx.notify();

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, _window: &mut Window, Cx: &mut Context<Self>) {

		let M = &Ev.keystroke.modifiers;
		let Altgr = M.control && M.alt;
		if self.renaming.is_none() && !Ev.is_held && alt_f4(&Ev.keystroke.key, M.alt, M.control, M.shift, M.platform) {
			let Explorer = fw_win::desktop::showdesktop::explorer_running();
			match shutdown_route(Explorer) {
				ShutdownRoute::WindowsBox => {
					if let Err(E) = std::thread::Builder::new().name("fw-shutdown-box".into()).spawn(|| {
						if let Err(E) = fw_win::dock::power::windows_shutdown_box() {
							log::info!("alt+f4: Windows' shut down box did not open: {E}");
						}
					}) {
						log::warn!("alt+f4: the thread did not start: {E}");
					}
				}
				ShutdownRoute::StartPower => {
					if !crate::dock::open_power_menu(Cx) {
						log::info!("alt+f4: the Start panel could not open");
					}
				}
			}
			Cx.stop_propagation();
			return;
		}
		if ((M.control || M.alt) && !Altgr) || M.platform || self.renaming.is_some() {
			return;
		}
		let Now = self.now_ms();
		if Ev.keystroke.key == "space" && !M.shift && !self.typing.typing(Now) {
			if !Ev.is_held {
				self.preview_toggle(Cx);
			}
			Cx.stop_propagation();
			return;
		}
		let Some(Ch) = Ev.keystroke.key_char.as_ref() else { return };
		let Names: Vec<(ItemId, String)> = {
			let ShowExt = Cx.global::<crate::settings::Settings>().show_extensions;
			self.placed.iter().filter_map(|P| self.item(&P.id).map(|It| (P.id.clone(), self.shown_name(It, ShowExt)))).collect()
		};
		if let Some(Id) = self.typing.key(Ch, Now, &Names, self.sel.cursor.as_ref()) {
			self.sel.only(&Id);
			Cx.stop_propagation();
			Cx.notify();
		}

	}

	pub(super) fn on_wheel(&mut self, Ev: &ScrollEvent, Cx: &mut Context<Self>) {

		if !Ev.modifiers.control {
			return;
		}
		let D = f32::from(Ev.delta.pixel_delta(px(40.)).y);
		let Now = self.now_ms();
		if (D > 0.0) != (self.wheel > 0.0) || Now.saturating_sub(self.wheel_ms) > 400 {
			self.wheel = 0.0;
		}
		self.wheel_ms = Now;
		self.wheel += D;
		if self.wheel.abs() >= 40.0 {
			let Up = self.wheel > 0.0;
			self.wheel = 0.0;
			self.step_icon_size(Up, Cx);
		}
		Cx.stop_propagation();

	}

	pub(super) fn cancel_pointer(&mut self, Cx: &mut Context<Self>) {
		if self.press.take().is_some() | self.band.take().is_some() | self.drag.take().is_some() | self.ext_hover.take().is_some() {
			Cx.notify();
		}
	}

	pub(super) fn on_tile_down(&mut self, Id: &ItemId, Ev: &MouseDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		let OnLabel = std::mem::take(&mut self.label_hit);
		let Slow = SlowClick {
			plain: !Ev.modifiers.control && !Ev.modifiers.shift && !Ev.modifiers.alt,
			clicks: Ev.click_count,
			was_only: self.sel.selected.len() == 1 && self.sel.is_selected(Id),
			on_label: OnLabel,
			had_focus: self.focus.is_focused(Window),
			was_renaming: self.renaming.is_some(),
		};
		self.slow_click = None;
		if crate::fluent_menu::is_open(Cx) {
			crate::fluent_menu::close(Window, Cx);
		}
		self.notice = None;
		self.menu_at.clear();
		self.typing.reset();
		self.band = None;
		self.band_fade = None;
		self.drag = None;
		self.press = None;
		if self.renaming.is_some() {
			self.commit_rename(Window, Cx);
		}
		Window.focus(&self.focus, Cx);
		let Mods = Mods { ctrl: Ev.modifiers.control, shift: Ev.modifiers.shift };
		let Single = opens_on_single_click(Cx.global::<crate::settings::Settings>().single_click, self.item(Id).is_some_and(|It| It.is_dir));
		if !Mods.ctrl && !Mods.shift && Ev.click_count >= 2 {
			self.sel.only(Id);
			if !Single {
				self.open_item(Id, Cx);
			}
			Cx.notify();
			return;
		}
		self.sel.press(Id, Mods, &self.placed);
		let OpenOnRelease = Slow.plain && Single && Ev.click_count == 1;
		self.press = Some(Press { id: Id.clone(), at: Ev.position, open_on_release: OpenOnRelease });
		if !Single && Slow.arms() {
			self.arm_slow_click(Id.clone(), Window, Cx);
		}
		Cx.notify();

	}

	fn arm_slow_click(&mut self, Id: ItemId, Window: &mut Window, Cx: &mut Context<Self>) {

		self.slow_serial += 1;
		let Serial = self.slow_serial;
		self.slow_click = Some((Id.clone(), Serial));
		#[cfg(windows)]
		let Wait = std::time::Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
		#[cfg(not(windows))]
		let Wait = std::time::Duration::from_millis(500);
		Cx.spawn_in(Window, async move |This, Cx| {
			Cx.background_executor().timer(Wait).await;
			let _ = This.update_in(Cx, |v, Window, Cx| {
				if v.slow_click.as_ref() != Some(&(Id.clone(), Serial)) {
					return;
				}
				v.slow_click = None;
				let Still = v.sel.selected.len() == 1 && v.sel.is_selected(&Id) && v.press.is_none() && v.drag.is_none() && v.renaming.is_none();
				if !Still {
					return;
				}
				if let Some(Hwnd) = v.cover.filter(|H| *H != 0)
					&& !fw_win::window::is_foreground(Hwnd)
				{
					fw_win::desktop::cover::activate(Hwnd);
				}
				v.begin_rename_of(&Id, Window, Cx);
			});
		})
		.detach();

	}

	pub(super) fn on_tile_right(&mut self, Id: &ItemId, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		self.slow_click = None;
		self.label_hit = false;
		self.press = None;
		self.band = None;
		self.band_fade = None;
		self.drag = None;
		Window.focus(&self.focus, Cx);
		if self.renaming.is_some() {
			self.commit_rename(Window, Cx);
		}
		if self.sel.is_selected(Id) {
			self.sel.cursor = Some(Id.clone());
		} else {
			self.sel.only(Id);
		}
		self.show_item_menu(Window, Cx);
		Cx.notify();

	}

	pub(super) fn on_background_down(&mut self, Ev: &MouseDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if crate::fluent_menu::is_open(Cx) {
			crate::fluent_menu::close(Window, Cx);
		}
		Window.focus(&self.focus, Cx);
		self.notice = None;
		self.menu_at.clear();
		self.typing.reset();
		self.press = None;
		self.drag = None;
		self.slow_click = None;
		if self.renaming.is_some() {
			self.commit_rename(Window, Cx);
		}
		let Additive = Ev.modifiers.control || Ev.modifiers.shift;
		if !Additive {
			self.sel.clear();
		}
		self.band_fade = None;
		let Pt = self.map.to_canvas(f32::from(Ev.position.x), f32::from(Ev.position.y));
		self.band = Some(Band { start: Pt, cur: Pt, base: self.sel.selected.clone(), additive: Additive });
		Cx.notify();

	}

	pub(super) fn on_background_right(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if let Some(Hwnd) = self.cover.filter(|H| *H != 0)
			&& !fw_win::window::is_foreground(Hwnd)
		{
			fw_win::desktop::cover::activate(Hwnd);
		}
		Window.focus(&self.focus, Cx);
		self.press = None;
		self.band = None;
		self.band_fade = None;
		self.drag = None;
		if self.renaming.is_some() {
			self.commit_rename(Window, Cx);
		}
		if !Window.modifiers().control {
			self.sel.clear();
		}
		let M = Window.mouse_position();
		self.menu_at.set(self.map.to_canvas(f32::from(M.x), f32::from(M.y)), std::time::Instant::now());
		self.show_background_menu(Window, Cx);
		Cx.notify();

	}

	pub(super) fn on_pointer_move(&mut self, Ev: &MouseMoveEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let Pt = self.map.to_canvas(f32::from(Ev.position.x), f32::from(Ev.position.y));
		let Left = Ev.pressed_button == Some(MouseButton::Left);
		if !Left {
			self.cancel_pointer(Cx);
			return;
		}
		if self.band.is_some() {
			if let Some(B) = &mut self.band {
				B.cur = Pt;
			}
			self.apply_band();
			Cx.notify();
			return;
		}
		if let Some(press) = &self.press {
			let D = Ev.position - press.at;
			if self.drag.is_none() && D.x.abs() + D.y.abs() > px(6.0f32) {
				self.begin_drag(Window, Cx);
			}
		}
		let LayoutOnly = self.drag.as_ref().is_some_and(|D| self.layout_only(&D.ids));
		let Some(D) = &mut self.drag else { return };
		let Vp = Window.viewport_size();
		let Outside = Ev.position.x < px(0.) || Ev.position.y < px(0.) || Ev.position.x > Vp.width || Ev.position.y > Vp.height;
		let OverOther = !Outside && D.files && !LayoutOnly && fw_win::window::other_window_at_cursor(crate::look::window::hwnd_of(Window));
		if (Outside || OverOther) && D.files && !LayoutOnly {
			self.leave_window_with_the_drag(Window, Cx);
			return;
		}
		D.cur = Pt;
		let Ids = D.ids.clone();
		let over = self.over_at(Pt, &Ids);
		if let Some(D) = &mut self.drag {
			D.over = over;
		}
		Cx.notify();

	}

	fn apply_band(&mut self) {

		let Some(B) = &self.band else { return };
		let (R, Base, Additive) = (rect_of(B.start, B.cur), B.base.clone(), B.additive);
		self.sel.rubber_band(&Base, R, &self.placed, Additive);

	}

	fn begin_drag(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.slow_click = None;
		let Some(press) = self.press.take() else { return };
		let Ids = self.sel.drag_ids(&press.id, &self.placed);
		if Ids.is_empty() {
			return;
		}
		let Files = Ids.iter().all(|I| self.item(I).is_some_and(|It| !It.is_virtual()));
		let Start = self.map.to_canvas(f32::from(press.at.x), f32::from(press.at.y));
		self.sel.drag_began();
		self.drag = Some(Drag { ids: Ids, grabbed: press.id, start: Start, cur: Start, over: None, files: Files });
		Cx.notify();

	}

	fn leave_window_with_the_drag(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(D) = self.drag.take() else { return };
		if self.read_only() {
			self.say(crate::t!("Dosyalar salt okunur önizlemeden sürüklenip çıkarılamaz"), Cx);
			return;
		}
		let Paths = self.paths_of(&crate::ops::from_grabbed(D.ids, Some(&D.grabbed)));
		if Paths.is_empty() {
			return;
		}
		if self.under_public(&Paths) {
			self.refuse(Refusal::NotYours, Cx);
			return;
		}
		let _ = Window;
		let UiThread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
		unsafe {
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
		}
		fw_win::sta::run_drag(move |Owner| {
			if let Err(E) = fw_win::dnd::drag_out(Owner, UiThread, &Paths) {
				log::warn!("desktop drag out: {E:#}");
			}
		});
		Cx.notify();

	}

	pub(super) fn on_pointer_up(&mut self, _ev: &MouseUpEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		if let Some(B) = self.band.take() {
			let R = rect_of(B.start, B.cur);
			if crate::settings::animations() && crate::settings::selection_fade_ms(Cx.global::<crate::settings::Settings>()) > 0 && (R.width() >= 3 || R.height() >= 3) {
				self.band_fade = Some(BandFade { rect: R, started: std::time::Instant::now() });
			}
			self.drag = None;
			self.press = None;
			if let Some(Hwnd) = self.cover.filter(|H| *H != 0)
				&& !fw_win::window::is_foreground(Hwnd)
			{
				fw_win::desktop::cover::activate(Hwnd);
			}
			Cx.notify();
			return;
		}
		if let Some(D) = self.drag.take() {
			self.press = None;
			self.finish_drag(D, Window, Cx);
			Cx.notify();
			return;
		}
		if let Some(press) = self.press.take() {
			self.sel.release();
			if press.open_on_release {
				self.sel.only(&press.id);
				self.open_item(&press.id, Cx);
			}
			Cx.notify();
		}

	}

	pub(super) fn over_at(&self, Pt: (i32, i32), Exclude: &[ItemId]) -> Option<Over> {

		let Id = item_at(&self.placed, Pt, self.expanded.as_ref(), Exclude)?;
		let It = self.item(Id)?;
		Some(Over { id: Id.clone(), accepts: self.accepts_of_item(It) })

	}

	fn layout_only(&self, Ids: &[ItemId]) -> bool {

		if self.cover.is_none() || self.backend.as_ref().is_none_or(|B| B.specs.len() < 2) {
			return false;
		}
		Ids.iter().any(|I| self.item(I).is_some_and(|It| It.is_virtual() || It.origin == Origin::Public))

	}

	fn move_icons_across(&mut self, D: &Drag, To: usize, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		if self.store.get().auto_arrange {
			return self.say(crate::t!("Otomatik düzenleme açıkken simgeler taşınamaz"), Cx);
		}
		let Delta = (D.cur.0 - D.start.0, D.cur.1 - D.start.1);
		let Items: Vec<(ItemId, (i32, i32))> = D.ids.iter().filter_map(|I| self.cell_rect_of(I).map(|R| (I.clone(), (R.left, R.top)))).collect();
		self.touch_layout();
		let Moved = fw_core::desktop::arrival::move_across(&mut self.store.edit(), &B.specs, &mut self.resolved, &Items, B.canvas, Delta, To);
		if !Moved.is_empty() {
			self.rebuild_placed();
			self.sel.retain_existing(&self.placed);
			self.schedule_save(Cx);
			self.refresh_peers(Cx);
		}
		Cx.notify();

	}

	fn finish_drag(&mut self, D: Drag, Window: &mut Window, Cx: &mut Context<Self>) {

		let Inside = self.map.contains(D.cur);
		if !Inside
			&& self.layout_only(&D.ids)
			&& let Some((To, _)) = self.backend.as_ref().and_then(|B| fw_core::desktop::arrival::monitor_under(&B.specs, B.canvas, D.cur))
		{
			return self.move_icons_across(&D, To, Cx);
		}
		let Cell = if Inside { self.grid.as_ref().and_then(|G| G.snap(D.cur.0, D.cur.1, true)).map(|(c, _, _)| c) } else { None };
		let over = D.over.clone().or_else(|| self.over_at(D.cur, &D.ids));
		let At = Where { over: over.as_ref(), cell: Cell };
		match drop::decide_icons(&D.ids, &At, D.files, self.read_only()) {
			DropAction::MoveIcons { .. } => {
				let Paths = if D.files { self.paths_of(&D.ids) } else { Vec::new() };
				if self.links_on_desktop(Paths, D.cur, Cx) {
					return;
				}
				let Delta = (D.cur.0 - D.start.0, D.cur.1 - D.start.1);
				self.move_icons(&D.ids, Delta, Cx);
			}
			DropAction::HandTo { target: Target, accepts: Accepts } => {
				let Sources = self.paths_of(&D.ids);
				self.hand_to(&Target, Accepts, Sources, Window, Cx);
			}
			DropAction::Reject(Why) => self.reject(Why, Cx),
			DropAction::TakeIn => {}
		}

	}

	pub(super) fn reject(&mut self, Why: Why, Cx: &mut Context<Self>) {

		if Why == Why::ReadOnly {
			self.refuse(Refusal::ReadOnly, Cx);
		}
		Cx.notify();

	}

	pub(super) fn on_external_move(&mut self, Ev: &DragMoveEvent<ExternalPaths>, Cx: &mut Context<Self>) {

		let Pt = self.map.to_canvas(f32::from(Ev.event.position.x), f32::from(Ev.event.position.y));
		self.ext_hover = Some(Pt);
		if let Some(dir) = self.backend.as_ref().and_then(|B| B.target_dir()) {
			let Paths: Vec<PathBuf> = Ev.drag(Cx).paths().to_vec();
			let (Action, _, _) = self.plan_external(&Paths, None, Pt);
			let TakeIn = fw_win::dnd::default_transfer(&Paths, &dir, false, false);
			let IntoFolder = match &Action {
				DropAction::HandTo { target: Target, accepts: Accepts::Folder } => self.drop_target_folder(Target, &Paths, false, false).and_then(|(_, Verdict)| Verdict.ok()),
				_ => None,
			};
			gpui_platform_windows::dnd_hint::set(match drop::effect_of(&Action, TakeIn, IntoFolder) {
				Effect::Refused => gpui_platform_windows::dnd_hint::NONE,
				Effect::Copy => gpui_platform_windows::dnd_hint::COPY,
				Effect::Move => gpui_platform_windows::dnd_hint::MOVE,
			});
		}
		Cx.notify();

	}

	pub(super) fn on_external_drop_background(&mut self, Paths: &ExternalPaths, Window: &mut Window, Cx: &mut Context<Self>) {

		let Pt = self.ext_hover.take().unwrap_or_else(|| {
			let M = Window.mouse_position();
			self.map.to_canvas(f32::from(M.x), f32::from(M.y))
		});
		self.drop_external(Paths.paths().to_vec(), None, Pt, Window, Cx);

	}

	pub(super) fn on_external_drop_on_tile(&mut self, Id: &ItemId, Paths: &ExternalPaths, Window: &mut Window, Cx: &mut Context<Self>) {

		let Pt = self.ext_hover.take().unwrap_or_else(|| {
			let M = Window.mouse_position();
			self.map.to_canvas(f32::from(M.x), f32::from(M.y))
		});
		let over = self.item(Id).map(|It| Over { id: Id.clone(), accepts: self.accepts_of_item(It) });
		self.drop_external(Paths.paths().to_vec(), over, Pt, Window, Cx);

	}

	fn own_items(&self, Paths: &[PathBuf]) -> Option<Vec<ItemId>> {

		let B = self.backend.as_ref()?;
		let Same = |A: &std::path::Path, D: &Option<PathBuf>| D.as_deref().is_some_and(|D| A.to_string_lossy().trim_end_matches('\\').eq_ignore_ascii_case(D.to_string_lossy().trim_end_matches('\\')));
		let (User, Public) = (B.dir_of(Origin::User), B.dir_of(Origin::Public));
		let mut Out = Vec::new();
		for P in Paths {
			let (Parent, Name) = (P.parent()?, P.file_name()?.to_string_lossy().into_owned());
			let Id = if Same(Parent, &User) {
				ItemId::user(&Name)
			} else if Same(Parent, &Public) {
				ItemId::public(&Name)
			} else {
				return None;
			};
			self.by_id.contains_key(&Id).then_some(())?;
			Out.push(Id);
		}
		(!Out.is_empty()).then_some(Out)

	}

	fn plan_external(&self, Paths: &[PathBuf], over: Option<Over>, Pt: (i32, i32)) -> (DropAction, Vec<ItemId>, bool) {

		let Own = self.own_items(Paths);
		let Ids = Own.clone().unwrap_or_default();
		let over = over.or_else(|| self.over_at(Pt, &[]));
		let Cell = if self.map.contains(Pt) { self.grid.as_ref().and_then(|G| G.snap(Pt.0, Pt.1, true)).map(|(c, _, _)| c) } else { None };
		let At = Where { over: over.as_ref(), cell: Cell };
		(drop::decide_external(Own.is_some(), &Ids, &At, self.read_only()), Ids, Own.is_some())

	}

	fn drop_external(&mut self, Paths: Vec<PathBuf>, over: Option<Over>, Pt: (i32, i32), Window: &mut Window, Cx: &mut Context<Self>) {

		if Paths.is_empty() {
			return;
		}
		let (Action, Ids, _) = self.plan_external(&Paths, over, Pt);
		match Action {
			DropAction::MoveIcons { .. } => {
				if self.links_on_desktop(Paths, Pt, Cx) {
					return Cx.notify();
				}
				let First = Ids.first().cloned();
				if let Some((_, R)) = First.as_ref().and_then(|F| self.cell_rect_on(F)) {
					let Centre = (R.left + R.width() / 2, R.top + R.height() / 2);
					let Delta = (Pt.0 - Centre.0, Pt.1 - Centre.1);
					self.move_icons(&Ids, Delta, Cx);
				}
			}
			DropAction::HandTo { target: Target, accepts: Accepts } => self.hand_to(&Target, Accepts, Paths, Window, Cx),
			DropAction::TakeIn => self.take_in(Paths, Pt, Window, Cx),
			DropAction::Reject(Why) => self.reject(Why, Cx),
		}
		Cx.notify();

	}
}

#[derive(Clone, Copy, Debug)]
struct SlowClick {
	plain: bool,
	clicks: usize,
	was_only: bool,
	on_label: bool,
	had_focus: bool,
	was_renaming: bool,
}

impl SlowClick {
	fn arms(self) -> bool {
		self.plain && self.clicks == 1 && self.was_only && self.on_label && self.had_focus && !self.was_renaming
	}
}

fn opens_on_single_click(Pref: crate::settings::ClickPref, IsDir: bool) -> bool {
	match Pref {
		crate::settings::ClickPref::Never | crate::settings::ClickPref::Home => false,
		crate::settings::ClickPref::Folders => IsDir,
		crate::settings::ClickPref::Always => true,
	}
}

#[cfg(test)]
mod single_click_tests {
	use super::opens_on_single_click;
	use crate::settings::ClickPref;

	#[test]
	fn the_desktop_follows_the_single_click_setting() {

		assert!(opens_on_single_click(ClickPref::Always, false));
		assert!(opens_on_single_click(ClickPref::Always, true));
		assert!(opens_on_single_click(ClickPref::Folders, true), "a folder on the desktop");
		assert!(!opens_on_single_click(ClickPref::Folders, false), "a file still takes two clicks");
		assert!(!opens_on_single_click(ClickPref::Never, true));
		assert!(!opens_on_single_click(ClickPref::Home, true), "Home only leaves the desktop alone");

	}
}

#[cfg(test)]
mod slow_click_tests {
	use super::SlowClick;

	fn press() -> SlowClick {
		SlowClick { plain: true, clicks: 1, was_only: true, on_label: true, had_focus: true, was_renaming: false }
	}

	#[test]
	fn a_click_on_the_name_of_the_only_selected_icon_arms_the_rename() {
		assert!(press().arms());
	}

	#[test]
	fn anything_else_does_not() {

		assert!(!SlowClick { clicks: 2, ..press() }.arms(), "a double click opens");
		assert!(!SlowClick { was_only: false, ..press() }.arms(), "the first click only selects");
		assert!(!SlowClick { on_label: false, ..press() }.arms(), "a click on the picture does not rename, as in Explorer");
		assert!(!SlowClick { plain: false, ..press() }.arms(), "Ctrl or Shift changes the selection");
		assert!(!SlowClick { had_focus: false, ..press() }.arms(), "a click that brings the desktop back only does that");
		assert!(!SlowClick { was_renaming: true, ..press() }.arms(), "a click that ends a rename does not start another");

	}
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ShutdownRoute {
	WindowsBox,
	StartPower,
}

pub(super) fn shutdown_route(ExplorerRunning: bool) -> ShutdownRoute {
	if ExplorerRunning { ShutdownRoute::WindowsBox } else { ShutdownRoute::StartPower }
}

pub(super) fn alt_f4(Key: &str, Alt: bool, Control: bool, Shift: bool, Platform: bool) -> bool {
	Key == "f4" && Alt && !Control && !Shift && !Platform
}

#[cfg(test)]
mod alt_f4_tests {
	use super::{ShutdownRoute, alt_f4, shutdown_route};

	#[test]
	fn only_plain_alt_f4_asks_to_shut_down() {

		assert!(alt_f4("f4", true, false, false, false));
		assert!(!alt_f4("f4", false, false, false, false), "F4 alone is the program's");
		assert!(!alt_f4("f4", true, true, false, false) && !alt_f4("f4", true, false, true, false) && !alt_f4("f4", true, false, false, true));
		assert!(!alt_f4("f3", true, false, false, false));

	}

	#[test]
	fn explorer_shows_windows_box_and_without_it_our_power_menu() {

		assert_eq!(shutdown_route(true), ShutdownRoute::WindowsBox);
		assert_eq!(shutdown_route(false), ShutdownRoute::StartPower);

	}
}
