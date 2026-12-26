pub mod args;
pub mod choices;
pub mod drop;
pub mod geometry;
pub mod label;
pub mod label_shadow;
pub mod links;
pub mod menu_plan;
pub mod menupoint;
pub mod size_keys;
pub mod names;
pub mod policy;
pub mod rename_check;
pub mod select;
pub mod shared;
pub mod source;
pub mod tile;
pub mod typeahead;
pub mod wall;

mod actions;
mod input;
mod menus;
pub mod open;
mod operations;
mod view;

pub use args::PreviewArgs;
pub use view::{DesktopView, Hosted};

use gpui::*;

pub const CTX: &str = "FolderView DesktopView";

gpui::actions!(foldwick_desktop, [ExtendLeft, ExtendRight, ExtendHome, ExtendEnd, IconsLarge, IconsMedium, IconsSmall]);

fn bind(Cx: &mut App) {

	Cx.bind_keys([
		KeyBinding::new("shift-left", ExtendLeft, Some("DesktopView")),
		KeyBinding::new("shift-right", ExtendRight, Some("DesktopView")),
		KeyBinding::new("shift-home", ExtendHome, Some("DesktopView")),
		KeyBinding::new("shift-end", ExtendEnd, Some("DesktopView")),
	]);
	bind_sizes(Cx);

}

fn size_action(Size: fw_core::desktop::grid::IconSize) -> Box<dyn Action> {

	use fw_core::desktop::grid::IconSize;
	match Size {
		IconSize::Large => Box::new(IconsLarge),
		IconSize::Medium => Box::new(IconsMedium),
		IconSize::Small => Box::new(IconsSmall),
	}

}

fn bind_sizes(Cx: &mut App) {

	let Ok(Context) = KeyBindingContextPredicate::parse("DesktopView") else { return };
	let Context = std::rc::Rc::new(Context);
	let Wanted: Vec<(String, fw_core::desktop::grid::IconSize)> =
		size_keys::plain_keys().into_iter().map(|(K, S)| (K.to_string(), S)).chain(size_keys::layout_keys(fw_win::keys::shifted_char)).collect();
	let mut Bindings = Vec::new();
	for (Keys, Size) in Wanted {
		match KeyBinding::load(&Keys, size_action(Size), Some(Context.clone()), false, None, Cx) {
			Ok(B) => Bindings.push(B),
			Err(E) => log::debug!("desktop: size key {Keys}: {E}"),
		}
	}
	Cx.bind_keys(Bindings);

}

pub fn init(Cx: &mut App) {

	static ONCE: std::sync::Once = std::sync::Once::new();
	ONCE.call_once(|| bind(Cx));

}

struct PreviewWindow(AnyWindowHandle);
impl Global for PreviewWindow {}

pub fn window_open(Cx: &App) -> bool {

	let Open = Cx.windows();
	Cx.try_global::<PreviewWindow>().is_some_and(|G| Open.iter().any(|W| W.window_id() == G.0.window_id()))

}

pub fn open_preview(Args: PreviewArgs, Cx: &mut App) {

	init(Cx);
	let Display = Cx.primary_display().map(|D| D.bounds());
	let Bounds = match Display {
		Some(D) => {
			let (W, H) = (D.size.width * 0.9, D.size.height * 0.9);
			Bounds::new(point(D.origin.x + (D.size.width - W) / 2., D.origin.y + (D.size.height - H) / 2.), size(W, H))
		}
		None => Bounds::new(point(px(80.), px(80.)), size(px(1280.), px(800.))),
	};
	let Title = if Args.scratch() { crate::t!("foldwick masaüstü (önizleme, deneme klasörü)") } else { crate::t!("foldwick masaüstü (önizleme)") };
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		titlebar: Some(TitlebarOptions { title: Some(Title.to_string().into()), ..Default::default() }),
		window_min_size: Some(size(px(480.), px(320.))),
		..Default::default()
	};
	match fw_ui::root::open(Opts, Cx, move |Window, Cx| Cx.new(|Cx| DesktopView::new(Args, Window, Cx))) {
		Ok((Handle, _)) => Cx.set_global(PreviewWindow(Handle)),
		Err(E) => log::error!("desktop preview: {E:#}"),
	}

}
