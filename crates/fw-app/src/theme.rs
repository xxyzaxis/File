use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_ui::look::{Look, Popup};
use fw_ui::title_bar::{Labels, Surface, TitleBar};
use fw_ui::tokens::popup as popup_colours;

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct Palette {
	pub dark: bool,
	pub window_bg: Hsla,
	pub titlebar_bg: Hsla,
	pub sidebar_bg: Hsla,
	pub content_bg: Hsla,
	pub address_bar_bg: Option<Hsla>,
	pub menu_hover_bg: Option<Hsla>,
	pub menu_hover_text: Option<Hsla>,
	pub address_bg: Hsla,
	pub toolbar_bg: Hsla,
	pub card_bg: Hsla,
	pub(crate) custom_card: bool,
	black: bool,
	pub bar_bg: Hsla,
	pub tile_bg: Hsla,
	pub tile_hover: Hsla,
	pub border: Hsla,
	pub divider: Hsla,
	pub text: Hsla,
	pub text_secondary: Hsla,
	pub text_tertiary: Hsla,
	pub accent: Hsla,
	pub accent_text: Hsla,
	pub hover: Hsla,
	pub pressed: Hsla,
	pub selection: Hsla,
	pub selection_border: Hsla,
	pub tab_active: Hsla,
	pub danger: Hsla,
	pub liquid: bool,
}

fn hex(C: u32) -> Hsla {
	rgb(C).into()
}

#[cfg(target_os = "linux")]
fn mix_rgb(C: u32, To: u32, T: f32) -> u32 {

	let Ch = |S: u32| {
		let (A, b) = (((C >> S) & 255) as f32, ((To >> S) & 255) as f32);
		((A + (b - A) * T).round() as u32).min(255) << S
	};
	Ch(16) | Ch(8) | Ch(0)

}

fn hexa(C: u32, A: f32) -> Hsla {

	let mut H: Hsla = rgb(C).into();
	H.a = A;
	H

}

static WINDOWS_ACCENT: std::sync::Mutex<Option<Option<fw_win::accent::AccentPalette>>> = std::sync::Mutex::new(None);

fn system_accent() -> Option<fw_win::accent::AccentPalette> {
	match fw_win::accent::override_color() {
		Some(C) => Some(fw_win::accent::from_color(C)),
		None => *WINDOWS_ACCENT.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(fw_win::accent::system_palette),
	}
}

fn reread_system_accent() -> bool {

	let Now = fw_win::accent::system_palette();
	let mut Seen = WINDOWS_ACCENT.lock().unwrap_or_else(|E| E.into_inner());
	let Changed = *Seen != Some(Now);
	*Seen = Some(Now);
	Changed

}

pub fn follow_system_accent(Cx: &mut App) {

	use futures::StreamExt as _;
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
	#[cfg(target_os = "linux")]
	let WalTx = Tx.clone();
	let watch = fw_win::desktop::regnotify::watch_keys_with(
		&[r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"],
		false,
		std::sync::Arc::new(move |_| {
			let _ = Tx.unbounded_send(());
		}),
	);
	#[cfg(target_os = "linux")]
	let wal = {
		let Tx = WalTx;
		std::env::var_os("HOME")
			.map(|H| std::path::PathBuf::from(H).join(".cache/wal"))
			.filter(|D| D.is_dir())
			.and_then(|D| fw_win::watch::watch_dir(&D, std::time::Duration::from_millis(100), move || {
				fw_win::accent::forget();
				let _ = Tx.unbounded_send(());
			}).ok())
	};
	Cx.spawn(async move |Cx| {
		let _watch = watch;
		#[cfg(target_os = "linux")]
		let _wal = wal;
		while Rx.next().await.is_some() {
			if !cfg!(target_os = "linux") {
				Cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
			}
			while Rx.try_recv().is_ok() {}
			if reread_system_accent() {
				log::info!("theme: Windows' accent colour changed");
				let _ = Cx.update(|Cx| {
					crate::settings::apply_window_theme(Cx);
					Cx.refresh_windows();
				});
			}
		}
	})
	.detach();

}

impl Palette {
	pub fn light() -> Self {

		let Accent = system_accent().map(|A| A.dark1()).unwrap_or(0x005FB8);
		Self {
			dark: false,
			window_bg: hexa(0xF3F3F3, 0.30),
			titlebar_bg: hexa(0xEBEBEB, 0.0),
			sidebar_bg: hexa(0xFFFFFF, 0.0),
			content_bg: hexa(0xFFFFFF, 0.50),
			address_bar_bg: None,
			menu_hover_bg: None,
			menu_hover_text: None,
			address_bg: hexa(0x000000, 0.0),
			toolbar_bg: hexa(0x000000, 0.0),
			card_bg: popup_colours::LIGHT,
			custom_card: false,
			black: false,
			bar_bg: hexa(0xF9F9F9, 0.0),
			tile_bg: hexa(0xFFFFFF, 0.70),
			tile_hover: hexa(0xF9F9F9, 0.50),
			border: hexa(0x000000, 0.07),
			divider: hexa(0x000000, 0.07),
			text: hexa(0x000000, 0.90),
			text_secondary: hexa(0x000000, 0.62),
			text_tertiary: hexa(0x000000, 0.45),
			accent: hex(Accent),
			accent_text: hex(0xFFFFFF),
			hover: hexa(0x000000, 0.04),
			pressed: hexa(0x000000, 0.07),
			selection: hexa(0x000000, 0.06),
			selection_border: hexa(Accent, 0.55),
			tab_active: hexa(0xFFFFFF, 0.70),
			danger: hex(0xC42B1C),
			liquid: false,
		}

	}

	pub fn black() -> Self {
		Self {
			window_bg: hex(0x000000),
			titlebar_bg: hexa(0x000000, 0.0),
			sidebar_bg: hexa(0x000000, 0.0),
			content_bg: hex(0x000000),
			address_bar_bg: None,
			menu_hover_bg: None,
			menu_hover_text: None,
			address_bg: hexa(0x000000, 0.0),
			toolbar_bg: hexa(0x000000, 0.0),
			card_bg: popup_colours::BLACK,
			black: true,
			bar_bg: hexa(0x000000, 0.0),
			tile_bg: hexa(0xFFFFFF, 0.04),
			tile_hover: hexa(0xFFFFFF, 0.08),
			border: hexa(0xFFFFFF, 0.14),
			divider: hexa(0xFFFFFF, 0.12),
			text: hex(0xFFFFFF),
			text_secondary: hexa(0xFFFFFF, 0.72),
			text_tertiary: hexa(0xFFFFFF, 0.50),
			hover: hexa(0xFFFFFF, 0.08),
			pressed: hexa(0xFFFFFF, 0.12),
			selection: hexa(0xFFFFFF, 0.11),
			tab_active: hexa(0xFFFFFF, 0.08),
			..Self::dark()
		}
	}

	pub fn dark() -> Self {

		let Accent = system_accent().map(|A| A.light2()).unwrap_or(0x60CDFF);
		Self {
			dark: true,
			window_bg: hexa(0x202020, 0.40),
			titlebar_bg: hexa(0x1C1C1C, 0.0),
			sidebar_bg: hexa(0x000000, 0.0),
			content_bg: hexa(0x141414, 0.45),
			address_bar_bg: None,
			menu_hover_bg: None,
			menu_hover_text: None,
			address_bg: hexa(0x000000, 0.0),
			toolbar_bg: hexa(0x000000, 0.0),
			card_bg: popup_colours::DARK,
			custom_card: false,
			black: false,
			bar_bg: hexa(0x2C2C2C, 0.0),
			tile_bg: hexa(0xFFFFFF, 0.0512),
			tile_hover: hexa(0xFFFFFF, 0.0837),
			border: hexa(0xFFFFFF, 0.08),
			divider: hexa(0xFFFFFF, 0.07),
			text: hexa(0xFFFFFF, 0.94),
			text_secondary: hexa(0xFFFFFF, 0.70),
			text_tertiary: hexa(0xFFFFFF, 0.46),
			accent: hex(Accent),
			accent_text: hexa(0x000000, 0.90),
			hover: hexa(0xFFFFFF, 0.06),
			pressed: hexa(0xFFFFFF, 0.10),
			selection: hexa(0xFFFFFF, 0.085),
			selection_border: hexa(Accent, 0.55),
			tab_active: hexa(0xFFFFFF, 0.06),
			danger: hex(0xFF99A4),
			liquid: false,
		}

	}

	pub fn stripe(&self) -> Hsla {
		Hsla { a: if self.dark { 0.035 } else { 0.03 }, ..self.text }
	}

	pub fn stripe_hover(&self) -> Hsla {
		Hsla { a: self.hover.a + self.stripe().a, ..self.hover }
	}

	pub fn dialog_button_hover(&self) -> Hsla {
		Hsla { a: 0.18, ..self.text }
	}

	pub fn dialog_button_pressed(&self) -> Hsla {
		Hsla { a: 0.28, ..self.text }
	}

	pub fn dialog_colored_border(&self) -> Hsla {
		Hsla { a: 0.6, ..self.accent_text }
	}

	pub fn dialog_primary_hover(&self, Style: StyleRefinement) -> StyleRefinement {
		Style.bg(self.dialog_colored_button(self.accent, false))
	}

	pub fn dialog_colored_button(&self, Background: Hsla, Pressed: bool) -> Hsla {

		let Tint = Hsla { h: 0., s: 0., l: if self.accent_text.l > 0.5 { 0. } else { 1. }, a: if Pressed { 0.42 } else { 0.28 } };
		let Base: Rgba = Background.into();
		Base.blend(Tint.into()).into()

	}

	pub(crate) fn for_appearance(Pref: crate::settings::ThemePref, _appearance: impl FnOnce() -> WindowAppearance) -> Self {
		match Pref {
			crate::settings::ThemePref::Light => Self::light(),
			crate::settings::ThemePref::Dark => Self::dark(),
			crate::settings::ThemePref::Black => Self::black(),
			#[cfg(target_os = "linux")]
			crate::settings::ThemePref::System => {
				if fw_win::accent::apps_use_dark() { Self::dark() } else { Self::light() }
			}
			#[cfg(not(target_os = "linux"))]
			crate::settings::ThemePref::System => {
				if fw_ui::theme::dark(_appearance()) { Self::dark() } else { Self::light() }
			}
		}
	}

	pub fn for_window(Window: &Window) -> Self {

		let mut P = Self::for_appearance(crate::settings::theme_override(), || Window.appearance());
		let ExplorerLook = crate::settings::windows_file_explorer_theme();
		if ExplorerLook && !P.dark && crate::settings::explorer_metrics() {
			P.text = hex(0x000000);
		}
		if ExplorerLook && !P.dark {
			let Material = light_explorer_uses_material();
			apply_explorer_light(&mut P, Window.is_window_active(), Material);
		}
		if crate::settings::solid_backdrop() {
			P.window_bg = solid_window_bg(&P, crate::settings::theme_override() == crate::settings::ThemePref::Black);
		}
		#[cfg(target_os = "linux")]
		if !crate::settings::solid_backdrop() {
			use crate::settings::BackdropPref;
			let A = match crate::settings::backdrop_kind() {
				BackdropPref::Mica => 0.84,
				BackdropPref::MicaAlt => 0.74,
				BackdropPref::Acrylic => 0.62,
				BackdropPref::Glass => 0.45,
				BackdropPref::Solid => 1.0,
			};
			let (Grey, Share) = if P.dark { (0x202020, 0.14) } else { (0xF3F3F3, 0.08) };
			let Base = system_accent().map_or(Grey, |Acc| mix_rgb(Grey, Acc.base(), Share));
			P.window_bg = Hsla { a: A, ..hex(Base) };
		}
		crate::themes::apply(&mut P);
		if crate::settings::theme_override() == crate::settings::ThemePref::Black {
			return P;
		}
		let Hwnd = crate::look::window::hwnd_of(Window);
		P.liquid = crate::glass::liquid(Hwnd);
		if crate::glass::shown(Hwnd) {
			(P.window_bg.a, P.content_bg.a) = glass_washes(P.dark, crate::settings::hg_surface());
			P.sidebar_bg.a = 0.0;
			if ExplorerLook {
				P.titlebar_bg.a = 0.0;
				P.address_bg = Hsla { a: glass_bar_wash(crate::settings::hg_surface()), ..P.card_bg };
				P.toolbar_bg = Hsla { a: glass_bar_wash(crate::settings::hg_surface()), ..P.card_bg };
			}
			P.bar_bg = Hsla { a: glass_bar_wash(crate::settings::hg_surface()), ..P.card_bg };
		}
		P

	}
}

impl Palette {
	pub fn matte(mut self) -> Self {

		self.window_bg = solid_window_bg(&self, black_popups());
		self

	}

	pub fn address_bar_fill(&self) -> Hsla {
		self.address_bar_bg.unwrap_or(self.content_bg)
	}

	pub fn menu_hover_fill(&self) -> Hsla {
		self.menu_hover_bg.unwrap_or(self.hover)
	}

	pub fn menu_hover_ink(&self) -> Hsla {
		self.menu_hover_text.unwrap_or(self.text)
	}
}

fn solid_window_bg(P: &Palette, BlackTheme: bool) -> Hsla {
	if BlackTheme {
		hex(0x000000)
	} else if P.dark {
		hex(0x202020)
	} else {
		hex(0xF3F3F3)
	}
}

pub fn light_explorer_uses_material() -> bool {
	!crate::settings::solid_backdrop()
}

fn apply_explorer_light(P: &mut Palette, WindowActive: bool, Material: bool) {

	if P.dark {
		return;
	}
	if Material {
		let Light = Palette::light();
		P.titlebar_bg = Light.titlebar_bg;
		P.sidebar_bg = Light.sidebar_bg;
		P.content_bg = Light.content_bg;
		P.address_bg = Light.address_bg;
		P.toolbar_bg = Light.toolbar_bg;
		P.tab_active = Light.tab_active;
		return;
	}
	P.titlebar_bg = if WindowActive { hex(0xCCDEEC) } else { hex(0xE8E8E8) };
	P.sidebar_bg = hex(0xFFFFFF);
	P.content_bg = hex(0xFFFFFF);
	P.address_bg = hex(0xF0F5F9);
	P.toolbar_bg = hex(0xFCFDFF);
	P.tab_active = if WindowActive { hex(0xF0F5F9) } else { hex(0xF8F8F8) };

}

pub fn window_material(Wanted: WindowBackgroundAppearance) -> WindowBackgroundAppearance {
	match Wanted {
		WindowBackgroundAppearance::Transparent | WindowBackgroundAppearance::Opaque => Wanted,
		_ if crate::settings::materials_available() => Wanted,
		_ => WindowBackgroundAppearance::Opaque,
	}
}

pub fn cleartype_material(Wanted: WindowBackgroundAppearance) -> WindowBackgroundAppearance {
	if cleartype_solid() { WindowBackgroundAppearance::Opaque } else { window_material(Wanted) }
}

pub fn properties_material() -> WindowBackgroundAppearance {
	if properties_acrylic() { WindowBackgroundAppearance::Blurred } else { cleartype_material(WindowBackgroundAppearance::MicaBackdrop) }
}

pub fn properties_acrylic() -> bool {
	properties_acrylic_for(cfg!(target_os = "linux"), crate::settings::backdrop_kind(), black_popups())
}

fn properties_acrylic_for(Linux: bool, Kind: crate::settings::BackdropPref, Black: bool) -> bool {
	Linux && !Black && Kind == crate::settings::BackdropPref::Acrylic
}

pub fn window_glass() -> bool {

	let Kind = if crate::glass::forced() { crate::settings::BackdropPref::Glass } else { crate::settings::backdrop_kind() };
	window_glass_for(cfg!(windows), Kind, crate::settings::glass_available(), black_popups())

}

fn window_glass_for(Windows: bool, Kind: crate::settings::BackdropPref, Available: bool, Black: bool) -> bool {
	Windows && Available && !Black && Kind == crate::settings::BackdropPref::Glass
}

pub fn cleartype_solid() -> bool {
	crate::settings::solid_cleartype() && crate::settings::solid_backdrop()
}

pub fn black_popups() -> bool {
	crate::settings::theme_override() == crate::settings::ThemePref::Black
}

pub fn popup(Cx: &App, OwnerGlass: bool, Explorer: bool) -> Popup {

	let Choice = Cx.global::<fw_ui::Theme>().material;
	let surface = Choice.resolve(OwnerGlass, Explorer, crate::settings::materials_available(),
		cfg!(windows) && crate::settings::glass_available());
	match surface {
		Popup::Mica | Popup::MicaAlt | Popup::Acrylic if black_popups() => Popup::Plain,
		_ => surface,
	}

}

fn caption_labels() -> Labels {

	use crate::t;
	use std::cell::Cell;

	thread_local! {
		static CACHE: Cell<Option<(fw_i18n::Lang, Labels)>> = const { Cell::new(None) };
	}
	let Language = fw_i18n::active();
	if let Some((Cached, labels)) = CACHE.get() && Cached == Language {
		return labels;
	}
	let labels = Labels {
		minimize: t!("Simge durumuna küçült"),
		maximize: t!("Ekranı kapla"),
		restore: t!("Geri yükle"),
		close: t!("Kapat"),
	};
	CACHE.set(Some((Language, labels)));
	labels

}

impl Palette {
	pub(crate) fn title_bar(&self, Height: Pixels, Content: impl IntoElement) -> TitleBar {
		TitleBar {
			surface: Surface::Window { background: self.titlebar_bg, text: self.text, hover: self.hover, pressed: self.pressed },
			labels: caption_labels(),
			height: Height,
			content: Content.into_any_element(),
		}
	}

	pub(crate) fn toggle_colors(&self, Idle: Hsla) -> fw_ui::toggle::Colors {
		fw_ui::toggle::Colors {
			idle: Idle, disabled: self.text_tertiary, accent: self.accent, selection: self.selection,
			selection_border: self.selection_border, hover: self.hover, pressed: self.pressed,
		}
	}

	pub(crate) fn dialog_colors(&self) -> fw_ui::dialog::Colors {
		fw_ui::dialog::Colors {
			card: self.card_bg, text: self.text, border: self.border, danger: self.danger,
			normal: [self.hover, self.dialog_button_hover(), self.dialog_button_pressed()],
			accent: [self.accent, self.dialog_colored_button(self.accent, false), self.dialog_colored_button(self.accent, true)],
			accent_text: self.accent_text,
		}
	}

	fn ui_theme(&self, FontFamily: SharedString, Material: fw_ui::look::Material) -> fw_ui::Theme {
		fw_ui::Theme {
			dark: self.dark, material: Material, card: self.popup_fill(Popup::Card, None), text: self.text,
			text_secondary: self.text_secondary, border: self.border, accent: self.accent,
			font_family: FontFamily, animations: crate::settings::animations,
		}
	}

	pub(crate) fn install(&self, Family: SharedString, Cx: &mut App) {

		let Material = crate::settings::popup_material(Cx.global::<crate::settings::Settings>().menu_material);
		let Ui = self.ui_theme(Family, Material);
		if let Some(Old) = Cx.try_global::<fw_ui::Theme>() {
			if Old.same_appearance(&Ui) {
				return;
			}
			Cx.refresh_windows();
		}
		Cx.set_global(Ui);

	}

	pub fn popup_fill(&self, surface: Popup, Glass: Option<&crate::glass_watch::PopupGlass>) -> Hsla {

		let look = Look { dark: self.dark, card: self.card_bg, tint_glass: self.custom_card, black_ground: self.black.then_some(self.window_bg) };
		look.fill(surface, Glass.is_none_or(|G| G.fallback()))

	}
}

pub fn main_window_material(Wanted: WindowBackgroundAppearance) -> WindowBackgroundAppearance {
	match Wanted {
		WindowBackgroundAppearance::Blurred if !crate::settings::materials_available() => WindowBackgroundAppearance::Blurred,
		_ => window_material(Wanted),
	}
}

pub fn style_popup(Window: &Window, Cx: &mut App, Dark: bool, SmallCorners: bool) -> isize {

	#[cfg(not(windows))]
	let _ = (Cx, SmallCorners);
	let Hwnd = crate::look::window::hwnd_of(Window);
	fw_win::window::set_dark_mode(Hwnd, Dark);
	#[cfg(windows)]
	if Hwnd != 0 {
		use fw_ui::winapi::{PopupFrame, popup_frame};
		match popup_frame(fw_win::osver::build(), SmallCorners) {
			PopupFrame::Unchanged => {}
			PopupFrame::SystemBorder => fw_win::window::set_border_color(Hwnd, 0xFFFF_FFFF),
			PopupFrame::Fit { radius_dip: RadiusDip } => {
				let Handle = Window.window_handle();
				Cx.spawn(async move |Cx| {
					if Handle.update(Cx, |_, W, _| crate::look::window::hwnd_of(W)).ok() == Some(Hwnd) {
						if let Err(E) = fw_win::window::fit_popup_frame(Hwnd, RadiusDip) {
							log::warn!("popup frame: {E}");
						}
					}
				}).detach();
			}
		}
	}
	Hwnd

}

pub fn glass_washes(Dark: bool, surface: u8) -> (f32, f32) {

	let ((W50, C50), (W100, C100)) = if Dark { ((0.18, 0.22), (0.40, 0.45)) } else { ((0.20, 0.35), (0.30, 0.50)) };
	let V = f32::from(surface.min(100));
	let Lerp = |A: f32, b: f32, T: f32| A * (1.0 - T) + b * T;
	if V <= 50.0 {
		let T = V / 50.0;
		(Lerp(0.0, W50, T), Lerp(0.0, C50, T))
	} else {
		let T = (V - 50.0) / 50.0;
		(Lerp(W50, W100, T), Lerp(C50, C100, T))
	}

}

pub fn glass_bar_wash(surface: u8) -> f32 {
	0.40 + 0.30 * f32::from(surface.min(100)) / 100.0
}

pub fn kind_color(Cat: crate::icons::Category, Dark: bool) -> Hsla {

	use crate::icons::Category::*;
	let C = match Cat {
		Folder => 0xF2B33D,
		Image => 0xAF52DE,
		Video => 0xFF375F,
		Audio => 0xFF9F0A,
		Archive => 0xA2845E,
		Code => 0x30B0C7,
		Document => 0x0A84FF,
		Spreadsheet => 0x30D158,
		Pdf => 0xFF453A,
		Executable => 0x5E5CE6,
		Text => 0x7D8FB3,
		Other => 0x8E8E93,
	};
	#[cfg(target_os = "linux")]
	if matches!(Cat, Folder) {
		if let Some(A) = system_accent() {
			return hex(if Dark { A.light2() } else { A.dark1() });
		}
	}
	let mut H = hex(C);
	if !Dark && matches!(Cat, Folder) {
		H.l *= 0.92;
	}
	H

}

pub fn selected_item(P: &Palette, Cx: &App) -> Hsla {
	selected_item_at(P, Cx.try_global::<crate::settings::Settings>().map_or(0, |S| S.selection_accent))
}

fn selected_item_at(P: &Palette, Percent: u8) -> Hsla {
	if Percent == 0 { P.selection } else { Hsla { a: f32::from(Percent.min(60)) / 100., ..P.accent } }
}

pub fn selection_pill(P: &Palette) -> Div {
	selection_pill_joined(P, false, false)
}

pub fn selection_pill_joined(P: &Palette, Above: bool, Below: bool) -> Div {

	let (Top, Bottom) = pill_insets(Above, Below);
	let R = px(1.5);
	div()
		.absolute()
		.left(px(0.))
		.top(px(Top))
		.bottom(px(Bottom))
		.w(px(3.))
		.when(!Above, |D| D.rounded_tl(R).rounded_tr(R))
		.when(!Below, |D| D.rounded_bl(R).rounded_br(R))
		.bg(P.accent)

}

pub fn pill_insets(Above: bool, Below: bool) -> (f32, f32) {
	(if Above { 1. } else { 8. }, if Below { 1. } else { 8. })
}

pub use fw_ui::tokens::radius::{MEDIUM as RADIUS, SMALL as RADIUS_SM};
pub const ROW_H: Pixels = px(30.);
pub use fw_ui::tokens::caption::HEIGHT as TITLEBAR_H;

pub fn wash(Base: Hsla, Top: Hsla, Amount: f32) -> Hsla {

	let (b, T) = (Base.to_rgb(), Top.to_rgb());
	let A = Amount.clamp(0., 1.) * T.a;
	let Out = A + b.a * (1. - A);
	if Out <= 0. {
		return Base;
	}
	let Ch = |Tc: f32, Bc: f32| (Tc * A + Bc * b.a * (1. - A)) / Out;
	Rgba { r: Ch(T.r, b.r), g: Ch(T.g, b.g), b: Ch(T.b, b.b), a: Out }.into()

}

pub fn accent_wash_amount(P: &Palette) -> f32 {
	if P.dark { 0.12 } else { 0.08 }
}

pub fn titlebar_h() -> Pixels {
	if crate::settings::compact_window() { fw_ui::tokens::caption::COMPACT_HEIGHT } else { TITLEBAR_H }
}

pub fn address_row_h(Explorer: bool) -> f32 {
	if Explorer {
		60.
	} else if crate::settings::compact_window() {
		40.
	} else {
		48.
	}
}

pub fn command_button_px() -> f32 {
	if crate::settings::command_bar_height() == 36 { 28. } else { 32. }
}

pub fn command_bar_h(Explorer: bool) -> f32 {

	if let H @ 1.. = crate::settings::command_bar_height() {
		return f32::from(H);
	}
	if Explorer {
		48.
	} else if crate::settings::compact_window() {
		38.
	} else {
		44.
	}

}

#[cfg(test)]
mod tests {
	use super::{Palette, apply_explorer_light, glass_bar_wash, glass_washes, hex, properties_acrylic_for, selected_item_at, solid_window_bg, window_glass_for};

	#[test]
	fn caption_names_follow_language_changes_in_an_open_window() {

		use fw_i18n::{Lang, active, set};
		let Previous = active();
		set(Lang::Tr);
		let Tr = super::caption_labels();
		set(Lang::En);
		let En = super::caption_labels();
		set(Previous);
		assert_eq!((Tr.minimize, Tr.maximize, Tr.restore, Tr.close), ("Simge durumuna küçült", "Ekranı kapla", "Geri yükle", "Kapat"));
		assert_eq!((En.minimize, En.maximize, En.restore, En.close), ("Minimize", "Maximize", "Restore", "Close"));

	}

	#[test]
	fn built_in_popup_colours_keep_their_original_washes() {

		use fw_ui::look::Popup;
		for (P, Card, Ground) in [(Palette::light(), 0xF9F9F9, 0xF9F9F9), (Palette::dark(), 0x2C2C2C, 0x2C2C2C),
			(Palette::black(), 0x0A0A0A, 0x000000)] {
			assert_eq!(P.popup_fill(Popup::Card, None), hex(Card));
			assert_eq!(P.popup_fill(Popup::Plain, None), hex(Ground));
			for surface in [Popup::Acrylic, Popup::Mica, Popup::MicaAlt] {
				assert_eq!(P.popup_fill(surface, None), gpui::Hsla { a: if Ground == 0 { 1. } else { 0.8 }, ..hex(Ground) });
			}
			let Fallback = P.popup_fill(Popup::Glass, None);
			assert_eq!(Fallback.a, if P.dark { 0.82 } else { 0.86 });
			let Expected = if P.dark { hex(0x1C1C1E) } else { hex(0xF5F5F7) };
			assert!((Fallback.l - Expected.l).abs() < 0.0001 && (Fallback.s - Expected.s).abs() < 0.0001);
		}

	}

	#[test]
	fn fixed_themes_ignore_the_system_and_black_keeps_its_own_card() {

		use crate::settings::ThemePref;
		for (Pref, Dark, Black) in [(ThemePref::Light, false, false), (ThemePref::Dark, true, false), (ThemePref::Black, true, true)] {
			let Palette = Palette::for_appearance(Pref, || panic!("fixed theme queried the system"));
			assert_eq!((Palette.dark, Palette.black), (Dark, Black));
		}
		assert_ne!(Palette::black().card_bg, Palette::dark().card_bg);

	}

	#[test]
	fn a_selected_file_can_take_the_accent_colour() {
		for P in [Palette::light(), Palette::dark(), Palette::black()] {
			assert_eq!(selected_item_at(&P, 0), P.selection);
			assert_eq!(selected_item_at(&P, 35), gpui::Hsla { a: 0.35, ..P.accent });
			assert_eq!(selected_item_at(&P, 255), gpui::Hsla { a: 0.6, ..P.accent });
		}
	}

	#[test]
	fn tooltip_cards_keep_the_palette_and_selected_family_together() {

		let mut Custom = Palette::dark();
		Custom.card_bg = hex(0x37253B).opacity(0.4);
		Custom.text = hex(0xFFE4E8);
		Custom.border = hex(0x775680);
		Custom.accent = hex(0x9966DD);
		for P in [Palette::light(), Palette::dark(), Palette::black(), Custom] {
			let Theme = P.ui_theme("Inal Sans".into(), fw_ui::look::Material::Mica);
			assert_eq!(Theme.dark, P.dark);
			assert_eq!(Theme.material, fw_ui::look::Material::Mica);
			assert_eq!(Theme.accent, P.accent);
			assert_eq!(Theme.selection(), gpui::Hsla { a: if P.dark { 0.45 } else { 0.32 }, ..P.accent });
			assert_eq!(Theme.card, gpui::Hsla { a: 1., ..P.card_bg });
			assert_eq!(Theme.text, P.text);
			assert_eq!(Theme.text_secondary, P.text_secondary);
			assert_eq!(Theme.border, P.border);
			assert_eq!(Theme.font_family.as_str(), "Inal Sans");
		}

	}

	#[test]
	fn other_windows_get_glass_only_for_the_glass_material_on_windows_outside_black() {

		use crate::settings::BackdropPref as B;
		assert!(window_glass_for(true, B::Glass, true, false));
		assert!(!window_glass_for(false, B::Glass, true, false));
		assert!(!window_glass_for(true, B::Glass, false, false));
		assert!(!window_glass_for(true, B::Glass, true, true));
		for Kind in [B::Mica, B::MicaAlt, B::Acrylic, B::Solid] {
			assert!(!window_glass_for(true, Kind, true, false));
		}

	}

	#[test]
	fn properties_is_see_through_only_for_acrylic_on_linux() {

		use crate::settings::BackdropPref as B;
		assert!(properties_acrylic_for(true, B::Acrylic, false));
		assert!(!properties_acrylic_for(true, B::Acrylic, true));
		assert!(!properties_acrylic_for(true, B::Mica, false));
		assert!(!properties_acrylic_for(true, B::Solid, false));
		assert!(!properties_acrylic_for(false, B::Acrylic, false));

	}

	#[test]
	fn primary_dialog_hover_does_not_cover_the_fill_or_focus_ring() {

		use gpui::{StyleRefinement, Styled};
		for P in [Palette::light(), Palette::dark(), Palette::black()] {
			let Hover = P.dialog_primary_hover(StyleRefinement::default());
			assert!(Hover.background.is_some());
			assert!(Hover.border_color.is_none());
			let Focused = P.dialog_primary_hover(StyleRefinement::default().border_color(P.text));
			assert_eq!(Focused.border_color, Some(P.text));
		}

	}

	#[test]
	fn dialog_button_hover_is_visible_on_dialog_surfaces() {

		use gpui::{Rgba, rgb};
		let mut Custom = Palette::light();
		Custom.card_bg = rgb(0xe7d8c6).into();
		Custom.text = rgb(0x303f70).into();
		for P in [Palette::light(), Palette::dark(), Palette::black(), Custom] {
			let surface: Rgba = P.card_bg.into();
			for Base in [surface, surface.blend(P.hover.into())] {
				let Normal = Base.blend(P.hover.into());
				let Hover = Base.blend(P.dialog_button_hover().into());
				let Pressed = Base.blend(P.dialog_button_pressed().into());
				let Difference = |A: Rgba, b: Rgba| (A.r - b.r).abs().max((A.g - b.g).abs()).max((A.b - b.b).abs());
				assert!(Difference(Normal, Hover) >= 0.06, "{Normal:?} -> {Hover:?}");
				assert!(Difference(Hover, Pressed) >= 0.04, "{Hover:?} -> {Pressed:?}");
			}
		}

	}

	#[test]
	fn colored_dialog_buttons_show_hover_and_keep_text_contrast() {

		use gpui::Rgba;
		let Luminance = |C: Rgba| {
			let Linear = |V: f32| if V <= 0.04045 { V / 12.92 } else { ((V + 0.055) / 1.055).powf(2.4) };
			0.2126 * Linear(C.r) + 0.7152 * Linear(C.g) + 0.0722 * Linear(C.b)
		};
		let Contrast = |A: Rgba, b: Rgba| {
			let (A, b) = (Luminance(A), Luminance(b));
			(A.max(b) + 0.05) / (A.min(b) + 0.05)
		};
		for P in [Palette::light(), Palette::dark(), Palette::black()] {
			let text: Rgba = P.accent_text.into();
			for Color in [P.accent, P.danger] {
				let Base: Rgba = Color.into();
				let Hover: Rgba = P.dialog_colored_button(Color, false).into();
				let Pressed: Rgba = P.dialog_colored_button(Color, true).into();
				let HoverBorder = Hover.blend(P.dialog_colored_border().into());
				let KeyboardBorder = Hover.blend(P.text.into());
				let Difference = |A: Rgba, b: Rgba| (A.r - b.r).abs().max((A.g - b.g).abs()).max((A.b - b.b).abs());
				assert!(Difference(Base, Hover) >= 0.06, "{Base:?} -> {Hover:?}");
				assert!(Difference(Hover, Pressed) >= 0.03, "{Hover:?} -> {Pressed:?}");
				assert!(Difference(Hover, HoverBorder) >= 0.10, "{Hover:?} -> {HoverBorder:?}");
				assert!(Difference(HoverBorder, KeyboardBorder) >= 0.10, "{HoverBorder:?} vs {KeyboardBorder:?}");
				assert!(Contrast(Hover, text) >= Contrast(Base, text) - 0.01);
			}
		}

	}

	#[test]
	fn light_explorer_look_keeps_bars_and_tabs_translucent_over_materials() {

		for Active in [false, true] {
			let mut P = Palette::light();
			apply_explorer_light(&mut P, Active, true);
			assert_eq!(P.titlebar_bg.a, 0.0, "active={Active}");
			assert_eq!(P.sidebar_bg.a, 0.0, "active={Active}");
			assert_eq!(P.address_bg.a, 0.0, "active={Active}");
			assert_eq!(P.toolbar_bg.a, 0.0, "active={Active}");
			assert!(P.content_bg.a < 1.0, "active={Active}");
			assert!(P.tab_active.a < 1.0, "active={Active}");
		}
		let mut SolidInactive = Palette::light();
		apply_explorer_light(&mut SolidInactive, false, false);
		assert_eq!(SolidInactive.titlebar_bg.a, 1.0);
		assert_eq!(SolidInactive.address_bg.a, 1.0);
		assert_eq!(SolidInactive.toolbar_bg.a, 1.0);
		assert_eq!(SolidInactive.tab_active.a, 1.0);
		assert_eq!(SolidInactive.sidebar_bg.a, 1.0);
		assert_eq!(SolidInactive.content_bg.a, 1.0);

		let mut SolidActive = Palette::light();
		apply_explorer_light(&mut SolidActive, true, false);
		assert_ne!(SolidActive.titlebar_bg, SolidInactive.titlebar_bg);
		assert_ne!(SolidActive.tab_active, SolidInactive.tab_active);
		assert_eq!(SolidActive.address_bg.a, 1.0);

	}

	#[test]
	fn solid_material_keeps_the_black_theme_pure_black() {

		assert_eq!(solid_window_bg(&Palette::black(), true), hex(0x000000));
		assert_eq!(solid_window_bg(&Palette::dark(), false), hex(0x202020));
		assert_eq!(solid_window_bg(&Palette::light(), false), hex(0xF3F3F3));

	}

	#[test]
	fn a_run_of_selected_rows_has_long_pills_with_small_gaps_and_a_lone_row_its_short_one() {

		assert_eq!(super::pill_insets(false, false), (8., 8.));
		assert_eq!(super::pill_insets(true, true), (1., 1.));
		let Gap = super::pill_insets(false, true).1 + super::pill_insets(true, false).0;
		assert_eq!(Gap, 2.);

	}

	#[test]
	fn a_bar_over_glass_always_keeps_a_wash_of_its_own() {

		assert!((glass_bar_wash(0) - 0.40).abs() < 1e-6);
		assert!((glass_bar_wash(50) - 0.55).abs() < 1e-6);
		assert!((glass_bar_wash(100) - 0.70).abs() < 1e-6);
		assert_eq!(glass_bar_wash(200), glass_bar_wash(100));
		assert!((0..=100u8).all(|v| glass_bar_wash(v) >= 0.40), "readable at every setting");

	}

	#[test]
	fn the_default_surface_is_the_shipped_veil_exactly() {

		assert_eq!(glass_washes(true, 50), (0.18, 0.22));
		assert_eq!(glass_washes(false, 50), (0.20, 0.35));
		assert_eq!(glass_washes(true, crate::settings::HG_DEFAULT[4]), (0.18, 0.22), "and 50 is what the settings default to");

	}

	#[test]
	fn the_ends_are_no_veil_and_the_mica_strength() {

		assert_eq!(glass_washes(true, 0), (0.0, 0.0));
		assert_eq!(glass_washes(false, 0), (0.0, 0.0));
		assert_eq!(glass_washes(true, 100), (0.40, 0.45));
		assert_eq!(glass_washes(false, 100), (0.30, 0.50));
		assert_eq!(glass_washes(true, 255), glass_washes(true, 100), "a value out of range counts as the end");

	}

	#[test]
	fn the_veil_only_grows_with_the_value_and_stays_a_valid_alpha() {

		for Dark in [true, false] {
			let mut Last = (-1.0f32, -1.0f32);
			for V in 0..=100u8 {
				let (W, C) = glass_washes(Dark, V);
				assert!(W >= Last.0 && C >= Last.1, "dark={Dark} v={V}: {W} {C} after {Last:?}");
				assert!((0.0..=1.0).contains(&W) && (0.0..=1.0).contains(&C));
				Last = (W, C);
			}
		}
		let (W, C) = glass_washes(true, 25);
		assert!((W - 0.09).abs() < 1e-6 && (C - 0.11).abs() < 1e-6, "{W} {C}");
		let (W, C) = glass_washes(false, 75);
		assert!((W - 0.25).abs() < 1e-6 && (C - 0.425).abs() < 1e-6, "{W} {C}");

	}
}

pub fn popup_display(Owner: &Window, Cx: &App) -> Option<DisplayId> {
	Owner.display(Cx).map(|D| D.id())
}
