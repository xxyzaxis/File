use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::tasklist::{self, Task};

use crate::theme::{self, Palette};

struct Group {
	key: String,
	exe: Option<PathBuf>,
	windows: Vec<Task>,
}

pub struct BarPreview {
	groups: Vec<Group>,
	icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
	own: isize,
	front: isize,
	_watch: Option<fw_win::tasklist::TaskWatch>,
}

pub fn open(Cx: &mut App) {

	let Display = Cx.primary_display().map(|D| D.bounds());
	let (W, H) = (px(960.), px(56.));
	let Bounds = match Display {
		Some(D) => Bounds::new(point(D.origin.x + (D.size.width - W) / 2., D.origin.y + D.size.height - H - px(64.)), size(W, H)),
		None => Bounds::new(point(px(100.), px(100.)), size(W, H)),
	};
	let Opts = gpui::WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		window_background: crate::theme::window_material(WindowBackgroundAppearance::MicaBackdrop),
		..fw_ui::title_bar::window_options()
	};
	let R = fw_ui::root::open(Opts, Cx, |Window, Cx| {
		Window.set_window_title("foldwick bar (preview)");
		let Own = crate::look::window::hwnd_of(Window);
		Cx.new(|Cx| {
			let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
			let Watch = fw_win::tasklist::watch(move |_| {
				let _ = Tx.unbounded_send(());
			})
			.map_err(|E| log::warn!("bar watch: {E:#}"))
			.ok();
			Cx.spawn(async move |This, Cx| {
				use futures::StreamExt;
				while Rx.next().await.is_some() {
					if This.update(Cx, |B: &mut BarPreview, Cx| B.refresh(Cx)).is_err() {
						break;
					}
				}
			})
			.detach();
			let mut B = BarPreview { groups: Vec::new(), icons: HashMap::new(), own: Own, front: 0, _watch: Watch };
			B.refresh(Cx);
			B
		})
	});
	if let Err(E) = R {
		log::error!("bar preview: {E:#}");
	}

}

impl BarPreview {
	fn refresh(&mut self, Cx: &mut Context<Self>) {

		let Own = self.own;
		let Tasks: Vec<Task> = tasklist::tasks().into_iter().filter(|T| T.hwnd != Own).collect();
		self.front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize };
		let mut Groups: Vec<Group> = Vec::new();
		for G in &self.groups {
			Groups.push(Group { key: G.key.clone(), exe: G.exe.clone(), windows: Vec::new() });
		}
		for T in Tasks {
			let K = T.group();
			match Groups.iter_mut().find(|G| G.key == K) {
				Some(G) => G.windows.push(T),
				None => Groups.push(Group { key: K, exe: T.exe.clone(), windows: vec![T] }),
			}
		}
		Groups.retain(|G| !G.windows.is_empty());
		for G in &Groups {
			if let Some(Exe) = G.exe.clone() {
				if !self.icons.contains_key(&Exe) {
					self.icons.insert(Exe.clone(), None);
					let task = Cx.background_executor().spawn({
						let Exe = Exe.clone();
						async move { fw_win::thumbs::get_image(&Exe, 32, fw_win::thumbs::Kind::Icon).ok() }
					});
					Cx.spawn(async move |This, Cx| {
						let Some(Bgra) = task.await else { return };
						let _ = This.update(Cx, |B, Cx| {
							if let Some(Buf) = image::RgbaImage::from_raw(Bgra.width, Bgra.height, Bgra.data) {
								B.icons.insert(Exe, Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))));
								Cx.notify();
							}
						});
					})
					.detach();
				}
			}
		}
		self.groups = Groups;
		Cx.notify();

	}

	fn click(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		let Some(G) = self.groups.get(Ix) else { return };
		let Some(W) = G.windows.first() else { return };
		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, SW_RESTORE, ShowWindowAsync};
		let (Hwnd, Minimized, InFront) = (W.hwnd, W.minimized, G.windows.iter().any(|W| W.hwnd == self.front));
		Cx.spawn(async move |This, Cx| {
			let H = HWND(Hwnd as *mut _);
			unsafe {
				if InFront {
					let _ = ShowWindowAsync(H, SW_MINIMIZE);
				} else {
					if Minimized {
						let _ = ShowWindowAsync(H, SW_RESTORE);
					}
					fw_win::window::bring_to_front(Hwnd);
				}
			}
			let _ = This.update(Cx, |V, Cx| V.refresh(Cx));
		})
		.detach();

	}
}

impl Render for BarPreview {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let mut Row = h_flex().size_full().px_2().gap_1().items_center();
		for (Ix, G) in self.groups.iter().enumerate() {
			let Active = G.windows.iter().any(|W| W.hwnd == self.front);
			let Title: SharedString = G.windows.first().map(|W| W.title.clone()).unwrap_or_default().into();
			let Bar = Cx.entity().downgrade();
			let Icon: AnyElement = match G.exe.as_ref().and_then(|E| self.icons.get(E)).cloned().flatten() {
				Some(Img) => gpui::img(Img).size(px(24.)).into_any_element(),
				None => div()
					.size(px(24.))
					.rounded(px(6.))
					.bg(P.hover)
					.flex()
					.items_center()
					.justify_center()
					.text_xs()
					.child(Title.chars().next().map(String::from).unwrap_or_default())
					.into_any_element(),
			};
			Row = Row.child(
				v_flex()
					.id(("task", Ix))
					.w(px(44.))
					.h(px(44.))
					.items_center()
					.justify_center()
					.gap(px(3.))
					.rounded(theme::RADIUS_SM)
					.when(Active, |D| D.bg(P.hover))
					.hover(|S| S.bg(P.hover))
					.active(|S| S.bg(P.pressed))
					.tooltip(move |_, Cx| {
						let Some(Group) = Bar.upgrade().and_then(|B| B.read(Cx).groups.get(Ix)) else { return Cx.new(|_| gpui::EmptyView).into() };
						let Tip = Group.windows.iter().map(|W| W.title.as_str()).collect::<Vec<_>>().join("\n");
						fw_ui::tooltip::text(Tip, Cx)
					})
					.child(Icon)
					.child(div().h(px(3.)).rounded_full().w(px(if Active { 16. } else { 6. })).bg(if Active { P.accent } else { P.text_tertiary }))
					.on_click(Cx.listener(move |B, _, _, Cx| B.click(Ix, Cx))),
			);
			if G.windows.len() > 1 {
				Row = Row.child(div().text_xs().text_color(P.text_secondary).child(G.windows.len().to_string()));
			}
		}
		div().size_full().text_color(P.text).child(Row)

	}
}
