use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::appvolume::{self, MixerApp, MixerDevice};
use fw_win::dock::IconSource;
use fw_win::dock::panel::{self as geo, CloseCause, PanelId};
use fw_win::sysstatus::Subscription;
use fw_win::sysstatus::audio;
use fw_win::sysstatus::bluetooth::{self, BluetoothSnapshot};
use fw_win::sysstatus::btaudio;
use fw_win::sysstatus::brightness::{self, BrightnessSnapshot};
use fw_win::sysstatus::media::{self, Artwork, Media, MediaSnapshot, Transport};
use fw_win::sysstatus::inuse::{self, InUse};
use fw_win::sysstatus::network::{self, Link};
use fw_win::sysstatus::power::{self, BatterySnapshot};
use fw_win::sysstatus::radio::{self, Kind as RadioKind, Power as RadioPower};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switch {
	Radio(RadioKind),
	Wired,
}
use fw_win::sysstatus::toggles::{self, PowerMode};
use fw_win::sysstatus::wifi::{self, Listing, WifiSnapshot};

use super::cc_model::{self, Area, Detail, Quick, QuickState, Section, Shown, Swap, Tile, Unfold, Words};
use super::icons::{self, IconCache};
use super::look::{Env, Palette};
use super::sysstate::{self, SysState};
use crate::glass_watch::{self, PopupGlass};
use crate::t;
use crate::theme::Palette as ThemePalette;

fn mixer_icon_source(App: &MixerApp) -> Option<IconSource> {
	match (&App.package, &App.exe) {
		_ if App.system => None,
		(Some(Id), _) => Some(IconSource::Packaged(Id.clone())),
		(None, Some(Exe)) => Some(IconSource::File(Exe.clone())),
		(None, None) => None,
	}
}

fn mixer_icon_key(Src: &IconSource, PxSize: u32) -> String {
	format!("{Src:?}@{PxSize}")
}
#[cfg(test)]
const MIXER_SLIDER_W: f32 = cc_model::SLIDER_W;

const MIXER_MIN_SLIDER_W: f32 = crate::liquid::SL_REST_W + 2.0 * crate::liquid::SL_BORDER;
const IN_USE_POLL: Duration = Duration::from_secs(3);

const WIFI_POLL: Duration = Duration::from_secs(5);

fn mixer_slider_width(PanelWidth: f32) -> f32 {

	let ChromeWidth = 2.0 * cc_model::PAD
		+ 2.0 * cc_model::DETAIL_PAD
		+ 2.0 * 8.0f32
		+ 2.0 * 8.0f32
		+ 18.0f32
		+ 30.0f32;
	(PanelWidth - ChromeWidth).max(MIXER_MIN_SLIDER_W)

}

fn without(Part: &str) -> bool {

	static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
	NAMES.get_or_init(|| std::env::var("FOLDWICK_CC_WITHOUT").map(|V| V.split(',').map(|S| S.trim().to_lowercase()).collect()).unwrap_or_default()).iter().any(|P| P == Part)

}

fn hidden(Part: &str, Cx: &App) -> bool {
	without(Part) || Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_cc_hidden.iter().any(|H| H == Part))
}

const JOIN_WAIT: Duration = Duration::from_secs(16);
const BT_WAIT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy)]
enum TileAct {
	Detail(Detail),
	Page(&'static str),
}

type RowClick = Rc<dyn Fn(&mut CcView, &mut Window, &mut Context<CcView>)>;

enum Ev {
	Media(MediaSnapshot),
	Mic(audio::AudioSnapshot),
	Mixer(Vec<MixerDevice>),
	Seen(InUse, bool, Option<PowerMode>),
	Wifi(WifiSnapshot),
	Bluetooth(BluetoothSnapshot),
	Battery(BatterySnapshot),
	Brightness(Vec<BrightnessSnapshot>),
}

struct Live {
	media: Media,
	_mic: Subscription,
	wifi: wifi::Wifi,
	_bluetooth: Subscription,
	_battery: Option<Subscription>,
	brightness: brightness::Screens,
}

#[derive(Clone)]
struct CcDrag(usize);

struct Ghost;
impl Render for Ghost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

pub struct CcView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	windows_shell: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	stops: RefCell<HashMap<(&'static str, usize), FocusHandle>>,
	mute_ask: Option<(bool, Instant)>,

	media: Option<MediaSnapshot>,
	mic: Option<audio::AudioSnapshot>,
	in_use: InUse,
	dark: bool,
	power: Option<PowerMode>,
	wifi: Option<WifiSnapshot>,
	bluetooth: Option<BluetoothSnapshot>,
	battery: Option<BatterySnapshot>,
	brightness: Vec<BrightnessSnapshot>,
	art: Option<(u64, Arc<RenderImage>)>,
	live: Option<Live>,
	_tasks: Vec<Task<()>>,

	detail: Option<Detail>,
	unfold: Unfold,
	sound_swap: Swap,
	bright_swap: Swap,
	born: Instant,
	_unfold: Option<Task<()>>,
	wifi_ask: Option<(bool, Instant)>,
	bt_ask: Option<(bool, Instant)>,
	wired: Vec<fw_win::ethernet::Adapter>,
	wired_ask: Option<bool>,
	joining: Option<(String, Instant)>,
	wifi_asking: Option<String>,
	wifi_input: Option<Entity<InputState>>,
	wifi_bad: bool,
	wifi_auto: bool,
	bt_busy: Option<(String, bool, Instant)>,
	drag: Option<usize>,
	vol_drag: Option<f32>,
	last_volume_chime: Option<Instant>,
	_volume_chime: Option<Task<()>>,
	wheel_rest: f32,
	mic_drag: Option<f32>,
	mic_mute_ask: Option<(bool, Instant)>,
	mixer: Vec<MixerDevice>,
	mixer_drag: Vec<((String, Option<String>), f32)>,
	icons: RefCell<IconCache>,
	reported: f32,
	_subs: Vec<Subscription2>,
}

type Subscription2 = gpui::Subscription;

#[derive(Default)]
struct DetailAsk(Option<(Detail, Instant)>);

impl gpui::Global for DetailAsk {}

const DETAIL_ASK_LIFE: std::time::Duration = std::time::Duration::from_secs(2);

pub fn ask_detail(detail: Detail, Cx: &mut App) {
	Cx.set_global(DetailAsk(Some((detail, Instant::now()))));
}

impl CcView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let mut Subs = vec![Cx.observe_global::<SysState>(|This, Cx| {
			if !This.dragging_speaker(Cx) {
				This.vol_drag = None;
			}
			if This.shown {
				This.drop_orphan_detail(Cx);
				This.refit(Cx);
				Cx.notify();
			}
		})];
		Subs.push(Cx.observe_global::<DetailAsk>(|This, Cx| {
			if This.shown && !This.closing && This.take_detail_ask(Cx) {
				This.refit(Cx);
				Cx.notify();
			}
		}));
		CcView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			windows_shell: false,
			anim: None,
			focus: Cx.focus_handle(),
			stops: RefCell::new(HashMap::new()),
			mute_ask: None,
			media: None,
			mic: None,
			in_use: InUse::default(),
			dark: false,
			power: None,
			wifi: None,
			bluetooth: None,
			battery: None,
			brightness: Vec::new(),
			art: None,
			live: None,
			_tasks: Vec::new(),
			detail: None,
			unfold: Unfold::folded(),
			sound_swap: Swap::at(0),
			bright_swap: Swap::at(0),
			born: Instant::now(),
			_unfold: None,
			wifi_ask: None,
			bt_ask: None,
			wired: Vec::new(),
			wired_ask: None,
			joining: None,
			wifi_asking: None,
			wifi_input: None,
			wifi_bad: false,
			wifi_auto: true,
			bt_busy: None,
			drag: None,
			vol_drag: None,
			last_volume_chime: None,
			_volume_chime: None,
			wheel_rest: 0.0,
			mic_drag: None,
			mic_mute_ask: None,
			mixer: Vec::new(),
			mixer_drag: Vec::new(),
			icons: RefCell::new(IconCache::default()),
			reported: 0.0,
			_subs: Subs,
		}

	}

	fn take_detail_ask(&mut self, Cx: &mut Context<Self>) -> bool {

		let Some(detail) = Cx.try_global::<DetailAsk>().and_then(|A| A.0).filter(|(_, At)| At.elapsed() < DETAIL_ASK_LIFE).map(|(D, _)| D) else { return false };
		Cx.set_global(DetailAsk(None));
		self.detail = Some(detail);
		self.unfold = Unfold::open();
		self._unfold = None;
		if detail == Detail::Mixer {
			self.read_mixer(Cx);
		}
		true

	}

	fn stop(&self, Key: &'static str, I: usize, Cx: &mut Context<Self>) -> FocusHandle {
		self.stops.borrow_mut().entry((Key, I)).or_insert_with(|| Cx.focus_handle().tab_stop(true)).clone()
	}

	fn tiles_now(&self, Cx: &App) -> Vec<Tile> {

		let Net = sysstate::network(Cx).filter(|_| !hidden("network", Cx));
		let Wifi = self.wifi.as_ref().filter(|_| !hidden("wifi", Cx));
		let Bt = self.bluetooth.as_ref().filter(|_| !hidden("bluetooth", Cx));
		let mut Tiles = cc_model::tiles(Net.as_ref(), Wifi, Bt, self.battery.as_ref().filter(|_| !hidden("battery", Cx)));
		if !self.wired.is_empty() && !hidden("network", Cx) && !Tiles.contains(&Tile::Network) {
			let At = Tiles.iter().position(|T| *T == Tile::Battery).unwrap_or(Tiles.len());
			Tiles.insert(At, Tile::Network);
		}
		Tiles

	}

	fn wired_card(&self) -> Option<&fw_win::ethernet::Adapter> {
		self.wired.iter().find(|A| A.enabled).or_else(|| self.wired.first())
	}

	fn read_wired(&mut self, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			let Cards = Cx.background_spawn(async { fw_win::ethernet::adapters() }).await;
			let _ = This.update(Cx, |Cc, Cx| {
				if Cc.wired != Cards {
					Cc.wired = Cards;
					Cc.refit(Cx);
					Cx.notify();
				}
			});
		})
		.detach();
	}

	fn press_wired(&mut self, Cx: &mut Context<Self>) {

		if !self.shown || self.closing || self.wired_ask.is_some() {
			return;
		}
		let Some(Card) = self.wired_card().cloned() else { return };
		let Want = !Card.enabled;
		self.wired_ask = Some(Want);
		Cx.notify();
		Cx.spawn(async move |This, Cx| {
			let Name = Card.name.clone();
			let Outcome = Cx.background_spawn(async move { fw_win::ethernet::set_enabled(&Name, Want) }).await;
			if Outcome == fw_win::ethernet::Outcome::Failed {
				log::warn!("ethernet: turning {:?} {} failed", Card.name, if Want { "on" } else { "off" });
			}
			let Cards = Cx.background_spawn(async { fw_win::ethernet::adapters() }).await;
			let _ = This.update(Cx, |Cc, Cx| {
				Cc.wired_ask = None;
				Cc.wired = Cards;
				Cc.refit(Cx);
				Cx.notify();
			});
		})
		.detach();

	}

	fn sound_sides(&self, Cx: &App) -> Vec<usize> {

		let Speaker = sysstate::audio(Cx).is_some_and(|A| A.available) && !hidden("sound", Cx);
		let Mic = self.mic.as_ref().is_some_and(|M| M.available) && !hidden("mic", Cx);
		[Speaker.then_some(0), Mic.then_some(1)].into_iter().flatten().collect()

	}

	fn sound_open(&self, Cx: &App) -> Option<usize> {

		let Sides = self.sound_sides(Cx);
		let Want = self.sound_swap.open();
		if Sides.contains(&Want) { Some(Want) } else { Sides.first().copied() }

	}

	fn quick_state(&self) -> QuickState {
		QuickState { dark: self.dark, awake: toggles::is_awake(), power: self.power, saver: self.battery.is_some_and(|B| B.saver) }
	}

	fn quick_now(&self, Cx: &App) -> Vec<Quick> {
		cc_model::quick_buttons(&|Key| hidden(Key, Cx), &self.quick_state())
	}

	fn shown_now(&self, Cx: &App) -> Shown {

		let Net = sysstate::network(Cx);
		let Audio = sysstate::audio(Cx);
		let Tiles = self.tiles_now(Cx).len();
		let (Wifi, Bt) = (self.wifi_now(), self.bt_now());
		Shown {
			in_use: self.in_use.any() && !hidden("inuse", Cx),
			tiles: Tiles,
			media: self.media.as_ref().is_some_and(|M| M.session.is_some()) && !hidden("media", Cx),
			sound: !self.sound_sides(Cx).is_empty(),
			brightness: if hidden("brightness", Cx) { 0 } else { self.brightness.iter().filter(|B| B.available).count() },
			detail: self.detail_now().map(|D| {
				let Mixer = if D == Detail::Mixer { cc_model::mixer_rows(&self.mixer_apps()) } else { 0 };
				let Asking = 2 * usize::from(D == Detail::Wifi && self.wifi_asking.is_some());
				(D, cc_model::detail_rows(D, Audio.as_ref(), self.mic.as_ref(), Wifi.as_ref(), Bt.as_ref(), Net.as_ref()) + Mixer + Asking)
			}),
		}

	}

	fn now_ms(&self) -> u64 {
		self.born.elapsed().as_millis() as u64
	}

	fn detail_now(&self) -> Option<Detail> {
		self.detail.filter(|_| self.unfold.opening() || !self.unfold.settled(self.now_ms()))
	}

	fn drop_orphan_detail(&mut self, Cx: &App) {

		let Some(D) = self.detail else { return };
		let Owned = match D {
			Detail::Outputs | Detail::Mixer => self.sound_sides(Cx).contains(&0),
			Detail::Inputs => self.sound_sides(Cx).contains(&1),
			_ => self.tiles_now(Cx).into_iter().any(|T| cc_model::detail_of(T) == Some(D)),
		};
		if !Owned {
			self.detail = None;
			self.unfold = Unfold::folded();
			self._unfold = None;
		}

	}

	fn is_open(&self, D: Detail) -> bool {
		self.detail == Some(D) && self.unfold.opening()
	}

	fn wifi_now(&self) -> Option<WifiSnapshot> {

		let mut W = self.wifi.clone()?;
		W.power = cc_model::shown_power(W.power, self.wifi_ask.map(|(On, At)| (On, At.elapsed().as_millis() as u64)));
		Some(W)

	}

	fn bt_now(&self) -> Option<BluetoothSnapshot> {

		let mut B = self.bluetooth.clone()?;
		B.power = cc_model::shown_power(B.power, self.bt_ask.map(|(On, At)| (On, At.elapsed().as_millis() as u64)));
		Some(B)

	}

	pub fn height(&self, Cx: &App) -> f32 {
		self.unfold.host_height(&self.shown_now(Cx), super::grow_host::active_for(PanelId::CONTROL_CENTRE, Cx), self.now_ms())
	}

	fn refit(&mut self, Cx: &mut Context<Self>) {

		if !self.shown {
			return;
		}
		let H = self.height(Cx);
		if (H - self.reported).abs() > 0.5 {
			self.reported = H;
			super::panel::relayout(PanelId::CONTROL_CENTRE, H, Cx);
		}

	}

	pub fn on_open(&mut self, _dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.windows_shell = fw_win::shell_switch::explorer_is_shell();
		self.anim = Some((Instant::now(), true));
		self.detail = None;
		self.unfold = Unfold::folded();
		self._unfold = None;
		self.wifi_ask = None;
		self.bt_ask = None;
		self.read_wired(Cx);
		self.joining = None;
		self.wifi_asking = None;
		self.wifi_bad = false;
		self.bt_busy = None;
		self.take_detail_ask(Cx);
		self.drag = None;
		self.vol_drag = None;
		self._volume_chime = None;
		self.mute_ask = None;
		self.mic_drag = None;
		self.mic_mute_ask = None;
		self.reported = self.height(Cx);
		self.start_live(Cx);
		Cx.notify();

	}

	pub fn on_reopen(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = None;
		if self.take_detail_ask(Cx) {
			self.refit(Cx);
		}
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	fn choose_output(&mut self, Id: &str, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		audio::set_default_output(Id);
		let Stop = self.stop("cc-devices", 0, Cx);
		Window.focus(&Stop, Cx);

	}

	pub fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.shown && self.popup.as_ref().is_none_or(|G| G.done()) {
			self.popup = Some(match super::grow_host::shape_for_attach(PanelId::CONTROL_CENTRE, Cx) {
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
		self.detail = None;
		self.unfold = Unfold::folded();
		self._unfold = None;
		self.drag = None;
		self._volume_chime = None;
		Cx.notify();

	}

	pub fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.live = None;
		self._volume_chime = None;
		self._tasks.clear();
		self.prune_mixer_icons(Cx);
		Cx.notify();

	}

	fn prune_mixer_icons(&self, Cx: &mut Context<Self>) {

		let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
		let PxSize = (18.0f32 * Scale.max(1.0)).ceil() as u32;
		let Keep: std::collections::HashSet<String> = self
			.mixer
			.iter()
			.flat_map(|Dev| &Dev.apps)
			.filter_map(mixer_icon_source)
			.map(|Src| mixer_icon_key(&Src, PxSize))
			.collect();
		let Evicted = self.icons.borrow_mut().prune_returning(64usize, |K| Keep.contains(K));
		super::tray_strip::retire(Evicted, Cx);

	}

	fn toggle_detail(&mut self, Kind: Detail, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		self.wifi_asking = None;
		match self.detail_now() {
			Some(D) if D == Kind => self.unfold.go(!self.unfold.opening(), Now, Animate),
			Some(D) if D != Detail::Outputs && Kind != Detail::Outputs && D != Detail::Mixer && Kind != Detail::Mixer => {
				self.detail = Some(Kind);
				self.unfold.go(true, Now, Animate);
			}
			_ => {
				self.detail = Some(Kind);
				self.unfold = Unfold::folded();
				self.unfold.go(true, Now, Animate);
			}
		}
		if self.is_open(Detail::Wifi)
			&& let Some(Live) = &self.live
		{
			Live.wifi.scan();
		}
		if self.is_open(Detail::Mixer) {
			self.read_mixer(Cx);
		}
		self.run_unfold(Cx);
		self.refit(Cx);
		Cx.notify();

	}

	fn read_mixer(&self, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			let Mixer = Cx.background_executor().spawn(async { appvolume::mixer() }).await;
			let _ = This.update(Cx, |Me, Cx| Me.apply(Ev::Mixer(Mixer), Cx));
		})
		.detach();
	}

	fn mixer_apps(&self) -> Vec<usize> {
		self.mixer.iter().map(|D| D.apps.len()).collect()
	}

	fn mixer_slider(&self, Slot: usize) -> Option<(&MixerDevice, Option<&MixerApp>)> {

		let (D, App) = cc_model::mixer_slot(&self.mixer_apps(), Slot)?;
		let Dev = self.mixer.get(D)?;
		Some((Dev, App.and_then(|A| Dev.apps.get(A))))

	}

	fn is_speaker(&self, Dev: &MixerDevice, Cx: &App) -> bool {
		sysstate::audio(Cx).is_some_and(|A| A.available && A.devices.iter().any(|D| D.default && D.id == Dev.id))
	}

	fn dragging_speaker(&self, Cx: &App) -> bool {
		match self.drag {
			Some(0usize) => true,
			Some(Which) if Which >= 100usize => self.mixer_slider(Which - 100usize).is_some_and(|(D, App)| App.is_none() && self.is_speaker(D, Cx)),
			_ => false,
		}
	}

	fn run_unfold(&mut self, Cx: &mut Context<Self>) {

		self._unfold = None;
		if self.unfold.opening() {
			return;
		}
		let Delay = self.unfold.remaining_ms(self.now_ms());
		if Delay == 0 {
			self.detail = None;
			return;
		}
		self._unfold = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(Delay + 1)).await;
			let _ = This.update(Cx, |Me, Cx| {
				if !Me.unfold.opening() {
					if Me.unfold.settled(Me.now_ms()) {
						Me.detail = None;
						Me.refit(Cx);
						Cx.notify();
					} else {
						Me.run_unfold(Cx);
					}
				}
			});
		}));

	}

	fn redraw_in(&self, After: Duration, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(After).await;
			let _ = This.update(Cx, |Me, Cx| {
				Me.refit(Cx);
				Cx.notify();
			});
		})
		.detach();
	}

	fn press_radio(&mut self, Kind: RadioKind, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		let Now = match Kind {
			RadioKind::WiFi => self.wifi_now().map(|W| W.power),
			RadioKind::Bluetooth => self.bt_now().map(|B| B.power),
		};
		let Some(Want) = Now.and_then(radio::toggled) else { return };
		radio::set(Kind, Want);
		let Ask = Some((Want, Instant::now()));
		match Kind {
			RadioKind::WiFi => self.wifi_ask = Ask,
			RadioKind::Bluetooth => self.bt_ask = Ask,
		}
		self.redraw_in(Duration::from_millis(cc_model::RADIO_PENDING_MS + 100), Cx);
		self.refit(Cx);
		Cx.notify();

	}

	fn choose_network(&mut self, Ssid: &str, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		let Some(N) = self.wifi.as_ref().and_then(|W| W.networks.iter().find(|N| N.ssid == Ssid)).cloned() else { return };
		if N.connected && wants_sign_in(Cx) {
			self.open_link(network::SIGN_IN_PAGE.to_string(), Cx);
		} else if N.connected {
			self.joining = None;
			self.wifi_asking = None;
			wifi::disconnect();
		} else if wifi::way_to(&N).is_some() {
			wifi::connect(Ssid);
			self.wifi_asking = None;
			self.joining = Some((Ssid.to_string(), Instant::now()));
			self.redraw_in(JOIN_WAIT + Duration::from_millis(100), Cx);
		} else if N.takes_typed_password() {
			if self.wifi_asking.as_deref() == Some(Ssid) {
				self.wifi_asking = None;
			} else {
				let Input = match &self.wifi_input {
					Some(Input) => Input.clone(),
					None => {
						let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Şifre")).masked(true));
						self._subs.push(Cx.subscribe_in(&Input, Window, |This: &mut Self, _, Ev: &InputEvent, Window, Cx| match Ev {
							InputEvent::PressEnter { .. } => This.submit_wifi_password(Window, Cx),
							InputEvent::Change => {
								if This.wifi_bad {
									This.wifi_bad = false;
									Cx.notify();
								}
							}
							_ => {}
						}));
						self.wifi_input = Some(Input.clone());
						Input
					}
				};
				Input.update(Cx, |S, Cx| {
					S.set_value("", Window, Cx);
					S.focus(Window, Cx);
				});
				self.wifi_asking = Some(Ssid.to_string());
				self.wifi_bad = false;
				self.wifi_auto = true;
			}
			self.refit(Cx);
		} else {
			return self.open_settings("ms-settings:network-wifi", Cx);
		}
		Cx.notify();

	}

	fn submit_wifi_password(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		let (Some(Ssid), Some(Input)) = (self.wifi_asking.clone(), self.wifi_input.clone()) else { return };
		let Password = Input.read(Cx).value().to_string();
		if !wifi::valid_password(&Password) {
			self.wifi_bad = true;
			return Cx.notify();
		}
		wifi::connect_with_password(&Ssid, &Password, self.wifi_auto);
		Input.update(Cx, |S, Cx| S.set_value("", Window, Cx));
		self.wifi_asking = None;
		self.joining = Some((Ssid, Instant::now()));
		self.redraw_in(JOIN_WAIT + Duration::from_millis(100), Cx);
		Window.focus(&self.focus, Cx);
		self.refit(Cx);
		Cx.notify();

	}

	fn choose_bt(&mut self, Address: &str, Connected: bool, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		let (Address, Connect) = (Address.to_string(), !Connected);
		let Asked = Address.clone();
		std::thread::spawn(move || {
			if let Err(E) = btaudio::set_connected(&Asked, Connect) {
				log::warn!("control centre: the Bluetooth device's sound was not {}: {E}", if Connect { "connected" } else { "let go" });
			}
		});
		self.bt_busy = Some((Address, Connect, Instant::now()));
		self.redraw_in(BT_WAIT + Duration::from_millis(100), Cx);
		Cx.notify();

	}

	fn start_live(&mut self, Cx: &mut Context<Self>) {

		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<Ev>();
		let TMic = Tx.clone();
		let Mic = audio::subscribe_input(move |S| {
			let _ = TMic.unbounded_send(Ev::Mic(S.clone()));
		});
		let (TMedia, TWifi, TBt, TBat, TBr) = (Tx.clone(), Tx.clone(), Tx.clone(), Tx.clone(), Tx);
		let Wifi = wifi::subscribe(move |S| {
			let _ = TWifi.unbounded_send(Ev::Wifi(S.clone()));
		});
		let media = media::subscribe(move |S| {
			let _ = TMedia.unbounded_send(Ev::Media(S.clone()));
		});
		let Bluetooth = bluetooth::subscribe(move |S| {
			let _ = TBt.unbounded_send(Ev::Bluetooth(S.clone()));
		});
		let Now = power::read();
		self.battery = Some(Now);
		let Battery = Now.present.then(|| {
			power::subscribe(move |B| {
				let _ = TBat.unbounded_send(Ev::Battery(B));
			})
		});
		let External = Cx.try_global::<crate::settings::Settings>().is_none_or(|S| S.dock_monitor_brightness);
		let Brightness = brightness::open_all(External, move |List| {
			let _ = TBr.unbounded_send(Ev::Brightness(List.to_vec()));
		});
		self.live = Some(Live { media, _mic: Mic, wifi: Wifi, _bluetooth: Bluetooth, _battery: Battery, brightness: Brightness });
		network::refresh();
		let Events = Cx.spawn(async move |This, Cx| {
			while let Some(Ev) = Rx.next().await {
				if This.update(Cx, |Me, Cx| Me.apply(Ev, Cx)).is_err() {
					break;
				}
			}
		});
		let Poll = Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(WIFI_POLL).await;
				let Ok(Wifi) = This.update(Cx, |Me, Cx| Me.shown && matches!(sysstate::network(Cx).map(|n| n.link), Some(Link::WiFi { .. }))) else { break };
				if Wifi {
					network::refresh();
				}
			}
		});
		let Seen = Cx.spawn(async move |This, Cx| {
			loop {
				let Read = Cx.background_executor().spawn(async { (inuse::read(), toggles::is_dark(), toggles::power_mode()) }).await;
				if This.update(Cx, |Me, Cx| Me.apply(Ev::Seen(Read.0, Read.1, Read.2), Cx)).is_err() {
					break;
				}
				Cx.background_executor().timer(IN_USE_POLL).await;
				let Ok(shown) = This.update(Cx, |Me, Cx| {
					if Me.shown && Me.is_open(Detail::Mixer) {
						Me.read_mixer(Cx);
					}
					Me.shown
				}) else {
					break;
				};
				if !shown {
					break;
				}
			}
		});
		let Tick = Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_secs(1)).await;
				let Ok(shown) = This.update(Cx, |Me, Cx| {
					if Me.shown && Me.media.as_ref().is_some_and(|M| M.timeline.is_some() && M.session.as_ref().is_some_and(|S| S.playing)) {
						Cx.notify();
					}
					Me.shown
				}) else {
					break;
				};
				if !shown {
					break;
				}
			}
		});
		self._tasks = vec![Events, Poll, Seen, Tick];

	}

	fn apply(&mut self, Ev: Ev, Cx: &mut Context<Self>) {

		match Ev {
			Ev::Media(M) => {
				let Id = M.session.as_ref().and_then(|S| S.artwork.as_ref()).map(|A| A.id);
				if Id != self.art.as_ref().map(|A| A.0) {
					let New = Id.and_then(|Id| M.session.as_ref().and_then(|S| S.artwork.as_deref()).and_then(art_image).map(|I| (Id, I)));
					let Old = std::mem::replace(&mut self.art, New);
					super::tray_strip::retire(Old.map(|(_, I)| I).into_iter().collect(), Cx);
				}
				self.media = Some(M);
			}
			Ev::Mic(M) => {
				if self.drag != Some(2usize) {
					self.mic_drag = None;
				}
				self.mic = Some(M);
			}
			Ev::Mixer(Mixer) => {
				if !self.drag.is_some_and(|D| D >= 100usize) {
					self.mixer_drag.clear();
					self.mixer = Mixer;
					let Over = self.icons.borrow().len() > 64usize;
					if Over {
						self.prune_mixer_icons(Cx);
					}
				}
			}
			Ev::Seen(Using, Dark, Power) => {
				self.in_use = Using;
				self.dark = Dark;
				self.power = Power;
			}
			Ev::Wifi(W) => {
				if self.wifi_ask.is_some_and(|(On, _)| (W.power == RadioPower::On) == On) {
					self.wifi_ask = None;
				}
				if self.joining.as_ref().is_some_and(|(Ssid, _)| W.connected().is_some_and(|N| N.ssid == *Ssid)) {
					self.joining = None;
				}
				self.wifi = Some(W);
			}
			Ev::Bluetooth(B) => {
				if self.bt_ask.is_some_and(|(On, _)| (B.power == RadioPower::On) == On) {
					self.bt_ask = None;
				}
				self.bluetooth = Some(B);
			}
			Ev::Battery(B) => self.battery = Some(B),
			Ev::Brightness(List) => {
				self.brightness.truncate(List.len());
				for (I, B) in List.into_iter().enumerate() {
					let Old = self.brightness.get(I).copied();
					if self.drag != Some(50usize + I) && (B.available || !Old.is_some_and(|O| O.available)) {
						if I < self.brightness.len() {
							self.brightness[I] = B;
						} else {
							self.brightness.push(B);
						}
					}
				}
			}
		}
		self.drop_orphan_detail(Cx);
		self.refit(Cx);
		Cx.notify();

	}

	fn open_settings(&mut self, Uri: &'static str, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.closing = true;
		open_uri(Uri);
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn press_quick(&mut self, Q: Quick, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		match Q {
			Quick::Dark => {
				self.dark = !self.dark;
				toggles::set_dark(self.dark);
			}
			Quick::Awake => toggles::set_awake(!toggles::is_awake()),
			Quick::Power => {
				if let Some(Page) = Q.page_at(&self.quick_state()) {
					self.open_settings(Page, Cx);
					return;
				}
				if let Some(Next) = self.power.map(toggles::next_mode)
					&& toggles::set_power_mode(Next)
				{
					self.power = Some(Next);
				}
			}
			Quick::Project => {
				self.closing = true;
				std::thread::spawn(|| {
					if let Err(E) = std::process::Command::new("DisplaySwitch.exe").spawn() {
						log::warn!("control centre: Windows' project panel did not start: {E}");
					}
				});
				Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));
				return;
			}
			Quick::NightLight | Quick::Focus | Quick::Airplane | Quick::Cast => {
				if let Some(Page) = Q.page() {
					self.open_settings(Page, Cx);
				}
				return;
			}
		}
		Cx.notify();

	}

	fn open_edit(&mut self, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.closing = true;
		super::actions::run_foldwick(vec!["--settings=dock/tray".to_string()]);
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn press_sound_head(&mut self, Side: usize, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		if self.sound_open(Cx) != Some(Side) {
			self.sound_swap.go(Side, self.now_ms(), crate::settings::animations());
			if self.detail.is_some_and(|D| D.upwards() && D != Detail::Mixer) && self.unfold.opening() {
				self.detail = Some(if Side == 0 { Detail::Outputs } else { Detail::Inputs });
			}
			self.refit(Cx);
			return Cx.notify();
		}
		if Side == 0 {
			let Muted = sysstate::audio(Cx).is_some_and(|A| A.muted);
			let Want = cc_model::mute_target(Muted, self.mute_ask.map(|(V, At)| (V, At.elapsed().as_millis() as u64)));
			self.mute_ask = Some((Want, Instant::now()));
			audio::set_muted(Want);
		} else {
			let Muted = self.mic.as_ref().is_some_and(|A| A.muted);
			let Want = cc_model::mute_target(Muted, self.mic_mute_ask.map(|(V, At)| (V, At.elapsed().as_millis() as u64)));
			self.mic_mute_ask = Some((Want, Instant::now()));
			audio::set_input_muted(Want);
		}

	}

	fn press_screen(&mut self, Index: usize, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.bright_swap.go(Index, self.now_ms(), crate::settings::animations());
		Cx.notify();

	}

	fn choose_input(&mut self, Id: &str, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		audio::set_default_input(Id);
		let Stop = self.stop("cc-devices", 0, Cx);
		Window.focus(&Stop, Cx);

	}

	fn open_link(&mut self, Url: String, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.closing = true;
		std::thread::spawn(move || {
			super::panel_parts::open_now(&format!("control centre: cannot open {Url}"), move || fw_win::shell::open(Path::new(&Url)));
		});
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn start_snip(&mut self, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.closing = true;
		Cx.defer(|Cx| {
			super::panel::close(CloseCause::Chosen, Cx);
			crate::snip::start_after(Duration::from_millis(350), Cx);
		});

	}

	fn open_windows_panel(&mut self, Cx: &mut Context<Self>) {

		if !self.shown || self.closing {
			return;
		}
		self.closing = true;
		Cx.defer(|Cx| {
			super::panel::close(CloseCause::Chosen, Cx);
			Cx.spawn(async move |Cx| {
				Cx.background_executor().timer(Duration::from_millis(350)).await;
				if !fw_win::dock::triggers::quick_settings() {
					log::warn!("control centre: the keys that open Windows' quick settings were not accepted");
				}
			})
			.detach();
		});

	}

	fn play_volume_chime(&mut self) {

		self._volume_chime = None;
		self.last_volume_chime = Some(Instant::now());
		audio::play_volume_feedback();

	}

	fn play_volume_chime_step(&mut self, Cx: &mut Context<Self>) {

		if !volume_preview_wanted(Cx) {
			return;
		}
		let Since = self.last_volume_chime.map(|At| At.elapsed().as_millis() as u64);
		match cc_model::volume_chime_delay(Since) {
			None => self.play_volume_chime(),
			Some(WaitMs) => {
				self._volume_chime = Some(Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(Duration::from_millis(WaitMs)).await;
					let _ = This.update(Cx, |Me, _| {
						if Me.shown && !Me.closing {
							Me.play_volume_chime();
						}
					});
				}));
			}
		}

	}

	fn drag_to(&mut self, Which: usize, Fraction: f32, Cx: &mut Context<Self>) -> bool {

		let mut VolumeChanged = false;
		match Which {
			0usize => {
				let A = sysstate::audio(Cx);
				let Steps = A.as_ref().map_or(0, |A| A.steps);
				let V = audio::slider_to_volume(Fraction, Steps);
				let Prev = self.vol_drag.or_else(|| A.as_ref().map(|A| audio::slider_to_volume(A.volume, Steps)));
				let Unmute = A.is_some_and(|A| A.muted) && V > 0.0;
				if self.vol_drag != Some(V) {
					self.vol_drag = Some(V);
					audio::set_volume(Fraction);
					if Unmute {
						audio::set_muted(false);
					}
					VolumeChanged = Prev != Some(V) || Unmute;
				}
			}
			App if App >= 100usize => {
				let Some((Device, Name, Speaker)) = self.mixer_slider(App - 100usize).map(|(D, A)| (D.id.clone(), A.map(|A| A.name.clone()), A.is_none() && self.is_speaker(D, Cx))) else {
					Cx.notify();
					return false;
				};
				if Speaker {
					return self.drag_to(0usize, Fraction, Cx);
				}
				let Level = Fraction.clamp(0.0, 1.0);
				match &Name {
					Some(N) => appvolume::set_mixer_level(&Device, N, Level),
					None => appvolume::set_device_level(&Device, Level),
				}
				cc_model::mixer_set(&mut self.mixer_drag, (Device, Name), Level);
			}
			2usize => {
				let Steps = self.mic.as_ref().map_or(0, |A| A.steps);
				let V = audio::slider_to_volume(Fraction, Steps);
				if self.mic_drag != Some(V) {
					self.mic_drag = Some(V);
					audio::set_input_volume(Fraction);
				}
			}
			Screen if (50usize..100usize).contains(&Screen) => {
				let Index = Screen - 50usize;
				if let (Some(B), Some(Live)) = (self.brightness.get_mut(Index), self.live.as_ref()) {
					let Raw = B.value_at(Fraction);
					if Raw != B.value {
						B.value = Raw;
						Live.brightness.set(Index, Raw);
					}
				}
			}
			_ => {}
		}
		Cx.notify();
		VolumeChanged

	}

	fn slider_wheel(&mut self, Which: usize, Ev: &ScrollEvent, Cx: &mut Context<Self>) {

		let Lines = match Ev.delta {
			ScrollDelta::Lines(P) => if P.y != 0.0 { P.y } else { P.x },
			ScrollDelta::Pixels(P) => f32::from(P.y) / 16.0,
		};
		let Notches = fw_win::appvolume::take_notches(&mut self.wheel_rest, fw_win::appvolume::notches_of_lines(Lines, fw_win::appvolume::wheel_lines()));
		Cx.stop_propagation();
		if Notches == 0 {
			return;
		}
		let Some((mut Frac, Parts)) = self.slider_state(Which, Cx) else { return };
		let Key = if Notches > 0 { "up" } else { "down" };
		for _ in 0..Notches.unsigned_abs() {
			Frac = cc_model::slider_key(Frac, Key, false, Parts).unwrap_or(Frac);
		}
		if self.drag_to(Which, Frac, Cx) && Which == 0usize {
			self.play_volume_chime_step(Cx);
		}

	}

	fn slider_state(&self, Which: usize, Cx: &App) -> Option<(f32, u32)> {
		match Which {
			0usize => {
				let A = sysstate::audio(Cx)?;
				Some((audio::volume_to_slider(self.vol_drag.unwrap_or(A.volume)), cc_model::slider_parts(A.steps)))
			}
			2usize => self.mic.as_ref().map(|A| (audio::volume_to_slider(self.mic_drag.unwrap_or(A.volume)), cc_model::slider_parts(A.steps))),
			App if App >= 100usize => {
				let (D, A) = self.mixer_slider(App - 100usize)?;
				if A.is_none() && self.is_speaker(D, Cx) {
					return self.slider_state(0usize, Cx);
				}
				Some((self.mixer_level(D, A, Cx), 20))
			}
			Screen if (50usize..100usize).contains(&Screen) => self.brightness.get(Screen - 50usize).filter(|B| B.available).map(|B| (B.fraction(), 20)),
			_ => None,
		}
	}

	fn next_source(&self) {
		if let Some(Live) = &self.live {
			Live.media.next_source();
		}
	}

	fn transport(&self, T: Transport) {
		if let Some(Live) = &self.live {
			Live.media.transport(T);
		}
	}

	fn round_button(&self, Id: impl Into<ElementId>, icon: L, Size: f32, Lit: bool, Look: &Look, (Focus, Tip): (Option<&FocusHandle>, Option<&'static str>)) -> Stateful<Div> {

		let (Hover, Pressed) = (Look.pal.hover_fill().hsla(), Look.pal.pressed_fill().hsla());
		let Glyph = if Lit { Look.on_accent } else { Look.pal.text().hsla() };
		let Ring = if Lit { Look.on_accent } else { Look.accent };
		div()
			.id(Id)
			.size(px(Size))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded_full()
			.border_2()
			.border_color(transparent_black())
			.cursor_pointer()
			.when_some(Focus, |D, F| D.track_focus(F).focus_visible(move |S| S.border_color(Ring)))
			.when_some(Tip, |D, Tip| D.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx)))
			.when(Lit, |D| D.bg(Look.accent))
			.when(!Lit, |D| D.bg(Look.pal.field_fill().hsla()).hover(move |S| S.bg(Hover)).active(move |S| S.bg(Pressed)))
			.child(Icon::new(icon).size(px(Size * 0.45)).text_color(Glyph))

	}

	fn card(&self, Look: &Look) -> Div {
		div().rounded(px(12.0f32)).bg(Look.pal.field_fill().hsla())
	}

	#[allow(clippy::too_many_arguments)]
	fn tile(&self, Id: &'static str, icon: L, Text: cc_model::TileText, Tag: Option<String>, Look: &Look, Act: TileAct, Radio: Option<Switch>, Cx: &mut Context<Self>) -> AnyElement {

		let Pressed = Look.pal.pressed_fill().hsla();
		let Ring = Look.accent;
		let Secondary = Look.pal.text_secondary().hsla();
		let Focus = self.stop(Id, 0, Cx);
		let Open = matches!(Act, TileAct::Detail(D) if self.is_open(D));
		let Button = match Radio {
			Some(Kind) => {
				let Stop = self.stop(Id, 1, Cx);
				let Tip = if Text.active { t!("Kapat") } else { t!("Aç") };
				self.round_button((Id, 1usize), icon, 40.0, Text.active, Look, (Some(&Stop), Some(Tip))).on_click(Cx.listener(move |This, _, _, Cx| {
					Cx.stop_propagation();
					match Kind {
						Switch::Radio(Kind) => This.press_radio(Kind, Cx),
						Switch::Wired => This.press_wired(Cx),
					}
				}))
			}
			None => self.round_button((Id, 1usize), icon, 40.0, Text.active, Look, (None, None)),
		};
		h_flex()
			.id(Id)
			.flex_1()
			.min_w_0()
			.h(px(cc_model::TILE_H))
			.px(px(10.))
			.gap(px(10.))
			.items_center()
			.rounded(px(12.0f32))
			.border_2()
			.border_color(if Open { Ring } else { transparent_black() })
			.bg(Look.pal.field_fill().hsla())
			.cursor_pointer()
			.track_focus(&Focus)
			.focus_visible(move |S| S.border_color(Ring))
			.hover(move |S| S.bg(Pressed))
			.child(Button.cursor_pointer())
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.child(
						h_flex()
							.items_baseline()
							.gap(px(5.))
							.min_w_0()
							.text_sm()
							.child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(Text.title))
							.children(Tag.map(|T| div().flex_shrink_0().font_weight(FontWeight::NORMAL).text_color(Secondary).child(T))),
					)
					.child(div().truncate().text_xs().text_color(Secondary).child(Text.subtitle)),
			)
			.when(matches!(Act, TileAct::Detail(_)), |D| D.child(Icon::new(if Open { L::ChevronUp } else { L::ChevronDown }).size(icon::SM).text_color(Secondary)))
			.on_click(Cx.listener(move |This, _, _, Cx| match Act {
				TileAct::Detail(D) => This.toggle_detail(D, Cx),
				TileAct::Page(Uri) => This.open_settings(Uri, Cx),
			}))
			.into_any_element()

	}

	fn render_tiles(&self, Look: &Look, words: Words, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Net = sysstate::network(Cx);
		let Tiles = self.tiles_now(Cx);
		let mut Items: Vec<AnyElement> = Vec::new();
		for T in Tiles {
			let Act = cc_model::detail_of(T).map_or(TileAct::Page("ms-settings:powersleep"), TileAct::Detail);
			Items.push(match T {
				Tile::Wifi => {
					let W = self.wifi_now().unwrap_or_default();
					self.tile("cc-wifi", cc_model::wifi_icon(&W), cc_model::wifi_text(&W, Net.as_ref(), words), None, Look, Act, Some(Switch::Radio(RadioKind::WiFi)), Cx)
				}
				Tile::Network => match self.wired_card() {
					Some(Card) => {
						let On = self.wired_ask.unwrap_or(Card.enabled);
						let Text = cc_model::wired_text(On, Net.as_ref(), words);
						self.tile("cc-network", L::EthernetPort, Text, None, Look, Act, Some(Switch::Wired), Cx)
					}
					None => {
						let N = Net.clone().unwrap_or_default();
						self.tile("cc-network", cc_model::network_icon(network::glyph(&N)), cc_model::network_text(&N, words), None, Look, Act, None, Cx)
					}
				},
				Tile::Bluetooth => {
					let B = self.bt_now().unwrap_or_default();
					self.tile("cc-bluetooth", cc_model::bluetooth_icon(&B), cc_model::bluetooth_text(&B, words), None, Look, Act, Some(Switch::Radio(RadioKind::Bluetooth)), Cx)
				}
				Tile::Battery => {
					let B = self.battery.unwrap_or_default();
					self.tile("cc-battery", cc_model::battery_icon(&B), cc_model::battery_text(&B, words), None, Look, Act, None, Cx)
				}
			});
		}
		let mut Rows = Vec::new();
		let mut It = Items.into_iter();
		while let Some(First) = It.next() {
			Rows.push(h_flex().flex_shrink_0().gap(px(cc_model::GAP)).child(First).children(It.next()).into_any_element());
		}
		Rows

	}

	fn render_media(&self, Look: &Look, words: Words, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let media = self.media.as_ref()?;
		let S = media.session.as_ref()?;
		let (App, Title, Artist) = cc_model::media_lines(S, words);
		let Secondary = Look.pal.text_secondary().hsla();
		let Now = Instant::now();
		let Several = media.sources > 1;
		let Source = div().id("cc-source").truncate().text_xs().text_color(Secondary).child(cc_model::media_source_line(&App, media.source, media.sources)).when(Several, |D| {
			let (Stop, Ring, Hover) = (self.stop("cc-source", 0, Cx), Look.accent, Look.pal.text().hsla());
			D.cursor_pointer()
				.track_focus(&Stop)
				.rounded(px(4.))
				.border_1()
				.border_color(transparent_black())
				.focus_visible(move |S| S.border_color(Ring))
				.hover(move |S| S.text_color(Hover))
				.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Sonraki kaynak"), Cx))
				.on_click(Cx.listener(|This, _, _, _| This.next_source()))
		});
		let Time = media.timeline.map(|T| cc_model::media_time(&T, S.playing, Now));
		let Progress = media.timeline.map(|T| {
			let (Track, Fill) = (Look.pal.hover_fill().hsla(), Look.accent);
			div()
				.absolute()
				.left(px(12.))
				.right(px(12.))
				.bottom(px(5.))
				.h(px(3.))
				.rounded_full()
				.bg(Track)
				.child(div().h_full().w(relative(T.fraction_at(Now, S.playing).clamp(0.0, 1.0))).rounded_full().bg(Fill))
		});
		let Art = match &self.art {
			Some((_, Img)) => gpui::img(Img.clone()).size(px(56.)).rounded(px(10.)).into_any_element(),
			None => div()
				.size(px(56.))
				.rounded(px(10.))
				.bg(Look.pal.placeholder_fill().hsla())
				.flex()
				.items_center()
				.justify_center()
				.child(Icon::new(L::Music).size(px(24.)).text_color(Secondary))
				.into_any_element(),
		};
		let Button = |Id: &'static str, icon: L, On: bool, T: Transport, Tip: &'static str, Cx: &mut Context<Self>| {
			let (Hover, Pressed) = (Look.pal.hover_fill().hsla(), Look.pal.pressed_fill().hsla());
			let C = if On { Look.pal.text().hsla() } else { Secondary.opacity(0.45) };
			let Ring = Look.accent;
			let Focus = self.stop(Id, 0, Cx);
			div()
				.id(Id)
				.size(px(32.))
				.flex()
				.items_center()
				.justify_center()
				.rounded_full()
				.border_2()
				.border_color(transparent_black())
				.when(On, |D| D.track_focus(&Focus).focus_visible(move |S| S.border_color(Ring)).tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx)))
				.when(On, |D| D.cursor_pointer().hover(move |S| S.bg(Hover)).active(move |S| S.bg(Pressed)))
				.child(Icon::new(icon).size(icon::MD).text_color(C))
				.when(On, |D| D.on_click(Cx.listener(move |This, _, _, _| This.transport(T))))
		};
		Some(
			self.card(Look)
				.relative()
				.h(px(cc_model::MEDIA_H))
				.flex()
				.items_center()
				.px(px(12.))
				.gap(px(12.))
				.children(Progress)
				.child(Art)
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap(px(1.))
						.child(Source)
						.child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(Title))
						.child(
							h_flex()
								.gap(px(6.))
								.text_xs()
								.text_color(Secondary)
								.child(div().flex_1().min_w_0().truncate().child(Artist))
								.children(Time.map(|T| div().flex_shrink_0().child(T))),
						),
				)
				.child(
					h_flex()
						.flex_shrink_0()
						.child(Button("cc-prev", L::SkipBack, S.can_previous, Transport::Previous, t!("Önceki"), Cx))
						.child(Button("cc-play", if S.playing { L::Pause } else { L::Play }, S.can_toggle, Transport::PlayPause, if S.playing { t!("Duraklat") } else { t!("Oynat") }, Cx))
						.child(Button("cc-next", L::SkipForward, S.can_next, Transport::Next, t!("Sonraki"), Cx)),
				)
				.into_any_element(),
		)

	}

	fn mixer_level(&self, Dev: &MixerDevice, App: Option<&MixerApp>, Cx: &App) -> f32 {

		if App.is_none() && self.is_speaker(Dev, Cx) {
			return self.slider_state(0usize, Cx).map_or(Dev.level.volume, |(F, _)| F);
		}
		let Key = (Dev.id.as_str(), App.map(|A| A.name.as_str()));
		let Read = App.map_or(Dev.level.volume, |A| A.level.volume);
		self.mixer_drag.iter().find(|((D, N), _)| (D.as_str(), N.as_deref()) == Key).map_or(Read, |(_, V)| *V)

	}

	fn mixer_muted(&self, Dev: &MixerDevice, App: Option<&MixerApp>, Cx: &App) -> bool {

		if App.is_none() && self.is_speaker(Dev, Cx) {
			return sysstate::audio(Cx).is_some_and(|A| A.muted);
		}
		let Key = (Dev.id.as_str(), App.map(|A| A.name.as_str()));
		let Raised = self.mixer_drag.iter().any(|((D, N), V)| (D.as_str(), N.as_deref()) == Key && *V > 0.0);
		!Raised && App.map_or(Dev.level.muted, |A| A.level.muted)

	}

	fn slider_of(&self, Which: usize, Frac: f32, Width: f32, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Width = Width.max(crate::liquid::SL_REST_W + 2.0 * crate::liquid::SL_BORDER);
		let Group: SharedString = format!("cc-slider-{Which}").into();
		let Dragging = self.drag == Some(Which);
		let Bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
		let Probe = Bounds.clone();
		let (BDown, BDrag) = (Bounds.clone(), Bounds);
		let (Track, Lane) = crate::liquid::slider_parts(Which + 40, Group.clone(), &Look.theme, Width - 2.0 * crate::liquid::SL_BORDER, Frac, Dragging);
		let Focus = self.stop("cc-slider", Which, Cx);
		let Ring = Look.accent;
		div()
			.id(("cc-slider", Which))
			.group(Group)
			.relative()
			.w(px(Width))
			.h(px(crate::liquid::SL_BOX_H))
			.flex_shrink_0()
			.cursor_pointer()
			.rounded(px(12.))
			.border_1()
			.border_color(transparent_black())
			.track_focus(&Focus)
			.focus_visible(move |S| S.border_color(Ring))
			.on_scroll(Cx.listener(move |This, Ev: &ScrollEvent, _, Cx| This.slider_wheel(Which, Ev, Cx)))
			.tooltip({
				let Me = Cx.entity().downgrade();
				move |_, Cx| {
					let Me = Me.clone();
					let mut Level = None;
					fw_ui::tooltip::live(move |Cx| {
						let Now = Me.upgrade().and_then(|E| E.read(Cx).slider_state(Which, Cx)).map_or(Frac, |(F, _)| F);
						slider_label(Now, &mut Level)
					}, Cx)
				}
			})
			.on_key_down(Cx.listener(move |This, Ev: &KeyDownEvent, _, Cx| {
				let Some((Frac, Parts)) = This.slider_state(Which, Cx) else { return };
				if let Some(F) = cc_model::slider_key(Frac, Ev.keystroke.key.as_str(), Ev.keystroke.modifiers.shift, Parts) {
					if This.drag_to(Which, F, Cx) && Which == 0usize {
						This.play_volume_chime_step(Cx);
					}
					Cx.stop_propagation();
				}
			}))
			.child(canvas(move |B, _, _| Probe.set(B), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
			.child(Track)
			.child(Lane)
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, E: &MouseDownEvent, _, Cx| {
					let B = BDown.get();
					This.drag = Some(Which);
					let F = cc_model::slider_fraction_at(f32::from(E.position.x), f32::from(B.left()), f32::from(B.size.width));
					This.drag_to(Which, F, Cx);
					Cx.stop_propagation();
				}),
			)
			.on_drag(CcDrag(Which), |_, _, _, Cx| Cx.new(|_| Ghost))
			.on_drag_move(Cx.listener(move |This, E: &DragMoveEvent<CcDrag>, _, Cx| {
				if E.drag(Cx).0 == Which {
					This.drag = Some(Which);
					let B = BDrag.get();
					let F = cc_model::slider_fraction_at(f32::from(E.event.position.x), f32::from(B.left()), f32::from(B.size.width));
					This.drag_to(Which, F, Cx);
				}
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|This, _, _, Cx| This.drag_ended(Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, _, _, Cx| This.drag_ended(Cx)))
			.into_any_element()

	}

	fn drag_ended(&mut self, Cx: &mut Context<Self>) {
		if let Some(Which) = self.drag.take() {
			if Which == 0usize && volume_preview_wanted(Cx) {
				self.play_volume_chime();
			}
			Cx.notify();
		}
	}

	fn render_sound(
		&self,
		PanelWidth: f32,
		Look: &Look,
		words: Words,
		Cx: &mut Context<Self>,
	) -> Option<AnyElement> {

		let Sides = self.sound_sides(Cx);
		let Open = self.sound_open(Cx)?;
		let Now = self.now_ms();
		let Secondary = Look.pal.text_secondary().hsla();
		let Speaker = sysstate::audio(Cx).unwrap_or_default();
		let Mic = self.mic.clone().unwrap_or_default();
		let HasMixer = Sides.contains(&0);
		let Ends = if HasMixer { 2.0 } else { 1.0 } * (cc_model::HEAD + cc_model::ROW_GAP);
		let InnerWidth = cc_model::card_inner_width(PanelWidth);
		let OpenW = cc_model::open_width(Sides.len(), InnerWidth - Ends);
		let SliderW = cc_model::open_slider(OpenW, InnerWidth);
		let Moving = self.sound_swap.open() == Open;
		let mut Row = h_flex().h(px(cc_model::HEAD)).gap(px(cc_model::ROW_GAP)).items_center();
		for Side in Sides.iter().copied() {
			let IsOpen = Side == Open;
			let Share = if Sides.len() > 1 && Moving { self.sound_swap.share(Side, Now) } else { f32::from(u8::from(IsOpen)) };
			let (Id, icon, Tip, Frac, Which) = if Side == 0 {
				let Tip = if !IsOpen { t!("Hoparlör") } else if Speaker.muted { t!("Sesi aç") } else { t!("Sessize al") };
				("cc-mute", cc_model::volume_icon(audio::glyph(&Speaker)), Tip, audio::volume_to_slider(self.vol_drag.unwrap_or(Speaker.volume)), 0usize)
			} else {
				let Tip = if !IsOpen { t!("Mikrofon") } else if Mic.muted { t!("Mikrofonu aç") } else { t!("Mikrofonu kapat") };
				("cc-mic-mute", if Mic.muted { L::MicOff } else { L::Mic }, Tip, audio::volume_to_slider(self.mic_drag.unwrap_or(Mic.volume)), 2usize)
			};
			let Stop = self.stop(Id, 0, Cx);
			let Head = self.round_button(Id, icon, cc_model::HEAD, false, Look, (Some(&Stop), Some(Tip))).on_click(Cx.listener(move |This, _, _, Cx| This.press_sound_head(Side, Cx)));
			let mut Item = h_flex().w(px(cc_model::swap_width(Share, OpenW))).h_full().flex_shrink_0().gap(px(cc_model::ROW_GAP)).items_center().overflow_hidden().child(Head);
			if Share > 0.02 {
				Item = Item.child(self.slider_of(Which, Frac, SliderW, Look, Cx));
			}
			Row = Row.child(Item);
		}
		let (detail, ListTip) = if Open == 0 { (Detail::Outputs, t!("Çıkış aygıtları")) } else { (Detail::Inputs, t!("Giriş aygıtları")) };
		let ListStop = self.stop("cc-devices", 0, Cx);
		let Chevron = self
			.round_button("cc-devices", if self.is_open(detail) { L::ChevronDown } else { L::ChevronUp }, cc_model::HEAD, false, Look, (Some(&ListStop), Some(ListTip)))
			.on_click(Cx.listener(move |This, _, _, Cx| This.toggle_detail(detail, Cx)));
		let Name = if Open == 0 {
			cc_model::sound_device_text(&Speaker, words)
		} else if Mic.device.trim().is_empty() {
			t!("Mikrofon").to_string()
		} else {
			Mic.device.clone()
		};
		Some(
			self.card(Look)
				.flex_shrink_0()
				.px(px(12.))
				.py(px(12.))
				.child(
					Row.children(HasMixer.then(|| {
						let Stop = self.stop("cc-mixer", 0, Cx);
						self.round_button("cc-mixer", L::AppWindow, cc_model::HEAD, self.is_open(Detail::Mixer), Look, (Some(&Stop), Some(t!("Uygulama sesleri"))))
							.on_click(Cx.listener(|This, _, _, Cx| This.toggle_detail(Detail::Mixer, Cx)))
					}))
					.child(Chevron),
				)
				.child(div().mt(px(4.)).h(px(16.)).pl(px(4.)).truncate().text_xs().text_color(Secondary).child(Name))
				.into_any_element(),
		)

	}

	fn render_in_use(&self, Look: &Look, words: Words) -> AnyElement {

		let icon = if self.in_use.microphone.is_empty() { L::Camera } else { L::Mic };
		h_flex()
			.h(px(cc_model::IN_USE_H))
			.flex_shrink_0()
			.px(px(6.))
			.gap(px(6.))
			.items_center()
			.text_xs()
			.text_color(Look.pal.text_secondary().hsla())
			.child(Icon::new(icon).size(icon::XS).text_color(Look.accent))
			.child(div().truncate().child(cc_model::in_use_text(&self.in_use, words)))
			.into_any_element()

	}

	fn detail_inputs(&self, Look: &Look, Cx: &mut Context<Self>) -> (AnyElement, Vec<AnyElement>) {

		let Devices = self.mic.as_ref().map(|A| A.devices.clone()).unwrap_or_default();
		let mut Rows = Vec::new();
		for (I, D) in Devices.iter().enumerate() {
			let Id = D.id.clone();
			let Click: Option<RowClick> = (!D.default).then(|| Rc::new(move |This: &mut Self, Window: &mut Window, Cx: &mut Context<Self>| This.choose_input(&Id, Window, Cx)) as RowClick);
			Rows.push(self.detail_row(("cc-input", I), D.default.then_some(L::Check), D.name.clone(), None, None, Look, Click, Cx));
		}
		Rows.push(self.detail_link("cc-mic-settings", t!("Ses ayarları"), "ms-settings:sound", Look, Cx));
		(self.detail_head(t!("Giriş aygıtları").to_string(), None, Look, Cx), Rows)

	}

	fn detail_head(&self, Title: String, Radio: Option<(RadioKind, RadioPower)>, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Switch = Radio.map(|(Kind, Power)| {
			let Me = Cx.entity().downgrade();
			let Id: ElementId = match Kind {
				RadioKind::WiFi => "cc-wifi-switch".into(),
				RadioKind::Bluetooth => "cc-bluetooth-switch".into(),
			};
			crate::liquid::switch_track(Id, &Look.theme, Power == RadioPower::On, Power == RadioPower::Disabled, move |_, Cx| {
				let _ = Me.update(Cx, |This, Cx| This.press_radio(Kind, Cx));
			})
		});
		h_flex()
			.h(px(cc_model::DETAIL_HEAD_H))
			.flex_shrink_0()
			.px(px(8.))
			.items_center()
			.justify_between()
			.child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(Title))
			.children(Switch)
			.into_any_element()

	}

	#[allow(clippy::too_many_arguments)]
	fn detail_row(&self, Id: (&'static str, usize), icon: Option<L>, Text: String, Note: Option<String>, Mark: Option<L>, Look: &Look, Click: Option<RowClick>, Cx: &mut Context<Self>) -> AnyElement {
		self.detail_row_body(Id, icon, div().flex_1().min_w_0().truncate().child(Text), Note, Mark, Look, Click, Cx)
	}

	#[allow(clippy::too_many_arguments)]
	fn detail_row_body(&self, Id: (&'static str, usize), icon: Option<L>, Body: impl IntoElement, Note: Option<String>, Mark: Option<L>, Look: &Look, Click: Option<RowClick>, Cx: &mut Context<Self>) -> AnyElement {

		let (Hover, Pressed) = (Look.pal.hover_fill().hsla(), Look.pal.pressed_fill().hsla());
		let Secondary = Look.pal.text_secondary().hsla();
		let Ring = Look.accent;
		let Row = h_flex()
			.id(Id)
			.h(px(cc_model::DETAIL_ROW_H))
			.flex_shrink_0()
			.px(px(8.))
			.gap(px(8.))
			.items_center()
			.rounded(px(8.))
			.border_1()
			.border_color(transparent_black())
			.text_sm()
			.child(div().w(px(14.)).flex_shrink_0().children(icon.map(|I| Icon::new(I).size(icon::SM).text_color(Look.pal.text().hsla()))))
			.child(Body)
			.children(Note.map(|N| div().flex_shrink_0().text_xs().text_color(Secondary).child(N)))
			.children(Mark.map(|M| Icon::new(M).size(icon::XS).text_color(Secondary)));
		match Click {
			Some(Click) => {
				let Stop = self.stop(Id.0, Id.1, Cx);
				Row.cursor_pointer()
					.track_focus(&Stop)
					.focus_visible(move |S| S.border_color(Ring))
					.hover(move |S| S.bg(Hover))
					.active(move |S| S.bg(Pressed))
					.on_click(Cx.listener(move |This, _, Window, Cx| Click(This, Window, Cx)))
					.into_any_element()
			}
			None => Row.into_any_element(),
		}

	}

	fn detail_line(&self, Text: &'static str, Look: &Look) -> AnyElement {
		div().h(px(cc_model::DETAIL_ROW_H)).flex_shrink_0().px(px(8.)).flex().items_center().text_sm().text_color(Look.pal.text_secondary().hsla()).child(div().truncate().child(Text)).into_any_element()
	}

	fn detail_link(&self, Id: &'static str, Text: &'static str, Uri: &'static str, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {
		self.detail_row((Id, 0), Some(L::Settings), Text.to_string(), None, None, Look, Some(Rc::new(move |This, _, Cx| This.open_settings(Uri, Cx))), Cx)
	}

	fn detail_outputs(&self, Look: &Look, Cx: &mut Context<Self>) -> (AnyElement, Vec<AnyElement>) {

		let Devices = sysstate::audio(Cx).map(|A| A.devices).unwrap_or_default();
		let mut Rows = Vec::new();
		for (I, D) in Devices.iter().enumerate() {
			let Id = D.id.clone();
			let Click: Option<RowClick> = (!D.default).then(|| Rc::new(move |This: &mut Self, Window: &mut Window, Cx: &mut Context<Self>| This.choose_output(&Id, Window, Cx)) as RowClick);
			Rows.push(self.detail_row(("cc-device", I), D.default.then_some(L::Check), D.name.clone(), None, None, Look, Click, Cx));
		}
		Rows.push(self.detail_link("cc-sound-settings", t!("Ses ayarları"), "ms-settings:sound", Look, Cx));
		(self.detail_head(t!("Çıkış aygıtları").to_string(), None, Look, Cx), Rows)

	}

	fn detail_mixer(
		&self,
		PanelWidth: f32,
		Look: &Look,
		Cx: &mut Context<Self>,
	) -> (AnyElement, Vec<AnyElement>) {

		let mut Rows = Vec::new();
		let SliderWidth = mixer_slider_width(PanelWidth);
		if self.mixer.is_empty() {
			Rows.push(self.detail_line(t!("Şu an ses çalan uygulama yok"), Look));
		}
		let Secondary = Look.pal.text_secondary().hsla();
		let mut Slot = 0;
		for (I, Dev) in self.mixer.iter().enumerate() {
			Rows.push(
				h_flex()
					.h(px(cc_model::DETAIL_ROW_H))
					.flex_shrink_0()
					.px(px(8.0f32))
					.gap(px(8.0f32))
					.items_center()
					.child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(Dev.name.clone()))
					.children(Dev.default.then(|| div().flex_shrink_0().text_xs().text_color(Secondary).child(t!("Varsayılan"))))
					.into_any_element(),
			);
			let (Frac, Muted) = (self.mixer_level(Dev, None, Cx), self.mixer_muted(Dev, None, Cx));
			let Glyph = audio::glyph(&audio::AudioSnapshot { available: true, volume: Frac, muted: Muted, ..Default::default() });
			let Speaker = Icon::new(cc_model::volume_icon(Glyph)).size(px(18.0f32 * 0.85)).text_color(Look.pal.text().hsla());
			let Tip: SharedString = Dev.name.clone().into();
			Rows.push(self.mixer_row(Slot, ("cc-mixer-device", I), Speaker.into_any_element(), Tip, Frac, Muted, SliderWidth, Look, Cx));
			Slot += 1;
			for App in &Dev.apps {
				let (Frac, Muted) = (self.mixer_level(Dev, Some(App), Cx), self.mixer_muted(Dev, Some(App), Cx));
				let Tip: SharedString = if App.system { t!("Sistem sesleri").into() } else { App.name.clone().into() };
				let Picture = self.mixer_picture(App, Look, Cx);
				Rows.push(self.mixer_row(Slot, ("cc-mixer-app", Slot), Picture, Tip, Frac, Muted, SliderWidth, Look, Cx));
				Slot += 1;
			}
		}
		Rows.push(self.detail_link("cc-mixer-settings", t!("Ses ayarları"), "ms-settings:apps-volume", Look, Cx));
		(self.detail_head(t!("Uygulama sesleri").to_string(), None, Look, Cx), Rows)

	}

	#[allow(clippy::too_many_arguments)]
	fn mixer_row(&self, Slot: usize, Id: (&'static str, usize), Picture: AnyElement, Tip: SharedString, Frac: f32, Muted: bool, SliderWidth: f32, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Secondary = Look.pal.text_secondary().hsla();
		let Value = if Muted {
			Icon::new(L::VolumeX).size(icon::XS).text_color(Secondary).into_any_element()
		} else {
			div().text_xs().text_color(Secondary).child(((Frac * 100.0).round() as i32).to_string()).into_any_element()
		};
		h_flex()
			.h(px(cc_model::DETAIL_ROW_H))
			.flex_shrink_0()
			.px(px(8.0f32))
			.gap(px(8.0f32))
			.items_center()
			.child(
				div()
					.id(Id)
					.size(px(18.0f32))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
					.child(Picture),
			)
			.child(self.slider_of(100usize + Slot, Frac, SliderWidth, Look, Cx))
			.child(h_flex().w(px(30.0f32)).flex_shrink_0().justify_end().child(Value))
			.into_any_element()

	}

	fn mixer_picture(&self, App: &MixerApp, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Some(Src) = mixer_icon_source(App) else {
			return Icon::new(L::Volume2).size(px(18.0f32 * 0.85)).text_color(Look.pal.text().hsla()).into_any_element();
		};
		let Scale = Cx.try_global::<Env>().map_or(1.0, |E| E.scale);
		let PxSize = (18.0f32 * Scale.max(1.0)).ceil() as u32;
		let Key = mixer_icon_key(&Src, PxSize);
		if let Some(Img) = self.icons.borrow().get(&Key) {
			return gpui::img(Img).size(px(18.0f32)).into_any_element();
		}
		if self.icons.borrow_mut().start_loading(&Key, Instant::now()) {
			Cx.spawn(async move |This, Cx| {
				let Srcs = vec![Src];
				let Bgra = Cx.background_executor().spawn(async move { icons::load_bgra(&Srcs, PxSize) }).await;
				let Retry = This.update(Cx, |Me, Cx| {
					let Retry = Me.icons.borrow_mut().finish(&Key, Bgra.and_then(icons::to_image), Instant::now());
					Cx.notify();
					Retry
				});
				if matches!(Retry, Ok(true)) {
					Cx.background_executor().timer(icons::RETRY_AFTER).await;
					let _ = This.update(Cx, |_, Cx| Cx.notify());
				}
			})
			.detach();
		}
		div()
			.size(px(18.0f32))
			.rounded(px(18.0f32 * 0.24))
			.bg(Look.pal.placeholder_fill().hsla())
			.flex()
			.items_center()
			.justify_center()
			.text_size(px(18.0f32 * 0.5))
			.child(super::plan::initial(&App.name))
			.into_any_element()

	}

	fn detail_wifi(&self, Look: &Look, Cx: &mut Context<Self>) -> (AnyElement, Vec<AnyElement>) {

		let W = self.wifi_now().unwrap_or_default();
		let mut Rows = Vec::new();
		match W.power {
			RadioPower::Disabled => Rows.push(self.detail_line(t!("Kullanılamıyor"), Look)),
			RadioPower::Off => Rows.push(self.detail_line(t!("Wi-Fi kapalı"), Look)),
			RadioPower::On if W.listing == Listing::Denied => {
				Rows.push(self.detail_line(t!("Ağları listelemek için Windows'ta konum izni gerekiyor"), Look));
				Rows.push(self.detail_link("cc-wifi-location", t!("Konum ayarları"), "ms-settings:privacy-location", Look, Cx));
			}
			RadioPower::On if W.networks.is_empty() => Rows.push(self.detail_line(t!("Ağlar aranıyor…"), Look)),
			RadioPower::On => {
				let SignIn = wants_sign_in(Cx);
				for (I, N) in W.networks.iter().enumerate() {
					let Joining = self.joining.as_ref().is_some_and(|(S, At)| *S == N.ssid && At.elapsed() < JOIN_WAIT);
					let Portal = N.connected && SignIn;
					let Note = if Portal {
						Some(t!("Eylem gerekiyor"))
					} else if N.connected {
						Some(t!("Bağlı"))
					} else if Joining {
						Some(t!("Bağlanıyor…"))
					} else if N.known() {
						Some(t!("Kayıtlı"))
					} else {
						None
					};
					let Ssid = N.ssid.clone();
					let Click: RowClick = Rc::new(move |This, Window, Cx| This.choose_network(&Ssid, Window, Cx));
					let Mark = if Portal { Some(L::ExternalLink) } else { N.needs_password().then_some(L::Lock) };
					Rows.push(self.detail_row(("cc-wifi-net", I), Some(cc_model::signal_icon(N.bars)), N.ssid.clone(), Note.map(str::to_string), Mark, Look, Some(Click), Cx));
					if self.wifi_asking.as_deref() == Some(N.ssid.as_str()) {
						Rows.extend(self.wifi_password_row(Look, Cx));
						Rows.push(self.wifi_auto_row(Look, Cx));
					}
				}
			}
		}
		if W.power == RadioPower::On && W.listing != Listing::Denied {
			let Click: RowClick = Rc::new(|This, _, Cx| {
				if let Some(Live) = &This.live {
					Live.wifi.scan();
				}
				Cx.notify();
			});
			Rows.push(self.detail_row(("cc-wifi-rescan", 0), Some(L::RotateCw), t!("Ağları yeniden ara").to_string(), None, None, Look, Some(Click), Cx));
		}
		Rows.push(self.detail_link("cc-wifi-settings", t!("Wi-Fi ayarları"), "ms-settings:network-wifi", Look, Cx));
		(self.detail_head("Wi-Fi".into(), Some((RadioKind::WiFi, W.power)), Look, Cx), Rows)

	}

	fn wifi_auto_row(&self, Look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Click: RowClick = Rc::new(|This, Window, Cx| {
			This.wifi_auto = !This.wifi_auto;
			if let Some(Input) = &This.wifi_input {
				Input.update(Cx, |S, Cx| S.focus(Window, Cx));
			}
			Cx.notify();
		});
		let Mark = if self.wifi_auto { L::SquareCheck } else { L::Square };
		let Body = div().flex_1().min_w_0().truncate().text_xs().child(t!("Otomatik bağlan"));
		v_flex().flex_shrink_0().pl(px(20.)).child(self.detail_row_body(("cc-wifi-auto", 0), Some(Mark), Body, None, None, Look, Some(Click), Cx)).into_any_element()

	}

	fn wifi_password_row(&self, Look: &Look, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let Input = self.wifi_input.as_ref()?;
		let Stop = self.stop("cc-wifi-join", 0, Cx);
		let (Tip, Mark) = if self.wifi_bad { (t!("Şifre 8-63 karakter olmalı"), gpui::rgb(0xE81123).into()) } else { (t!("Bağlan"), transparent_black()) };
		Some(
			h_flex()
				.h(px(cc_model::DETAIL_ROW_H))
				.flex_shrink_0()
				.pl(px(30.))
				.pr(px(4.))
				.gap(px(6.))
				.items_center()
				.child(
					div()
						.flex_1()
						.min_w_0()
						.h(px(26.))
						.px(px(8.))
						.flex()
						.items_center()
						.rounded(px(8.))
						.border_1()
						.border_color(Mark)
						.bg(Look.pal.hover_fill().hsla())
						.text_sm()
						.child(crate::text_menu::input(Input).appearance(false).font_family(fw_ui::theme::system_font(Cx))),
				)
				.child(self.round_button("cc-wifi-join", L::ArrowRight, 26.0, true, Look, (Some(&Stop), Some(Tip))).on_click(Cx.listener(|This, _, Window, Cx| This.submit_wifi_password(Window, Cx))))
				.into_any_element(),
		)

	}

	fn detail_bluetooth(&self, Look: &Look, words: Words, Cx: &mut Context<Self>) -> (AnyElement, Vec<AnyElement>) {

		let B = self.bt_now().unwrap_or_default();
		let mut Rows = Vec::new();
		match B.power {
			RadioPower::Disabled => Rows.push(self.detail_line(t!("Kullanılamıyor"), Look)),
			RadioPower::Off => Rows.push(self.detail_line(t!("Bluetooth kapalı"), Look)),
			RadioPower::On if B.devices.is_empty() => Rows.push(self.detail_line(t!("Eşleşmiş cihaz yok"), Look)),
			RadioPower::On => {
				for (I, D) in B.devices.iter().enumerate() {
					let icon = if D.audio {
						L::Headphones
					} else if D.connected {
						L::BluetoothConnected
					} else {
						L::Bluetooth
					};
					let Busy = self.bt_busy.as_ref().filter(|(A, Connect, At)| D.address.as_deref() == Some(A.as_str()) && At.elapsed() < BT_WAIT && *Connect != D.connected).map(|(_, Connect, _)| *Connect);
					let State = match Busy {
						Some(true) => Some(t!("Bağlanıyor…")),
						Some(false) => Some(t!("Bağlantı kesiliyor…")),
						None => D.connected.then(|| crate::i18n::t(cc_model::bt_connected_key(D.voice, D.music))),
					};
					let Battery = D.battery.filter(|_| D.connected).map(|Level| (words.pct)(Level));
					let Click: Option<RowClick> = D.address.clone().filter(|_| D.audio).map(|Address| {
						let Connected = D.connected;
						Rc::new(move |This: &mut Self, _: &mut Window, Cx: &mut Context<Self>| This.choose_bt(&Address, Connected, Cx)) as RowClick
					});
					let Row = match State {
						Some(State) => {
							let Body = v_flex()
								.flex_1()
								.min_w_0()
								.child(div().line_height(px(15.)).truncate().child(D.name.clone()))
								.child(div().text_size(px(11.)).line_height(px(13.)).text_color(Look.pal.text_secondary().hsla()).truncate().child(State));
							self.detail_row_body(("cc-bt-device", I), Some(icon), Body, Battery, None, Look, Click, Cx)
						}
						None => self.detail_row(("cc-bt-device", I), Some(icon), D.name.clone(), Battery, None, Look, Click, Cx),
					};
					Rows.push(Row);
				}
			}
		}
		Rows.push(self.detail_link("cc-bt-settings", t!("Bluetooth ayarları"), "ms-settings:bluetooth", Look, Cx));
		(self.detail_head("Bluetooth".into(), Some((RadioKind::Bluetooth, B.power)), Look, Cx), Rows)

	}

	fn detail_network(&self, Look: &Look, words: Words, Cx: &mut Context<Self>) -> (AnyElement, Vec<AnyElement>) {

		let N = sysstate::network(Cx).unwrap_or_default();
		let mut Rows = Vec::new();
		for (I, R) in cc_model::network_rows(&N, words).into_iter().enumerate() {
			let (Mark, Click) = match R.open {
				Some(Page) => (Some(L::ExternalLink), Some(Rc::new(move |This: &mut Self, _: &mut Window, Cx: &mut Context<Self>| This.open_link(Page.clone(), Cx)) as RowClick)),
				None => (None, None),
			};
			Rows.push(self.detail_row(("cc-net-row", I), None, R.name, Some(R.value), Mark, Look, Click, Cx));
		}
		Rows.push(self.detail_link("cc-net-settings", t!("Ağ ayarları"), "ms-settings:network", Look, Cx));
		(self.detail_head(cc_model::network_text(&N, words).title, None, Look, Cx), Rows)

	}

	fn section(
		&self,
		S: Section,
		PanelWidth: f32,
		Look: &Look,
		words: Words,
		Cx: &mut Context<Self>,
	) -> Vec<AnyElement> {
		match S {
			Section::InUse => vec![self.render_in_use(Look, words)],
			Section::Tiles(_) => self.render_tiles(Look, words, Cx),
			Section::Media => self.render_media(Look, words, Cx).into_iter().collect(),
			Section::Sound => self.render_sound(PanelWidth, Look, words, Cx).into_iter().collect(),
			Section::Brightness(_) => self.render_brightness(PanelWidth, Look, Cx).into_iter().collect(),
			Section::Bottom => vec![self.render_bottom(PanelWidth, Look, words, Cx)],
			Section::Detail(..) => Vec::new(),
		}
	}

	fn render_area(&self, Area: &Area, Now: u64, PanelWidth: f32, Look: &Look, words: Words, Cx: &mut Context<Self>) -> AnyElement {

		let T = self.unfold.value(Now);
		let (PlaceH, CardH) = (Area.place(T), Area.card(T));
		let mut Place = div().relative().w_full().h(px(PlaceH)).mt(px(-Area.spare_gap(T))).flex_shrink_0();
		if !(self.unfold.opening() && self.unfold.settled(Now)) {
			let mut Under = v_flex().absolute().left_0().right_0().gap(px(cc_model::GAP)).opacity((1.0 - T).clamp(0.0, 1.0));
			Under = if Area.upwards { Under.top_0() } else { Under.bottom_0() };
			for S in &Area.covered {
				Under = Under.children(self.section(*S, PanelWidth, Look, words, Cx));
			}
			let mut Seen = div().absolute().left_0().right_0().h(px((Area.room - CardH).max(0.0))).overflow_hidden();
			Seen = if Area.upwards { Seen.top_0() } else { Seen.bottom_0() };
			let mut Anchor = div().absolute().left_0().right_0().h(px(Area.room));
			Anchor = if Area.upwards { Anchor.bottom_0() } else { Anchor.top_0() };
			Place = Place.child(Anchor.child(Seen.child(Under)));
		}
		let mut Card = div().absolute().left_0().right_0().occlude().opacity((T * 2.5).clamp(0.0, 1.0));
		Card = if Area.upwards { Card.bottom_0() } else { Card.top_0() };
		Place.child(Card.child(self.render_detail(Area.kind, Area.card(T), PanelWidth, Look, words, Cx))).into_any_element()

	}

	fn render_detail(
		&self,
		Kind: Detail,
		Height: f32,
		PanelWidth: f32,
		Look: &Look,
		words: Words,
		Cx: &mut Context<Self>,
	) -> AnyElement {

		let (Head, Rows) = match Kind {
			Detail::Outputs => self.detail_outputs(Look, Cx),
			Detail::Inputs => self.detail_inputs(Look, Cx),
			Detail::Mixer => self.detail_mixer(PanelWidth, Look, Cx),
			Detail::Wifi => self.detail_wifi(Look, Cx),
			Detail::Bluetooth => self.detail_bluetooth(Look, words, Cx),
			Detail::Network => self.detail_network(Look, words, Cx),
		};
		self.card(Look)
			.h(px(Height))
			.flex_shrink_0()
			.p(px(cc_model::DETAIL_PAD))
			.flex()
			.flex_col()
			.overflow_hidden()
			.child(Head)
			.child(v_flex().id(("cc-detail", Kind as usize)).flex_1().min_h_0().overflow_y_scroll().children(Rows))
			.into_any_element()

	}

	fn render_brightness(
		&self,
		PanelWidth: f32,
		Look: &Look,
		Cx: &mut Context<Self>,
	) -> Option<AnyElement> {

		let Screens: Vec<(usize, BrightnessSnapshot)> = self.brightness.iter().copied().enumerate().filter(|(_, B)| B.available).collect();
		if Screens.is_empty() {
			return None;
		}
		let Now = self.now_ms();
		let Secondary = Look.pal.text_secondary().hsla();
		let Several = Screens.len() > 1;
		let Open = if Screens.iter().any(|(I, _)| *I == self.bright_swap.open()) { self.bright_swap.open() } else { Screens[0].0 };
		let Moving = self.bright_swap.open() == Open;
		let InnerWidth = cc_model::card_inner_width(PanelWidth);
		let OpenW = cc_model::open_width(Screens.len(), InnerWidth);
		let SliderW = cc_model::open_slider(OpenW, InnerWidth);
		let mut Row = h_flex().h(px(cc_model::HEAD)).gap(px(cc_model::ROW_GAP)).items_center();
		for (I, B) in Screens {
			let IsOpen = I == Open;
			let Share = if Several && Moving { self.bright_swap.share(I, Now) } else { f32::from(u8::from(IsOpen)) };
			let Head = if Several {
				let (Stop, Ring) = (self.stop("cc-screen", I, Cx), Look.accent);
				let (Hover, Pressed) = (Look.pal.hover_fill().hsla(), Look.pal.pressed_fill().hsla());
				div()
					.id(("cc-screen", I))
					.size(px(cc_model::HEAD))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.rounded_full()
					.border_2()
					.border_color(transparent_black())
					.cursor_pointer()
					.track_focus(&Stop)
					.focus_visible(move |S| S.border_color(Ring))
					.text_xs()
					.font_weight(FontWeight::SEMIBOLD)
					.when(IsOpen, |D| D.bg(Look.accent).text_color(Look.on_accent))
					.when(!IsOpen, |D| D.bg(Look.pal.field_fill().hsla()).hover(move |S| S.bg(Hover)).active(move |S| S.bg(Pressed)))
					.child((I + 1).to_string())
					.on_click(Cx.listener(move |This, _, _, Cx| This.press_screen(I, Cx)))
					.into_any_element()
			} else {
				div().size(px(cc_model::HEAD)).flex_shrink_0().flex().items_center().justify_center().child(Icon::new(L::Sun).size(icon::MD).text_color(Look.pal.text().hsla())).into_any_element()
			};
			let mut Item = h_flex().w(px(cc_model::swap_width(Share, OpenW))).h_full().flex_shrink_0().gap(px(cc_model::ROW_GAP)).items_center().overflow_hidden().child(Head);
			if Share > 0.02 {
				Item = Item.child(self.slider_of(50usize + I, B.fraction(), SliderW, Look, Cx));
			}
			Row = Row.child(Item);
		}
		Some(self.card(Look).flex_shrink_0().px(px(12.)).py(px(12.)).child(Row).child(div().mt(px(4.)).h(px(16.)).pl(px(4.)).text_xs().text_color(Secondary).child(t!("Parlaklık"))).into_any_element())

	}

	fn render_bottom(
		&self,
		PanelWidth: f32,
		Look: &Look,
		words: Words,
		Cx: &mut Context<Self>,
	) -> AnyElement {

		let (State, quick) = (self.quick_state(), self.quick_now(Cx));
		let Windows = self.windows_shell && Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_cc_windows_button);
		let (Size, Gap) = cc_model::bottom_buttons(quick.len() + 3 + usize::from(Windows), (PanelWidth - 2.0 * cc_model::PAD).max(0.0));
		let mut Left = h_flex().gap(px(Gap)).items_center();
		for Q in quick {
			let Stop = self.stop("cc-quick", Q as usize, Cx);
			Left = Left.child(
				self.round_button(("cc-quick", Q as usize), Q.icon(&State), Size, Q.lit(&State), Look, (Some(&Stop), Some(Q.tip(&State, words))))
					.on_click(Cx.listener(move |This, _, _, Cx| This.press_quick(Q, Cx))),
			);
		}
		let (Focus, SnipFocus, EditFocus) = (self.stop("cc-gear", 0, Cx), self.stop("cc-snip", 0, Cx), self.stop("cc-edit", 0, Cx));
		let WindowsFocus = Windows.then(|| self.stop("cc-windows", 0, Cx));
		let Right = h_flex()
			.gap(px(Gap))
			.items_center()
			.when_some(WindowsFocus, |D, Focus| {
				D.child(
					self.round_button("cc-windows", L::PanelRight, Size, false, Look, (Some(&Focus), Some(t!("Windows hızlı ayarları"))))
						.on_click(Cx.listener(|This, _, _, Cx| This.open_windows_panel(Cx))),
				)
			})
			.child(
				self.round_button("cc-edit", L::SlidersHorizontal, Size, false, Look, (Some(&EditFocus), Some(t!("Paneli düzenle"))))
					.on_click(Cx.listener(|This, _, _, Cx| This.open_edit(Cx))),
			)
			.child(self.round_button("cc-snip", L::Scissors, Size, false, Look, (Some(&SnipFocus), Some(t!("Ekran alıntısı")))).on_click(Cx.listener(|This, _, _, Cx| This.start_snip(Cx))))
			.child(self.round_button("cc-gear", L::Settings, Size, false, Look, (Some(&Focus), Some(t!("Ayarlar")))).on_click(Cx.listener(|This, _, _, Cx| This.open_settings("ms-settings:", Cx))));
		h_flex().h(px(cc_model::BOTTOM_H)).flex_shrink_0().items_center().justify_between().child(Left).child(Right).into_any_element()

	}
}

struct Look {
	pal: Palette,
	theme: ThemePalette,
	accent: Hsla,
	on_accent: Hsla,
}

pub(crate) fn art_image(A: &Artwork) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(A.size, A.size, A.bgra.clone())?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

fn wants_sign_in(Cx: &App) -> bool {
	sysstate::network(Cx).is_some_and(|N| matches!(N.link, Link::WiFi { .. }) && N.reach == network::Reach::SignIn)
}

fn open_uri(Uri: &'static str) {
	std::thread::spawn(move || {
		super::panel_parts::open_now(&format!("control centre: cannot open {Uri}"), move || fw_win::shell::open(Path::new(Uri)));
	});
}

impl Render for CcView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Pal = super::panel::palette(Cx);
		let Dark = Pal.mix < 0.5;
		let Theme = if super::look::follows_app_theme() {
			super::look::app_theme(Dark)
		} else if Dark {
			ThemePalette::dark()
		} else {
			ThemePalette::light()
		};
		let Look = Look { pal: Pal, theme: Theme, accent: Theme.accent, on_accent: Theme.accent_text };
		let words = Words::current();
		let Grown = super::grow_host::view_frame(PanelId::CONTROL_CENTRE, Window, Cx);
		let PanelWidth = Grown.map_or(f32::from(Window.viewport_size().width), |Frame| Frame.area[2]).max(0.0);
		let Fill = glass_watch::dock_panel_fill(Dark, Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain));
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, Opening)), None) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
		};
		let Now = self.now_ms();
		if Grown.is_none() {
			self.refit(Cx);
		}
		if !Frame.done || Grown.is_some_and(|G| G.moving) || !self.unfold.settled(Now)
			|| !self.sound_swap.settled(Now) || !self.bright_swap.settled(Now)
		{
			Window.request_animation_frame();
		}

		let mut Body = v_flex().size_full().p(px(cc_model::PAD)).gap(px(cc_model::GAP)).opacity(Frame.opacity).mt(px(Frame.drop_px));
		let Layout = cc_model::layout(&self.shown_now(Cx));
		if Grown.is_some() {
			Body = Body.justify_end();
		}
		for S in Layout.before {
			Body = Body.children(self.section(S, PanelWidth, &Look, words, Cx));
		}
		if let Some(Area) = &Layout.area {
			Body = Body.child(self.render_area(Area, Now, PanelWidth, &Look, words, Cx));
		}
		for S in Layout.after {
			Body = Body.children(self.section(S, PanelWidth, &Look, words, Cx));
		}
		div()
			.id("control-centre")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.children(Grown.map(|G| super::grow_view::wash(&G, Fill)))
			.children(Grown.and_then(|G| super::grow_view::hairline(&G, Look.pal)))
			.text_color(Look.pal.text().hsla())
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|_, Ev: &KeyDownEvent, Window, Cx| match Ev.keystroke.key.as_str() {
				"escape" => {
					Cx.stop_propagation();
					Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx));
				}
				"tab" => {
					Cx.stop_propagation();
					if Ev.keystroke.modifiers.shift {
						Window.focus_prev(Cx);
					} else {
						Window.focus_next(Cx);
					}
				}
				_ => {}
			}))
			.child(match Grown {
				Some(G) => super::grow_view::body(&G, Body).into_any_element(),
				None => Body.into_any_element(),
			})
			.into_any_element()

	}
}

fn volume_preview_wanted(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_volume_preview_sound)
}

fn slider_label(Fraction: f32, Last: &mut Option<(i32, SharedString)>) -> SharedString {

	let Percent = (Fraction * 100.).round() as i32;
	if let Some((Old, Label)) = Last && *Old == Percent {
		return Label.clone();
	}
	let Label: SharedString = format!("{Percent} %").into();
	*Last = Some((Percent, Label.clone()));
	Label

}

#[cfg(test)]
mod tests {
	use super::{MIXER_MIN_SLIDER_W, MIXER_SLIDER_W, cc_model, mixer_slider_width};

	#[test]
	fn slider_hint_tracks_the_rounded_level_in_both_directions() {

		let mut Last = None;
		for (Fraction, Expected) in [(0., "0 %"), (0.496, "50 %"), (0.504, "50 %"), (1., "100 %"), (0.25, "25 %")] {
			assert_eq!(super::slider_label(Fraction, &mut Last).as_str(), Expected);
		}

	}

	#[test]
	fn mixer_slider_width_tracks_the_current_panel_width_between_icon_and_value() {

		assert_eq!(mixer_slider_width(cc_model::WIDTH), MIXER_SLIDER_W);
		assert_eq!(mixer_slider_width(544.0), 424.0);
		assert_eq!(mixer_slider_width(656.0), 536.0);
		assert_eq!(mixer_slider_width(120.0), MIXER_MIN_SLIDER_W);

	}
}
