use fw_ui::IconName as L;
use fw_win::sysstatus::audio::{AudioSnapshot, VolumeGlyph};
use fw_win::sysstatus::bluetooth::{BluetoothSnapshot, Power};
use fw_win::sysstatus::inuse::InUse;
use fw_win::sysstatus::toggles::PowerMode;
use fw_win::sysstatus::media::{MediaSession, Timeline};
use fw_win::sysstatus::network::{DnsOwner, Link, NetworkGlyph, NetworkSnapshot, Reach, SIGN_IN_PAGE, dns_owner, router_page, wifi_steps};
use fw_win::sysstatus::power::BatterySnapshot;
use fw_win::sysstatus::wifi::{Listing, WifiSnapshot};

pub const WIDTH: f32 = 360.0;
pub const PAD: f32 = 12.0;
pub const CARD_HORIZONTAL_PADDING: f32 = 24.0;
pub const GAP: f32 = 10.0;
pub const TILE_H: f32 = 64.0;
pub const MEDIA_H: f32 = 88.0;
pub const SOUND_H: f32 = 72.0;
pub const BRIGHTNESS_H: f32 = 72.0;
pub const BOTTOM_H: f32 = 36.0;
pub const HEAD: f32 = 28.0;
pub const ROW_GAP: f32 = 8.0;
pub const CARD_INNER: f32 = WIDTH - 2.0 * PAD - CARD_HORIZONTAL_PADDING;
pub const IN_USE_H: f32 = 20.0;
pub const DETAIL_PAD: f32 = 8.0;
pub const DETAIL_HEAD_H: f32 = 32.0;
pub const DETAIL_ROW_H: f32 = 30.0;
pub const DETAIL_USABLE_ROWS: usize = 5;
pub const RADIO_PENDING_MS: u64 = 4_000;
pub const UNFOLD_MS: f32 = 380.0;
pub const UNFOLD_BOUNCE: f32 = 0.25;
pub const MUTE_PENDING_MS: u64 = 1_000;
pub const VOLUME_CHIME_COOLDOWN_MS: u64 = 180;
pub const SLIDER_W: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
	Wifi,
	Network,
	Bluetooth,
	Battery,
}

pub fn tiles(Net: Option<&NetworkSnapshot>, Wifi: Option<&WifiSnapshot>, Bt: Option<&BluetoothSnapshot>, Battery: Option<&BatterySnapshot>) -> Vec<Tile> {

	let mut V = Vec::new();
	let HasWifi = Wifi.is_some_and(|W| W.available);
	let HasBt = Bt.is_some_and(|B| B.available);
	let Net = Net.filter(|N| N.available);
	if HasWifi {
		V.push(Tile::Wifi);
		if HasBt {
			V.push(Tile::Bluetooth);
		}
		if Net.is_some_and(|N| !matches!(N.link, Link::WiFi { .. } | Link::Disconnected)) {
			V.push(Tile::Network);
		}
	} else {
		if Net.is_some() {
			V.push(Tile::Network);
		}
		if HasBt {
			V.push(Tile::Bluetooth);
		}
	}
	if Battery.is_some_and(|B| B.present) {
		V.push(Tile::Battery);
	}
	V

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
	Outputs,
	Inputs,
	Mixer,
	Wifi,
	Bluetooth,
	Network,
}

impl Detail {
	pub fn upwards(self) -> bool {
		matches!(self, Detail::Outputs | Detail::Inputs | Detail::Mixer)
	}
}

pub fn detail_of(Tile: Tile) -> Option<Detail> {
	match Tile {
		Tile::Wifi => Some(Detail::Wifi),
		Tile::Bluetooth => Some(Detail::Bluetooth),
		Tile::Network => Some(Detail::Network),
		Tile::Battery => None,
	}
}

pub fn detail_height(Rows: usize) -> f32 {
	2.0 * DETAIL_PAD + DETAIL_HEAD_H + Rows as f32 * DETAIL_ROW_H
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Shown {
	pub in_use: bool,
	pub tiles: usize,
	pub media: bool,
	pub sound: bool,
	pub brightness: usize,
	pub detail: Option<(Detail, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
	InUse,
	Tiles(usize),
	Media,
	#[cfg_attr(not(test), allow(dead_code))]
	Detail(Detail, f32),
	Sound,
	Brightness(usize),
	Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Area {
	pub kind: Detail,
	pub height: f32,
	pub covered: Vec<Section>,
	pub room: f32,
	pub upwards: bool,
}

impl Area {
	pub fn place(&self, T: f32) -> f32 {
		self.room + (self.height - self.room) * T.clamp(0.0, 1.0)
	}

	pub fn card(&self, T: f32) -> f32 {
		(self.height * T).max(0.0)
	}

	pub fn spare_gap(&self, T: f32) -> f32 {
		if self.room > 0.0 { 0.0 } else { GAP * (1.0 - T.clamp(0.0, 1.0)) }
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
	pub before: Vec<Section>,
	pub area: Option<Area>,
	pub after: Vec<Section>,
}

fn base(s: &Shown) -> Vec<Section> {
	[
		s.in_use.then_some(Section::InUse),
		(s.tiles > 0).then(|| Section::Tiles(s.tiles.div_ceil(2))),
		s.media.then_some(Section::Media),
		s.sound.then_some(Section::Sound),
		(s.brightness > 0).then_some(Section::Brightness(s.brightness)),
	]
	.into_iter()
	.flatten()
	.collect()
}

pub fn layout(s: &Shown) -> Layout {

	let mut All = base(s);
	let Owner = s.detail.and_then(|(D, Rows)| {
		let At = All.iter().position(|Sec| if D.upwards() { *Sec == Section::Sound } else { matches!(Sec, Section::Tiles(_)) })?;
		Some((D, Rows, At))
	});
	let Some((Kind, Rows, At)) = Owner else {
		return Layout { before: All, area: None, after: vec![Section::Bottom] };
	};
	let Upwards = Kind.upwards();
	let Cut = if Upwards { At } else { At + 1 };
	let Tail = All.split_off(Cut);
	let (Before, Covered, mut After) = if Upwards { (Vec::new(), All, Tail) } else { (All, Tail, Vec::new()) };
	After.push(Section::Bottom);
	let Room = Covered.iter().map(section_height).sum::<f32>() + GAP * Covered.len().saturating_sub(1) as f32;
	let Area = Area { kind: Kind, height: Room.max(detail_height(Rows.min(DETAIL_USABLE_ROWS))), covered: Covered, room: Room, upwards: Upwards };
	Layout { before: Before, area: Some(Area), after: After }

}

#[cfg(test)]
pub fn sections(s: &Shown) -> Vec<Section> {

	let L = layout(s);
	L.before.into_iter().chain(L.area.map(|A| Section::Detail(A.kind, A.height))).chain(L.after).collect()

}

pub fn section_height(s: &Section) -> f32 {
	match s {
		Section::InUse => IN_USE_H,
		Section::Tiles(Rows) => *Rows as f32 * TILE_H + Rows.saturating_sub(1) as f32 * GAP,
		Section::Media => MEDIA_H,
		Section::Detail(_, H) => *H,
		Section::Sound => SOUND_H,
		Section::Brightness(_) => BRIGHTNESS_H,
		Section::Bottom => BOTTOM_H,
	}
}

#[cfg(test)]
pub fn height(s: &Shown) -> f32 {
	height_at(s, 1.0)
}

pub fn height_at(s: &Shown, T: f32) -> f32 {

	let L = layout(s);
	let Parts = L.before.len() + L.after.len() + usize::from(L.area.is_some());
	let Sum: f32 = L.before.iter().chain(&L.after).map(section_height).sum::<f32>() + L.area.as_ref().map_or(0.0, |A| A.place(T) - A.spare_gap(T));
	2.0 * PAD + Sum + GAP * Parts.saturating_sub(1) as f32

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unfold {
	from: f32,
	vel: f32,
	to: f32,
	started_ms: u64,
	settle_ms: u32,
}

impl Unfold {
	pub const fn folded() -> Unfold {
		Unfold { from: 0.0, vel: 0.0, to: 0.0, started_ms: 0, settle_ms: 0 }
	}

	pub const fn open() -> Unfold {
		Unfold { from: 1.0, vel: 0.0, to: 1.0, started_ms: 0, settle_ms: 0 }
	}

	fn spring() -> fw_win::dock::spring::Spring {
		fw_win::dock::spring::Spring::new(UNFOLD_MS, UNFOLD_BOUNCE)
	}

	fn state(&self, NowMs: u64) -> (f32, f32) {

		let Elapsed = NowMs.saturating_sub(self.started_ms);
		if Elapsed >= u64::from(self.settle_ms) {
			return (self.to, 0.0);
		}
		let (E, V) = Self::spring().at(self.from - self.to, self.vel, Elapsed as f32);
		(self.to + E, V)

	}

	pub fn go(&mut self, Open: bool, NowMs: u64, Animate: bool) {

		let To = if Open { 1.0 } else { 0.0 };
		if !Animate {
			*self = Unfold { from: To, vel: 0.0, to: To, started_ms: NowMs, settle_ms: 0 };
			return;
		}
		if self.to == To {
			return;
		}
		let (X, V) = self.state(NowMs);
		let Settle = Self::spring().settle_ms(X - To, V, 0.002).ceil().min(3_000.0) as u32;
		*self = Unfold { from: X, vel: V, to: To, started_ms: NowMs, settle_ms: Settle };

	}

	pub fn value(&self, NowMs: u64) -> f32 {
		self.state(NowMs).0
	}

	pub fn opening(&self) -> bool {
		self.to == 1.0
	}

	pub fn host_height(&self, Shown: &Shown, Growing: bool, NowMs: u64) -> f32 {

		let T = if Growing {
			if self.opening() { 1.0 } else { 0.0 }
		} else {
			self.value(NowMs)
		};
		height_at(Shown, T)

	}

	pub fn remaining_ms(&self, NowMs: u64) -> u64 {
		u64::from(self.settle_ms).saturating_sub(NowMs.saturating_sub(self.started_ms))
	}

	pub fn settled(&self, NowMs: u64) -> bool {
		self.remaining_ms(NowMs) == 0
	}
}

pub fn detail_rows(D: Detail, Audio: Option<&AudioSnapshot>, Mic: Option<&AudioSnapshot>, Wifi: Option<&WifiSnapshot>, Bt: Option<&BluetoothSnapshot>, Net: Option<&NetworkSnapshot>) -> usize {
	match D {
		Detail::Outputs => Audio.map_or(0, |A| A.devices.len()) + 1,
		Detail::Inputs => Mic.map_or(0, |A| A.devices.len()) + 1,
		Detail::Mixer => 0,
		Detail::Wifi => match Wifi {
			Some(W) if W.power == Power::On && W.listing == Listing::Denied => 3,
			Some(W) if W.power == Power::On && !W.networks.is_empty() => W.networks.len() + 1,
			_ => 2,
		},
		Detail::Bluetooth => match Bt {
			Some(B) if B.power == Power::On && !B.devices.is_empty() => B.devices.len() + 1,
			_ => 2,
		},
		Detail::Network => Net.map_or(0, |N| network_rows(N, Words { tr: |s| s, pct: |_| String::new() }).len()) + 1,
	}
}

pub fn shown_power(Actual: Power, Ask: Option<(bool, u64)>) -> Power {
	match (Actual, Ask) {
		(_, Some((On, Age))) if Age < RADIO_PENDING_MS => {
			if On {
				Power::On
			} else {
				Power::Off
			}
		}
		(P, _) => P,
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swap {
	from: usize,
	to: usize,
	motion: Unfold,
}

impl Swap {
	pub const fn at(I: usize) -> Swap {
		Swap { from: I, to: I, motion: Unfold::open() }
	}

	pub fn open(&self) -> usize {
		self.to
	}

	pub fn go(&mut self, To: usize, NowMs: u64, Animate: bool) {

		if To == self.to {
			return;
		}
		(self.from, self.to) = (self.to, To);
		self.motion = Unfold::folded();
		self.motion.go(true, NowMs, Animate);

	}

	pub fn share(&self, I: usize, NowMs: u64) -> f32 {

		let T = self.motion.value(NowMs);
		if I == self.to {
			T
		} else if I == self.from {
			1.0 - T
		} else {
			0.0
		}

	}

	pub fn settled(&self, NowMs: u64) -> bool {
		self.motion.settled(NowMs)
	}
}

pub fn swap_width(Share: f32, Open: f32) -> f32 {
	(HEAD + (Open - HEAD) * Share).max(0.0)
}

pub fn mixer_rows(Apps: &[usize]) -> usize {

	let Sections: usize = Apps.iter().map(|A| MIXER_DEVICE_ROWS + A).sum();
	Sections.max(1) + 1

}

pub const MIXER_DEVICE_ROWS: usize = 2;

pub fn mixer_slot(Apps: &[usize], Slot: usize) -> Option<(usize, Option<usize>)> {

	let mut At = Slot;
	for (D, &N) in Apps.iter().enumerate() {
		if At == 0 {
			return Some((D, None));
		}
		if At <= N {
			return Some((D, Some(At - 1)));
		}
		At -= N + 1;
	}
	None

}

pub fn mixer_set<K: PartialEq>(Set: &mut Vec<(K, f32)>, Key: K, Level: f32) {

	Set.retain(|(K, _)| *K != Key);
	Set.push((Key, Level));

}

pub fn open_width(Items: usize, Room: f32) -> f32 {
	(Room - Items.saturating_sub(1) as f32 * (HEAD + ROW_GAP)).max(0.0)
}

pub fn card_inner_width(PanelWidth: f32) -> f32 {
	(PanelWidth - 2.0 * PAD - CARD_HORIZONTAL_PADDING).max(0.0)
}

pub fn open_slider(Open: f32, Room: f32) -> f32 {

	let MaxWidth = SLIDER_W + (Room - CARD_INNER).max(0.0);
	(Open - HEAD - ROW_GAP).clamp(0.0, MaxWidth)

}

pub fn bottom_buttons(Count: usize, Room: f32) -> (f32, f32) {

	let Room = Room.max(0.0);
	let Fits = |Size: f32, Gap: f32| Count as f32 * Size + Count.saturating_sub(1) as f32 * Gap <= Room;
	if Fits(BOTTOM_H, 6.0) {
		return (BOTTOM_H, 6.0);
	}
	let CompactGap = if Room >= Count as f32 * 16.0 + Count.saturating_sub(1) as f32 * 4.0 {
		4.0
	} else {
		0.0
	};
	(
		((Room - Count.saturating_sub(1) as f32 * CompactGap) / Count.max(1) as f32).floor().clamp(0.0, BOTTOM_H),
		CompactGap,
	)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
	Dark,
	Awake,
	Power,
	NightLight,
	Focus,
	Airplane,
	Project,
	Cast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct QuickState {
	pub dark: bool,
	pub awake: bool,
	pub power: Option<PowerMode>,
	pub saver: bool,
}

impl Quick {
	pub const ALL: [Quick; 8] = [Quick::Dark, Quick::Awake, Quick::Power, Quick::NightLight, Quick::Focus, Quick::Airplane, Quick::Project, Quick::Cast];

	pub fn key(self) -> &'static str {
		match self {
			Quick::Dark => "quick.dark",
			Quick::Awake => "quick.awake",
			Quick::Power => "quick.power",
			Quick::NightLight => "quick.nightlight",
			Quick::Focus => "quick.focus",
			Quick::Airplane => "quick.airplane",
			Quick::Project => "quick.project",
			Quick::Cast => "quick.cast",
		}
	}

	pub fn name(self, W: Words) -> &'static str {
		(W.tr)(match self {
			Quick::Dark => "Koyu tema",
			Quick::Awake => "Uyanık tut",
			Quick::Power => "Güç modu",
			Quick::NightLight => "Gece ışığı",
			Quick::Focus => "Rahatsız etmeyin",
			Quick::Airplane => "Uçak modu",
			Quick::Project => "Yansıt",
			Quick::Cast => "Yayınla",
		})
	}

	pub fn page(self) -> Option<&'static str> {
		match self {
			Quick::NightLight => Some("ms-settings:nightlight"),
			Quick::Focus => Some("ms-settings:notifications"),
			Quick::Airplane => Some("ms-settings:network-airplanemode"),
			Quick::Cast => Some("ms-settings-connectabledevices:devicediscovery"),
			Quick::Dark | Quick::Awake | Quick::Power | Quick::Project => None,
		}
	}

	pub fn page_at(self, s: &QuickState) -> Option<&'static str> {
		match self {
			Quick::Power if s.saver => Some("ms-settings:batterysaver"),
			_ => self.page(),
		}
	}

	pub fn icon(self, s: &QuickState) -> L {
		match self {
			Quick::Dark => L::Moon,
			Quick::Awake => L::Coffee,
			Quick::Power => match s.power {
				_ if s.saver => L::Leaf,
				Some(PowerMode::Efficiency) => L::Leaf,
				Some(PowerMode::Performance) => L::Zap,
				_ => L::Gauge,
			},
			Quick::NightLight => L::Sunset,
			Quick::Focus => L::BellOff,
			Quick::Airplane => L::Plane,
			Quick::Project => L::Projector,
			Quick::Cast => L::Cast,
		}
	}

	pub fn lit(self, s: &QuickState) -> bool {
		match self {
			Quick::Dark => s.dark,
			Quick::Awake => s.awake,
			Quick::Power => s.saver || s.power.is_some_and(|M| M != PowerMode::Balanced),
			_ => false,
		}
	}

	pub fn tip(self, s: &QuickState, W: Words) -> &'static str {
		match (self, s.power) {
			(Quick::Power, _) if s.saver => (W.tr)("Güç modu: enerji tasarrufu açık"),
			(Quick::Power, Some(PowerMode::Efficiency)) => (W.tr)("Güç modu: en iyi verimlilik"),
			(Quick::Power, Some(PowerMode::Performance)) => (W.tr)("Güç modu: en iyi performans"),
			(Quick::Power, _) => (W.tr)("Güç modu: dengeli"),
			_ => self.name(W),
		}
	}
}

pub const PARTS: [&str; 10] = ["wifi", "bluetooth", "network", "battery", "quick", "inuse", "media", "sound", "mic", "brightness"];

pub fn part_name(Key: &str, W: Words) -> &'static str {
	(W.tr)(match Key {
		"wifi" => return "Wi-Fi",
		"bluetooth" => return "Bluetooth",
		"network" => "Ağ",
		"battery" => "Pil",
		"quick" => "Hızlı düğmeler",
		"inuse" => "Mikrofon ve kamera kullanımı",
		"media" => "Şimdi çalıyor",
		"sound" => "Ses",
		"mic" => "Mikrofon",
		_ => "Parlaklık",
	})
}

pub fn quick_buttons(Hidden: &dyn Fn(&str) -> bool, s: &QuickState) -> Vec<Quick> {

	if Hidden("quick") {
		return Vec::new();
	}
	Quick::ALL.into_iter().filter(|Q| !Hidden(Q.key()) && (*Q != Quick::Power || s.power.is_some())).collect()

}

pub fn with_hidden(List: &[String], Key: &str, Hide: bool) -> Vec<String> {

	let Order = |K: &str| PARTS.iter().position(|P| *P == K).or_else(|| Quick::ALL.iter().position(|Q| Q.key() == K).map(|I| PARTS.len() + I)).unwrap_or(usize::MAX);
	let mut Out: Vec<String> = List.iter().filter(|K| K.as_str() != Key).cloned().collect();
	if Hide {
		Out.push(Key.to_string());
	}
	Out.sort_by_key(|K| Order(K));
	Out.dedup();
	Out

}

pub fn in_use_text(U: &InUse, W: Words) -> String {

	let Part = |Label: &str, Apps: &[String]| (!Apps.is_empty()).then(|| format!("{Label}: {}", Apps.join(", ")));
	[Part((W.tr)("Mikrofon"), &U.microphone), Part((W.tr)("Kamera"), &U.camera)].into_iter().flatten().collect::<Vec<_>>().join(" · ")

}

#[derive(Clone, Copy)]
pub struct Words {
	pub tr: fn(&'static str) -> &'static str,
	pub pct: fn(u8) -> String,
}

impl Words {
	pub fn current() -> Words {
		Words { tr: crate::i18n::t, pct: |P| crate::i18n::pct(f32::from(P)) }
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileText {
	pub title: String,
	pub subtitle: String,
	pub active: bool,
}

pub fn signal_word(Bars: u8, W: Words) -> &'static str {
	match Bars {
		0..=1 => (W.tr)("Zayıf"),
		2..=3 => (W.tr)("Orta"),
		_ => (W.tr)("Güçlü"),
	}
}

pub fn reach_word(Reach: Reach, W: Words) -> &'static str {
	match Reach {
		Reach::Internet => (W.tr)("Bağlı"),
		Reach::SignIn => (W.tr)("Eylem gerekiyor"),
		Reach::Local | Reach::None => (W.tr)("İnternet yok"),
	}
}

pub fn network_text(s: &NetworkSnapshot, W: Words) -> TileText {

	let Tr = W.tr;
	let T = |Title: String, Subtitle: String, Active: bool| TileText { title: Title, subtitle: Subtitle, active: Active };
	match &s.link {
		Link::Disconnected => T(Tr("Ağ").into(), Tr("Bağlı değil").into(), false),
		Link::Ethernet => T("Ethernet".into(), reach_word(s.reach, W).into(), true),
		Link::WiFi { name: Name, bars: Bars } => {
			let Title = if Name.trim().is_empty() { "Wi-Fi".to_string() } else { Name.clone() };
			let State = if s.reach == Reach::Internet { signal_word(*Bars, W) } else { reach_word(s.reach, W) };
			T(Title, format!("Wi-Fi · {State}"), true)
		}
		Link::Cellular => T(Tr("Hücresel").into(), reach_word(s.reach, W).into(), true),
		Link::Other => T(Tr("Ağ").into(), Tr("Bağlı").into(), true),
	}

}

pub fn wired_text(Enabled: bool, Net: Option<&NetworkSnapshot>, W: Words) -> TileText {

	let Tr = W.tr;
	let T = |Subtitle: &str, Active: bool| TileText { title: "Ethernet".into(), subtitle: Subtitle.into(), active: Active };
	if !Enabled {
		return T(Tr("Kapalı"), false);
	}
	match Net.map(|N| (&N.link, N.reach)) {
		Some((Link::Ethernet, Reach)) => T(reach_word(Reach, W), true),
		_ => T(Tr("Bağlı değil"), true),
	}

}

pub fn wifi_text(s: &WifiSnapshot, Net: Option<&NetworkSnapshot>, W: Words) -> TileText {

	let Tr = W.tr;
	let Name = s.connected().map(|N| N.ssid.clone()).or_else(|| match Net.map(|N| &N.link) {
		Some(Link::WiFi { name: Name, .. }) if !Name.trim().is_empty() => Some(Name.clone()),
		_ => None,
	});
	let Subtitle = match s.power {
		Power::Disabled => Tr("Kullanılamıyor").to_string(),
		Power::Off => Tr("Kapalı").to_string(),
		Power::On => Name.unwrap_or_else(|| Tr("Bağlı değil").to_string()),
	};
	TileText { title: "Wi-Fi".into(), subtitle: Subtitle, active: s.power == Power::On }

}

pub fn wifi_tag(s: &WifiSnapshot) -> Option<String> {
	match s.standard {
		Some(St) if s.power == Power::On => Some(St.short()),
		_ => s.card_generation.map(|G| G.to_string()),
	}
}

pub fn wifi_title(s: &WifiSnapshot) -> String {
	wifi_tag(s).map_or_else(|| "Wi-Fi".into(), |T| format!("Wi-Fi {T}"))
}

pub fn bluetooth_tag(s: &BluetoothSnapshot) -> Option<String> {
	s.version.map(str::to_string)
}

pub fn bt_connected_key(Voice: bool, Music: bool) -> &'static str {
	match (Voice, Music) {
		(true, true) => "Bağlı · ses, müzik",
		(true, false) => "Bağlı · ses",
		(false, true) => "Bağlı · müzik",
		(false, false) => "Bağlı",
	}
}

pub fn bluetooth_title(s: &BluetoothSnapshot) -> String {
	bluetooth_tag(s).map_or_else(|| "Bluetooth".into(), |T| format!("Bluetooth {T}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRow {
	pub name: String,
	pub value: String,
	pub open: Option<String>,
}

pub fn dns_text(Servers: &[String], Gateway: Option<&str>, W: Words) -> String {

	let mut Out: Vec<String> = Vec::new();
	for s in Servers {
		let Name = match dns_owner(s, Gateway) {
			DnsOwner::Router => (W.tr)("Modem (İSS)").to_string(),
			DnsOwner::Known(Name) => Name.to_string(),
			DnsOwner::Local => (W.tr)("Yerel ağ").to_string(),
			DnsOwner::Other => s.clone(),
		};
		if !Out.contains(&Name) {
			Out.push(Name);
		}
	}
	Out.join(", ")

}

pub fn speed_text(Mbps: u64, W: Words) -> String {
	if Mbps >= 1000 {
		let Gb = Mbps as f64 / 1000.0;
		let Number = if (Gb - Gb.round()).abs() < 0.05 { format!("{}", Gb.round() as u64) } else { format!("{Gb:.1}") };
		format!("{Number} {}", (W.tr)("Gb/sn"))
	} else {
		format!("{Mbps} {}", (W.tr)("Mb/sn"))
	}
}

pub fn network_rows(s: &NetworkSnapshot, W: Words) -> Vec<NetRow> {

	let Tr = W.tr;
	let Row = |Name: &'static str, Value: String, Open: Option<String>| NetRow { name: Tr(Name).to_string(), value: Value, open: Open };
	let State = match (&s.link, s.reach) {
		(Link::Disconnected, _) => Tr("Bağlı değil"),
		(_, Reach) => reach_word(Reach, W),
	};
	let SignIn = (s.link != Link::Disconnected && s.reach == Reach::SignIn).then(|| SIGN_IN_PAGE.to_string());
	let mut Rows = vec![Row("Durum", State.to_string(), SignIn)];
	if let Some(A) = s.address.as_ref().filter(|A| !A.trim().is_empty()) {
		Rows.push(Row("IP adresi", A.clone(), None));
	}
	if let Some(G) = s.gateway.as_ref().filter(|G| !G.trim().is_empty()) {
		match router_page(G) {
			Some(Page) => Rows.push(Row("Modem arayüzü", G.clone(), Some(Page))),
			None => Rows.push(Row("Ağ geçidi", G.clone(), None)),
		}
	}
	if !s.dns.is_empty() {
		Rows.push(Row("DNS", dns_text(&s.dns, s.gateway.as_deref(), W), None));
	}
	if let Some(Speed) = s.speed_mbps {
		Rows.push(Row("Hız", speed_text(Speed, W), None));
	}
	Rows

}

pub fn bluetooth_text(s: &BluetoothSnapshot, W: Words) -> TileText {

	let Tr = W.tr;
	let Subtitle = match s.power {
		Power::Disabled => Tr("Kullanılamıyor").to_string(),
		Power::Off => Tr("Kapalı").to_string(),
		Power::On => match s.connected.as_slice() {
			[] => Tr("Açık").to_string(),
			[One] => One.clone(),
			[First, Rest @ ..] => format!("{First} +{}", Rest.len()),
		},
	};
	TileText { title: "Bluetooth".into(), subtitle: Subtitle, active: s.power == Power::On }

}

pub fn battery_text(s: &BatterySnapshot, W: Words) -> TileText {

	let Tr = W.tr;
	let Level = s.percent.map(|P| (W.pct)(P));
	let State = if s.saver {
		Some(Tr("Pil tasarrufu"))
	} else if s.charging {
		Some(Tr("Şarj oluyor"))
	} else if s.on_ac {
		Some(Tr("Prize takılı"))
	} else {
		None
	};
	let Subtitle = match (Level, State) {
		(Some(L), Some(St)) => format!("{L} · {St}"),
		(Some(L), None) => L,
		(None, Some(St)) => St.to_string(),
		(None, None) => String::new(),
	};
	TileText { title: Tr("Pil").into(), subtitle: Subtitle, active: s.charging || s.on_ac }

}

pub fn sound_device_text(s: &AudioSnapshot, W: Words) -> String {
	if s.device.trim().is_empty() { (W.tr)("Ses aygıtı").to_string() } else { s.device.clone() }
}

pub fn media_lines(s: &MediaSession, W: Words) -> (String, String, String) {

	let App = if s.app.is_empty() { (W.tr)("Şimdi çalıyor").to_string() } else { s.app.clone() };
	if s.title.trim().is_empty() { (App.clone(), App, String::new()) } else { (App, s.title.clone(), s.artist.clone()) }

}

pub fn media_source_line(App: &str, Source: usize, Sources: usize) -> String {
	if Sources > 1 { format!("{App} · {}/{Sources}", Source.min(Sources - 1) + 1) } else { App.to_string() }
}

pub fn media_time(T: &Timeline, Playing: bool, Now: std::time::Instant) -> String {
	format!("{} / {}", fw_win::sysstatus::media::clock(T.position_at(Now, Playing)), fw_win::sysstatus::media::clock(T.duration_ms))
}

pub fn network_icon(G: NetworkGlyph) -> L {
	match G {
		NetworkGlyph::Off => L::WifiOff,
		NetworkGlyph::Ethernet => L::EthernetPort,
		NetworkGlyph::WiFi(0) => L::WifiZero,
		NetworkGlyph::WiFi(1) => L::WifiLow,
		NetworkGlyph::WiFi(2) => L::WifiHigh,
		NetworkGlyph::WiFi(_) => L::Wifi,
		NetworkGlyph::Other => L::Network,
		NetworkGlyph::NoInternet => L::GlobeOff,
	}
}

pub fn signal_icon(Bars: u8) -> L {
	network_icon(NetworkGlyph::WiFi(wifi_steps(Bars)))
}

pub fn wifi_icon(s: &WifiSnapshot) -> L {

	if s.power != Power::On {
		return L::WifiOff;
	}
	s.connected().map_or(L::Wifi, |N| signal_icon(N.bars))

}

pub fn volume_icon(G: VolumeGlyph) -> L {
	match G {
		VolumeGlyph::Unavailable => L::VolumeOff,
		VolumeGlyph::Muted => L::VolumeX,
		VolumeGlyph::Silent => L::Volume,
		VolumeGlyph::Low => L::Volume1,
		VolumeGlyph::High => L::Volume2,
	}
}

pub fn bluetooth_icon(s: &BluetoothSnapshot) -> L {
	match s.power {
		Power::On if !s.connected.is_empty() => L::BluetoothConnected,
		Power::On => L::Bluetooth,
		Power::Off | Power::Disabled => L::BluetoothOff,
	}
}

pub fn battery_icon(s: &BatterySnapshot) -> L {

	if s.charging {
		return L::BatteryCharging;
	}
	match s.percent {
		None => L::Battery,
		Some(0..=10) => L::BatteryWarning,
		Some(11..=35) => L::BatteryLow,
		Some(36..=70) => L::BatteryMedium,
		Some(_) => L::BatteryFull,
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryTone {
	Plain,
	Charging,
	Low,
	Critical,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatteryBlock {
	pub fill: f32,
	pub number: String,
	pub glyph: Option<L>,
	pub tone: BatteryTone,
}

pub fn battery_block(s: &BatterySnapshot) -> BatteryBlock {

	let Tone = battery_tone(s);
	BatteryBlock {
		fill: s.percent.map_or(0.0, |P| f32::from(P.min(100)) / 100.0),
		number: s.percent.map(|P| P.to_string()).unwrap_or_default(),
		glyph: if s.charging {
			Some(L::Zap)
		} else if Tone == BatteryTone::Critical {
			Some(L::TriangleAlert)
		} else {
			s.saver.then_some(L::Leaf)
		},
		tone: Tone,
	}

}

pub fn battery_fill_outline(W: f32, H: f32, R: f32, FillW: f32) -> Vec<(f32, f32)> {

	if FillW <= 0.0 || W <= 0.0 || H <= 0.0 {
		return Vec::new();
	}
	let R = R.min(W / 2.0).min(H / 2.0).max(0.0);

	let Corners = [(W - R, R, -90.0f32), (W - R, H - R, 0.0), (R, H - R, 90.0), (R, R, 180.0)];
	let mut Shape = Vec::with_capacity(4 * (6usize + 1));
	for (Cx, Cy, Start) in Corners {
		for I in 0..=6usize {
			let A = (Start + 90.0 * I as f32 / 6usize as f32).to_radians();
			Shape.push((Cx + R * A.cos(), Cy + R * A.sin()));
		}
	}
	if FillW >= W {
		return Shape;
	}
	let mut Out = Vec::with_capacity(Shape.len() + 2);
	for I in 0..Shape.len() {
		let (A, B) = (Shape[I], Shape[(I + 1) % Shape.len()]);
		let (AIn, BIn) = (A.0 <= FillW, B.0 <= FillW);
		if AIn {
			Out.push(A);
		}
		if AIn != BIn {
			let T = (FillW - A.0) / (B.0 - A.0);
			Out.push((FillW, A.1 + T * (B.1 - A.1)));
		}
	}
	Out

}

pub fn battery_tone(s: &BatterySnapshot) -> BatteryTone {

	if s.charging {
		return BatteryTone::Charging;
	}
	match s.percent {
		Some(P) if !s.on_ac && P <= 15 => BatteryTone::Critical,
		Some(P) if !s.on_ac && P <= 25 => BatteryTone::Low,
		_ => BatteryTone::Plain,
	}

}

pub fn mute_target(SnapshotMuted: bool, Pending: Option<(bool, u64)>) -> bool {
	match Pending {
		Some((Asked, AgeMs)) if AgeMs < MUTE_PENDING_MS => !Asked,
		_ => !SnapshotMuted,
	}
}

pub fn slider_parts(Steps: u32) -> u32 {
	if Steps >= 2 { (Steps - 1).min(100) } else { 100 }
}

pub fn slider_key(Frac: f32, Key: &str, Shift: bool, Parts: u32) -> Option<f32> {

	let One = 1.0 / Parts.max(1) as f32;
	let Ten = (One * 10.0).min(1.0);
	let Next = match Key {
		"right" | "up" => Frac + if Shift { Ten } else { One },
		"left" | "down" => Frac - if Shift { Ten } else { One },
		"pageup" => Frac + Ten,
		"pagedown" => Frac - Ten,
		"home" => 0.0,
		"end" => 1.0,
		_ => return None,
	};
	Some(Next.clamp(0.0, 1.0))

}

pub fn slider_fraction_at(X: f32, Left: f32, Width: f32) -> f32 {

	let Thumb = crate::liquid::SL_REST_W;
	let Run = (Width - Thumb).max(1.0);
	((X - Left - Thumb / 2.0) / Run).clamp(0.0, 1.0)

}

pub fn volume_chime_delay(SinceLastMs: Option<u64>) -> Option<u64> {
	match SinceLastMs {
		Some(Elapsed) if Elapsed < VOLUME_CHIME_COOLDOWN_MS => Some(VOLUME_CHIME_COOLDOWN_MS - Elapsed),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::sysstatus::network::Reach;

	fn tr_tr(s: &'static str) -> &'static str {
		s
	}

	fn tr_en(s: &'static str) -> &'static str {
		crate::i18n_en::EN.iter().find(|(K, _)| *K == s).map(|(_, V)| *V).unwrap_or_else(|| panic!("no English pair for {s:?}"))
	}

	const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
	const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

	fn net(link: Link, Reach: Reach) -> NetworkSnapshot {
		NetworkSnapshot { available: true, link, reach: Reach, ..Default::default() }
	}

	fn bt(power: Power, Connected: &[&str]) -> BluetoothSnapshot {

		let Connected: Vec<String> = Connected.iter().map(|s| s.to_string()).collect();
		BluetoothSnapshot { available: true, power, devices: fw_win::sysstatus::bluetooth::devices_of(Vec::new(), &Connected), connected: Connected, version: None }

	}

	fn bat(Percent: Option<u8>, Charging: bool, OnAc: bool, Saver: bool) -> BatterySnapshot {
		BatterySnapshot { present: true, percent: Percent, charging: Charging, on_ac: OnAc, saver: Saver, minutes_left: None }
	}

	fn wifi(power: Power, Nets: &[(&str, u8, bool)]) -> WifiSnapshot {

		let Networks = Nets.iter().map(|(Ssid, Bars, Connected)| fw_win::sysstatus::wifi::Network { ssid: Ssid.to_string(), bars: *Bars, secured: true, profile: None, connected: *Connected, auth: fw_win::sysstatus::wifi::Auth::Wpa2 }).collect();
		WifiSnapshot { available: true, power, networks: Networks, listing: Listing::Ok, standard: None, card_generation: None }

	}

	#[test]
	fn the_titles_name_the_wifi_standard_in_use_and_the_bluetooth_version() {

		use fw_win::sysstatus::wifi::Standard;
		let mut W = wifi(Power::On, &[("Ev", 5, true)]);
		assert_eq!((wifi_tag(&W), wifi_title(&W)), (None, "Wi-Fi".into()), "the standard not known: the plain name");
		W.standard = Some(Standard { generation: 6, six_ghz: true });
		assert_eq!((wifi_tag(&W), wifi_title(&W)), (Some("6E".into()), "Wi-Fi 6E".into()));
		assert_eq!(wifi_text(&W, None, TR).title, "Wi-Fi", "the tile's name stays short: the tag stands beside it");
		W.power = Power::Off;
		assert_eq!(wifi_tag(&W), None, "off: no standard, whatever was last read");
		W.card_generation = Some(7);
		assert_eq!((wifi_tag(&W), wifi_title(&W)), (Some("7".into()), "Wi-Fi 7".into()), "off or not connected: the card's best");
		W.power = Power::On;
		assert_eq!(wifi_tag(&W), Some("6E".into()), "connected: the connection's, not the card's");
		let mut B = bt(Power::On, &[]);
		assert_eq!((bluetooth_tag(&B), bluetooth_title(&B)), (None, "Bluetooth".into()));
		B.version = Some("5.4");
		assert_eq!((bluetooth_tag(&B), bluetooth_title(&B)), (Some("5.4".into()), "Bluetooth 5.4".into()));
		B.power = Power::Off;
		assert_eq!(bluetooth_tag(&B), Some("5.4".into()), "the adapter's version, whether it is on or not");

	}

	#[test]
	fn a_desktop_with_a_network_and_a_bluetooth_radio_gets_two_tiles_and_a_laptop_three() {

		let N = net(Link::Ethernet, Reach::Internet);
		let B = bt(Power::Off, &[]);
		let none = BatterySnapshot::default();
		assert_eq!(tiles(Some(&N), None, Some(&B), Some(&none)), vec![Tile::Network, Tile::Bluetooth], "no battery: no battery tile");
		assert_eq!(tiles(Some(&N), None, Some(&B), Some(&bat(Some(50), false, false, false))), vec![Tile::Network, Tile::Bluetooth, Tile::Battery]);
		assert_eq!(tiles(Some(&N), None, Some(&BluetoothSnapshot::default()), None), vec![Tile::Network]);
		assert_eq!(tiles(Some(&N), None, None, None), vec![Tile::Network]);
		assert_eq!(tiles(Some(&NetworkSnapshot::default()), None, Some(&B), None), vec![Tile::Bluetooth]);
		assert!(tiles(None, None, None, None).is_empty());
		assert_eq!(tiles(Some(&N), Some(&WifiSnapshot::default()), Some(&B), None), vec![Tile::Network, Tile::Bluetooth]);

	}

	#[test]
	fn a_machine_with_a_wifi_radio_has_a_wifi_tile_and_the_cable_keeps_its_own() {

		let B = bt(Power::On, &[]);
		let Off = wifi(Power::Off, &[]);
		assert_eq!(tiles(Some(&net(Link::Ethernet, Reach::Internet)), Some(&Off), Some(&B), None), vec![Tile::Wifi, Tile::Bluetooth, Tile::Network]);
		let On = wifi(Power::On, &[("Ev", 4, true)]);
		assert_eq!(tiles(Some(&net(Link::WiFi { name: "Ev".into(), bars: 4 }, Reach::Internet)), Some(&On), Some(&B), None), vec![Tile::Wifi, Tile::Bluetooth]);
		assert_eq!(tiles(Some(&net(Link::Disconnected, Reach::None)), Some(&On), Some(&B), None), vec![Tile::Wifi, Tile::Bluetooth]);
		assert_eq!(tiles(Some(&net(Link::Disconnected, Reach::None)), Some(&On), Some(&B), Some(&bat(Some(50), false, false, false))), vec![Tile::Wifi, Tile::Bluetooth, Tile::Battery]);
		assert_eq!(tiles(Some(&net(Link::Ethernet, Reach::Internet)), Some(&Off), None, None), vec![Tile::Wifi, Tile::Network]);
		assert_eq!(tiles(Some(&net(Link::Other, Reach::Internet)), Some(&Off), None, None), vec![Tile::Wifi, Tile::Network], "a VPN adapter is a connection of its own too");
		assert_eq!([Tile::Wifi, Tile::Bluetooth, Tile::Network, Tile::Battery].map(detail_of), [Some(Detail::Wifi), Some(Detail::Bluetooth), Some(Detail::Network), None]);

	}

	#[test]
	fn the_sections_follow_what_exists_and_the_bottom_row_is_always_there() {

		assert_eq!(sections(&Shown::default()), vec![Section::Bottom]);
		let All = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
		assert_eq!(sections(&All), vec![Section::Tiles(2), Section::Media, Section::Sound, Section::Brightness(1), Section::Bottom]);
		assert_eq!(sections(&Shown { tiles: 1, ..Default::default() })[0], Section::Tiles(1));
		assert_eq!(sections(&Shown { tiles: 4, ..Default::default() })[0], Section::Tiles(2));

	}

	#[test]
	fn a_detail_takes_the_place_of_what_it_opens_over_and_the_panel_keeps_its_height() {

		let All = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
		let Above = 2.0 * TILE_H + GAP + GAP + MEDIA_H;
		let Below = MEDIA_H + GAP + SOUND_H + GAP + BRIGHTNESS_H;
		let Outputs = Shown { detail: Some((Detail::Outputs, 6)), ..All };
		assert_eq!(sections(&Outputs), vec![Section::Detail(Detail::Outputs, Above), Section::Sound, Section::Brightness(1), Section::Bottom]);
		assert_eq!(height(&Outputs), height(&All), "the panel does not grow");
		assert!(detail_height(6) <= Above, "five devices and the link fit there without scrolling");
		assert_eq!(height(&Shown { detail: Some((Detail::Outputs, 40)), ..All }), height(&All));
		for D in [Detail::Wifi, Detail::Bluetooth, Detail::Network] {
			let Open = Shown { detail: Some((D, 12)), ..All };
			assert_eq!(sections(&Open), vec![Section::Tiles(2), Section::Detail(D, Below), Section::Bottom]);
			assert_eq!(height(&Open), height(&All));
		}
		let Quiet = Shown { tiles: 2, media: false, sound: true, brightness: 1, detail: None, ..Default::default() };
		let Small = Shown { detail: Some((Detail::Outputs, 6)), ..Quiet };
		assert_eq!(sections(&Small)[0], Section::Detail(Detail::Outputs, detail_height(DETAIL_USABLE_ROWS)));
		assert_eq!(height(&Small), height(&Quiet) + detail_height(DETAIL_USABLE_ROWS) - TILE_H);
		let Two = Shown { detail: Some((Detail::Outputs, 2)), ..Quiet };
		assert_eq!(sections(&Two)[0], Section::Detail(Detail::Outputs, detail_height(2)), "a short list is as tall as it is");
		assert!(detail_height(2) > TILE_H);
		let Bare = Shown { tiles: 0, media: false, sound: true, brightness: 0, detail: Some((Detail::Outputs, 3)), ..Default::default() };
		assert_eq!(sections(&Bare), vec![Section::Detail(Detail::Outputs, detail_height(3)), Section::Sound, Section::Bottom]);
		assert_eq!(sections(&Shown { sound: false, detail: Some((Detail::Outputs, 3)), ..All }), sections(&Shown { sound: false, ..All }));
		assert_eq!(sections(&Shown { tiles: 0, detail: Some((Detail::Wifi, 3)), ..All }), sections(&Shown { tiles: 0, ..All }));

	}

	#[test]
	fn a_detail_grows_from_the_edge_that_stays_and_the_panel_grows_only_where_it_must() {

		let All = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
		assert_eq!(layout(&All), Layout { before: vec![Section::Tiles(2), Section::Media, Section::Sound, Section::Brightness(1)], area: None, after: vec![Section::Bottom] });
		let Outputs = Shown { detail: Some((Detail::Outputs, 6)), ..All };
		let L = layout(&Outputs);
		let A = L.area.clone().unwrap();
		assert_eq!((A.kind, A.upwards, A.covered.clone()), (Detail::Outputs, true, vec![Section::Tiles(2), Section::Media]));
		assert_eq!(A.height, A.room);
		assert_eq!((L.before, L.after), (vec![], vec![Section::Sound, Section::Brightness(1), Section::Bottom]));
		for T in [0.0, 0.3, 1.0, 1.07, -0.05] {
			assert_eq!(A.place(T), A.room, "t {T}");
			assert_eq!(height_at(&Outputs, T), height(&All), "t {T}");
		}
		assert_eq!(A.card(0.0), 0.0);
		assert_eq!(A.card(0.5), A.height / 2.0);
		assert_eq!(A.card(1.0), A.height);
		assert!(A.card(1.04) > A.height);
		assert_eq!(A.card(-0.03), 0.0, "folding back past nothing is nothing");
		let A = layout(&Shown { detail: Some((Detail::Bluetooth, 3)), ..All }).area.unwrap();
		assert_eq!((A.upwards, A.covered), (false, vec![Section::Media, Section::Sound, Section::Brightness(1)]));
		let Quiet = Shown { tiles: 2, media: false, sound: true, brightness: 1, detail: None, ..Default::default() };
		let Small = Shown { detail: Some((Detail::Outputs, 6)), ..Quiet };
		let A = layout(&Small).area.unwrap();
		assert_eq!((A.room, A.height), (TILE_H, detail_height(DETAIL_USABLE_ROWS)));
		assert_eq!(A.place(0.0), TILE_H);
		assert_eq!(A.place(0.5), (TILE_H + A.height) / 2.0);
		assert_eq!(A.place(1.2), A.height);
		assert_eq!(height_at(&Small, 0.0), height(&Quiet), "folded: the panel as it was");
		assert_eq!(height_at(&Small, 1.0), height(&Small));
		assert_eq!(height_at(&Small, 1.3), height(&Small));
		assert!(height_at(&Small, 0.5) > height(&Quiet) && height_at(&Small, 0.5) < height(&Small));

	}

	#[test]
	fn a_detail_has_its_place_on_every_machine() {

		for Bits in 0u32..(1 << 8) {
			let On = |Bit: u32| Bits & (1 << Bit) != 0;
			let Base = Shown { tiles: [0, 1, 2, 3][(Bits & 3) as usize], media: On(2), sound: On(3), brightness: [0, 1, 2, 4][((Bits >> 6) & 3) as usize] * usize::from(On(4)), in_use: On(5), detail: None };
			for D in [Detail::Outputs, Detail::Inputs, Detail::Wifi, Detail::Bluetooth, Detail::Network] {
				for Rows in [1usize, 2, 6, 30] {
					let Open = Shown { detail: Some((D, Rows)), ..Base };
					let L = layout(&Open);
					let Owner = if D.upwards() { Base.sound } else { Base.tiles > 0 };
					assert_eq!(L.area.is_some(), Owner, "{Open:?}");
					assert_eq!(height_at(&Open, 0.0), height(&Base), "folded is the panel without it: {Open:?}");
					assert!(height(&Open) >= height(&Base), "{Open:?}");
					let Some(A) = L.area else { continue };
					let mut All: Vec<Section> = L.before.iter().chain(&A.covered).chain(&L.after).copied().collect();
					let mut Want = sections(&Base);
					let Key = |s: &Section| format!("{s:?}");
					All.sort_by_key(Key);
					Want.sort_by_key(Key);
					assert_eq!(All, Want, "{Open:?}");
					assert!(A.height >= detail_height(Rows.min(DETAIL_USABLE_ROWS)), "{Open:?}");
					assert!(A.height >= A.room);
					assert_eq!(A.place(1.0), A.height);
					let Hs: Vec<f32> = (0..=10).map(|I| height_at(&Open, I as f32 / 10.0)).collect();
					assert!(Hs.windows(2).all(|w| w[1] >= w[0]), "{Open:?}: {Hs:?}");
					assert_eq!(height_at(&Open, 1.0), height(&Open));
				}
			}
		}
		let Bare = Shown { tiles: 0, media: false, sound: true, brightness: 0, detail: Some((Detail::Outputs, 3)), ..Default::default() };
		let A = layout(&Bare).area.unwrap();
		assert_eq!((A.room, A.spare_gap(0.0), A.spare_gap(0.5), A.spare_gap(1.0)), (0.0, GAP, GAP / 2.0, 0.0));
		let Roomy = layout(&Shown { tiles: 2, ..Bare }).area.unwrap();
		assert_eq!(Roomy.spare_gap(0.0), 0.0);

	}

	#[test]
	fn the_output_list_reports_endpoint_heights_when_grown_and_follows_spring_when_plain() {

		let Base = Shown { tiles: 2, media: true, sound: true, ..Default::default() };
		let List = Shown { detail: Some((Detail::Outputs, 4)), ..Base };
		assert!(height(&List) > height(&Base));
		let mut U = Unfold::folded();
		U.go(true, 0, true);
		assert_eq!(U.host_height(&List, true, 0), height(&List));
		assert_eq!(U.host_height(&List, true, 45), height(&List));
		let MidOpen = U.host_height(&List, false, 60);
		assert!(MidOpen > height(&Base) && MidOpen < height(&List));
		U.go(false, 90, true);
		let End = 90 + U.remaining_ms(90);
		for Ms in [90, 140, 220, End.saturating_sub(1)] {
			assert_eq!(U.host_height(&List, true, Ms), height(&Base));
		}
		let MidClose = U.host_height(&List, false, 140);
		assert!(MidClose > height(&Base) && MidClose < height(&List));
		assert_eq!(U.host_height(&List, false, End), height(&Base));
		U.go(true, End, false);
		assert_eq!(U.host_height(&List, true, End), height(&List));
		assert_eq!(U.host_height(&List, false, End), height(&List));
		U.go(false, End, false);
		assert_eq!(U.host_height(&List, true, End), height(&Base));
		assert_eq!(U.host_height(&List, false, End), height(&Base));

	}

	#[test]
	fn a_detail_opens_on_a_spring_that_swings_a_little_past_and_keeps_its_speed_when_turned_round() {

		let mut U = Unfold::folded();
		assert_eq!((U.value(0), U.settled(0), U.opening()), (0.0, true, false));
		U.go(true, 1_000, true);
		assert!(U.opening() && !U.settled(1_000));
		assert_eq!(U.value(1_000), 0.0, "it starts where it was");
		let Rising: Vec<f32> = (0..=12).map(|I| U.value(1_000 + I * 10)).collect();
		assert!(Rising.windows(2).all(|w| w[1] > w[0]), "{Rising:?}");
		let Top = (0..800).map(|I| U.value(1_000 + I)).fold(0.0f32, f32::max);
		assert!(Top > 1.005 && Top < 1.08, "the swing past the end is small: {Top}");
		let End = (0..3_000u64).find(|I| U.settled(1_000 + I)).expect("it comes to rest");
		assert!(End > 200 && End < 1_500, "{End} ms");
		assert_eq!(U.value(1_000 + End), 1.0);
		let Same = U;
		U.go(true, 1_050, true);
		assert_eq!(U, Same);
		let mut U = Unfold::folded();
		U.go(true, 0, true);
		let At = U.value(90);
		U.go(false, 90, true);
		assert_eq!(U.value(90), At);
		assert!(U.value(100) > At, "it still carries its speed");
		assert!(!U.opening());
		let End = (0..3_000u64).find(|I| U.settled(90 + I)).unwrap();
		assert_eq!(U.value(90 + End), 0.0);
		let mut U = Unfold::folded();
		U.go(true, 5, false);
		assert_eq!((U.value(5), U.settled(5)), (1.0, true));
		U.go(false, 6, false);
		assert_eq!((U.value(6), U.settled(6), U.opening()), (0.0, true, false));
		assert_eq!((Unfold::open().value(0), Unfold::open().settled(0), Unfold::open().opening()), (1.0, true, true));

	}

	#[test]
	fn a_connected_device_says_which_of_its_sound_can_be_used() {

		let Keys = [(true, true), (true, false), (false, true), (false, false)].map(|(Voice, Music)| bt_connected_key(Voice, Music));
		assert_eq!(Keys, ["Bağlı · ses, müzik", "Bağlı · ses", "Bağlı · müzik", "Bağlı"]);
		for (Key, English) in Keys.iter().zip(["Connected · voice, music", "Connected · voice", "Connected · music", "Connected"]) {
			assert!(crate::i18n_en::EN.iter().any(|(tr, en)| tr == Key && *en == English), "{Key}");
		}

	}

	#[test]
	fn the_height_is_the_sections_the_gaps_and_the_padding() {

		assert_eq!(height(&Shown::default()), 2.0 * PAD + BOTTOM_H);
		let All = Shown { tiles: 2, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
		assert_eq!(height(&All), 2.0 * PAD + TILE_H + MEDIA_H + SOUND_H + BRIGHTNESS_H + BOTTOM_H + 4.0 * GAP);
		let Three = Shown { tiles: 3, ..All };
		assert_eq!(height(&Three), height(&All) + TILE_H + GAP);
		assert_eq!(height(&Shown { media: false, ..All }), height(&All) - MEDIA_H - GAP);

	}

	#[test]
	fn a_details_rows_are_counted_from_what_the_sources_say() {

		let Dev = |Id: &str| fw_win::sysstatus::audio::Device { id: Id.into(), name: Id.into(), default: false };
		let Audio = AudioSnapshot { available: true, devices: vec![Dev("a"), Dev("b"), Dev("c")], ..Default::default() };
		assert_eq!(detail_rows(Detail::Outputs, Some(&Audio), None, None, None, None), 4, "the devices and the link");
		assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::Off, &[])), None, None), 2);
		assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::On, &[])), None, None), 2);
		assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::On, &[("a", 1, false), ("b", 2, false), ("c", 3, true)])), None, None), 4);
		let Denied = WifiSnapshot { listing: Listing::Denied, ..wifi(Power::On, &[]) };
		assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&Denied), None, None), 3);
		assert_eq!(detail_rows(Detail::Wifi, None, None, None, None, None), 2);
		assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::Off, &[])), None), 2);
		assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::On, &[])), None), 2);
		assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::On, &["Fare", "Klavye"])), None), 3);
		let mut Eth = net(Link::Ethernet, Reach::Internet);
		assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&Eth)), 2);
		Eth.address = Some("192.168.1.20".into());
		assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&Eth)), 3);
		let Pairs = |s: &NetworkSnapshot, W: Words| network_rows(s, W).into_iter().map(|R| (R.name, R.value)).collect::<Vec<_>>();
		let Pair = |A: &str, B: &str| (A.to_string(), B.to_string());
		assert_eq!(Pairs(&Eth, TR), [Pair("Durum", "Bağlı"), Pair("IP adresi", "192.168.1.20")]);
		assert_eq!(Pairs(&Eth, EN), [Pair("Status", "Connected"), Pair("IP address", "192.168.1.20")]);
		assert_eq!(network_rows(&net(Link::Ethernet, Reach::Local), EN)[0].value, "No internet");
		assert_eq!(network_rows(&net(Link::Disconnected, Reach::None), TR)[0].value, "Bağlı değil");
		let Portal = network_rows(&net(Link::WiFi { name: "Train".into(), bars: 4 }, Reach::SignIn), EN);
		assert_eq!((Portal[0].value.as_str(), Portal[0].open.as_deref()), ("Action needed", Some(SIGN_IN_PAGE)));
		assert_eq!(network_rows(&net(Link::Ethernet, Reach::Local), EN)[0].open, None);
		Eth.gateway = Some("192.168.1.1".into());
		Eth.dns = vec!["fe80::1".into(), "1.1.1.1".into(), "1.0.0.1".into(), "192.168.1.1".into()];
		Eth.speed_mbps = Some(1000);
		assert_eq!(Pairs(&Eth, TR), [Pair("Durum", "Bağlı"), Pair("IP adresi", "192.168.1.20"), Pair("Modem arayüzü", "192.168.1.1"), Pair("DNS", "Modem (İSS), Cloudflare"), Pair("Hız", "1 Gb/sn")]);
		assert_eq!(Pairs(&Eth, EN)[2..], [Pair("Router page", "192.168.1.1"), Pair("DNS", "Router (ISP), Cloudflare"), Pair("Speed", "1 Gbps")]);
		let Opens: Vec<Option<String>> = network_rows(&Eth, TR).into_iter().map(|R| R.open).collect();
		assert_eq!(Opens, [None, None, Some("http://192.168.1.1".to_string()), None, None], "only the modem's row is a way somewhere");
		assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&Eth)), 6);
		Eth.gateway = Some("fe80::1".into());
		assert_eq!(network_rows(&Eth, TR)[2], NetRow { name: "Ağ geçidi".into(), value: "fe80::1".into(), open: None });
		assert_eq!(dns_text(&["192.168.1.53".into(), "8.8.8.8".into(), "8.8.4.4".into(), "212.156.4.4".into()], Some("192.168.1.1"), TR), "Yerel ağ, Google, 212.156.4.4");
		assert_eq!(dns_text(&[], None, TR), "");
		assert_eq!([speed_text(100, TR), speed_text(1000, TR), speed_text(2500, EN), speed_text(10_000, EN), speed_text(866, EN)], ["100 Mb/sn", "1 Gb/sn", "2.5 Gbps", "10 Gbps", "866 Mbps"]);

	}

	#[test]
	fn the_sections_stand_in_their_order_and_a_list_of_devices_covers_all_that_is_above_the_sound_card() {

		let All = Shown { in_use: true, tiles: 3, media: true, sound: true, brightness: 4, detail: None };
		assert_eq!(sections(&All), vec![Section::InUse, Section::Tiles(2), Section::Media, Section::Sound, Section::Brightness(4), Section::Bottom]);
		assert_eq!(height(&All), 2.0 * PAD + IN_USE_H + 2.0 * TILE_H + GAP + MEDIA_H + SOUND_H + BRIGHTNESS_H + BOTTOM_H + 5.0 * GAP);
		assert_eq!(height(&Shown { brightness: 1, ..All }), height(&All));
		for D in [Detail::Outputs, Detail::Inputs] {
			let L = layout(&Shown { detail: Some((D, 6)), ..All });
			let A = L.area.unwrap();
			assert!(A.upwards);
			assert_eq!(A.covered, vec![Section::InUse, Section::Tiles(2), Section::Media]);
			assert_eq!(L.after, vec![Section::Sound, Section::Brightness(4), Section::Bottom]);
		}
		let L = layout(&Shown { detail: Some((Detail::Wifi, 9)), ..All });
		assert_eq!(L.before, vec![Section::InUse, Section::Tiles(2)]);
		assert_eq!(L.area.unwrap().covered, vec![Section::Media, Section::Sound, Section::Brightness(4)]);
		assert_eq!(L.after, vec![Section::Bottom]);
		assert!(Detail::Outputs.upwards() && Detail::Inputs.upwards() && !Detail::Wifi.upwards() && !Detail::Bluetooth.upwards() && !Detail::Network.upwards());

	}

	#[test]
	fn a_row_opens_one_item_at_a_time_and_the_pressed_one_grows_as_the_open_one_shrinks() {

		let mut s = Swap::at(0);
		assert_eq!((s.open(), s.share(0, 0), s.share(1, 0), s.settled(0)), (0, 1.0, 0.0, true));
		s.go(1, 1_000, true);
		assert_eq!((s.open(), s.share(0, 1_000), s.share(1, 1_000)), (1, 1.0, 0.0), "it starts where it was");
		for At in [1_010u64, 1_060, 1_120, 1_300, 1_900] {
			assert!((s.share(0, At) + s.share(1, At) - 1.0).abs() < 1e-5, "at {At}");
			assert_eq!(s.share(2, At), 0.0, "an item that is not in it stays a button");
		}
		assert!(s.share(1, 1_100) > s.share(1, 1_030));
		let End = (0..3_000u64).find(|I| s.settled(1_000 + I)).unwrap();
		assert_eq!((s.share(1, 1_000 + End), s.share(0, 1_000 + End)), (1.0, 0.0));
		let Same = s;
		s.go(1, 5_000, true);
		assert_eq!(s, Same);
		s.go(0, 5_000, false);
		assert_eq!((s.share(0, 5_000), s.share(1, 5_000), s.settled(5_000)), (1.0, 0.0, true));
		assert_eq!(swap_width(0.0, 240.0), HEAD);
		assert_eq!(swap_width(1.0, 240.0), 240.0);
		assert_eq!(swap_width(0.5, 240.0), (HEAD + 240.0) / 2.0);
		assert!(swap_width(1.05, 240.0) > 240.0 && swap_width(-0.05, 240.0) < HEAD && swap_width(-9.0, 240.0) == 0.0);
		let SoundRoom = CARD_INNER - HEAD - ROW_GAP;
		assert_eq!(open_width(2, SoundRoom), CARD_INNER - 2.0 * (HEAD + ROW_GAP));
		assert_eq!(open_slider(open_width(1, SoundRoom), SoundRoom), SLIDER_W, "one alone keeps the slider it had");
		assert!(open_slider(open_width(2, SoundRoom), SoundRoom) < SLIDER_W);
		assert_eq!(open_slider(open_width(2, CARD_INNER), CARD_INNER), SLIDER_W);
		assert_eq!(open_slider(open_width(3, CARD_INNER), CARD_INNER), SLIDER_W - (HEAD + ROW_GAP));
		assert!(open_slider(open_width(4, CARD_INNER), CARD_INNER) > 150.0);
		assert_eq!(open_slider(open_width(1, 496.0), 496.0), 424.0);
		assert_eq!(open_slider(open_width(1, 608.0), 608.0), 536.0);
		assert_eq!(open_slider(open_width(5, 152.0), 152.0), 0.0);
		assert_eq!(open_width(5, 24.0), 0.0);

	}

	#[test]
	fn the_card_inner_width_tracks_logical_viewport_width_at_each_scale() {

		assert_eq!(card_inner_width(WIDTH), CARD_INNER);
		let Cases = [
			(680.0f32, 1.25f32, 496.0),
			(820.0, 1.25, 608.0),
			(1088.0, 2.0, 496.0),
			(1312.0, 2.0, 608.0),
		];
		for (PhysicalWidth, Scale, Expected) in Cases {
			assert_eq!(card_inner_width(PhysicalWidth / Scale), Expected);
		}
		assert_eq!(card_inner_width(200.0), 152.0);
		assert_eq!(card_inner_width(24.0), 0.0);

	}

	#[test]
	fn the_bottom_rows_buttons_are_full_size_while_they_fit_and_smaller_when_more_are_shown() {

		let Room = WIDTH - 2.0 * PAD;
		for Count in [1usize, 3, 8] {
			assert_eq!(bottom_buttons(Count, Room), (BOTTOM_H, 6.0), "{Count}");
		}
		let (Size, Gap) = bottom_buttons(11, Room);
		assert!(Size < BOTTOM_H && Size >= 24.0, "{Size}");
		assert!(11.0 * Size + 10.0 * Gap <= Room);
		let (CompactSize, CompactGap) = bottom_buttons(11, 176.0);
		assert_eq!((CompactSize, CompactGap), (16.0, 0.0));
		assert!(11.0 * CompactSize + 10.0 * CompactGap <= 176.0);
		assert_eq!(bottom_buttons(0, Room).0, BOTTOM_H);
		let (ManySize, ManyGap) = bottom_buttons(40, Room);
		assert!(ManySize > 0.0 && 40.0 * ManySize + 39.0 * ManyGap <= Room);

	}

	#[test]
	fn the_quick_buttons_are_the_ones_not_hidden_and_say_what_they_are_at() {

		let none = |_: &str| false;
		let State = QuickState { dark: true, awake: false, power: Some(PowerMode::Balanced), saver: false };
		assert_eq!(quick_buttons(&none, &State), Quick::ALL);
		let NoPower = QuickState { power: None, ..State };
		assert!(!quick_buttons(&none, &NoPower).contains(&Quick::Power));
		assert_eq!(quick_buttons(&none, &NoPower).len(), 7);
		let some = |K: &str| K == "quick.cast" || K == "quick.dark";
		assert_eq!(quick_buttons(&some, &State), [Quick::Awake, Quick::Power, Quick::NightLight, Quick::Focus, Quick::Airplane, Quick::Project]);
		assert!(quick_buttons(&|K| K == "quick", &State).is_empty());
		assert!(Quick::Dark.lit(&State) && !Quick::Awake.lit(&State) && !Quick::Power.lit(&State) && !Quick::Cast.lit(&State));
		let Fast = QuickState { power: Some(PowerMode::Performance), awake: true, dark: false, saver: false };
		assert!(Quick::Power.lit(&Fast) && Quick::Awake.lit(&Fast) && !Quick::Dark.lit(&Fast));
		assert_eq!([Quick::Power.icon(&State), Quick::Power.icon(&Fast), Quick::Power.icon(&QuickState { power: Some(PowerMode::Efficiency), ..State })], [L::Gauge, L::Zap, L::Leaf]);
		assert_eq!(Quick::Power.tip(&State, TR), "Güç modu: dengeli");
		assert_eq!(Quick::Power.tip(&Fast, EN), "Power mode: best performance");
		assert_eq!(Quick::Power.tip(&QuickState { power: Some(PowerMode::Efficiency), ..State }, EN), "Power mode: best power efficiency");
		let mut Keys = std::collections::HashSet::new();
		for Q in Quick::ALL {
			assert!(!Q.name(TR).is_empty() && !Q.name(EN).is_empty() && Q.name(TR) != Q.name(EN), "{Q:?}");
			assert!(Q.key().starts_with("quick.") && Keys.insert(Q.key()), "{Q:?}");
			assert_eq!(Q.tip(&NoPower, TR).is_empty(), false);
		}
		assert_eq!(Quick::ALL.iter().filter(|Q| Q.page().is_some()).count(), 4);
		assert_eq!(Quick::NightLight.page(), Some("ms-settings:nightlight"));
		let Held = QuickState { saver: true, ..State };
		assert_eq!((Quick::Power.icon(&Held), Quick::Power.lit(&Held)), (L::Leaf, true));
		assert_eq!(Quick::Power.tip(&Held, EN), "Power mode: energy saver is on");
		assert_eq!(Quick::Power.page_at(&Held), Some("ms-settings:batterysaver"));
		assert_eq!(Quick::Power.page_at(&State), None, "without energy saver a press switches the mode itself");
		for Q in Quick::ALL.into_iter().filter(|Q| *Q != Quick::Power) {
			assert_eq!(Q.page_at(&Held), Q.page(), "{Q:?}");
		}
		for Part in PARTS {
			assert!(!part_name(Part, TR).is_empty() && !part_name(Part, EN).is_empty(), "{Part}");
		}

	}

	#[test]
	fn what_is_hidden_is_kept_once_and_in_order() {

		let List = |V: &[&str]| V.iter().map(|s| s.to_string()).collect::<Vec<_>>();
		assert_eq!(with_hidden(&[], "media", true), List(&["media"]));
		assert_eq!(with_hidden(&List(&["media"]), "wifi", true), List(&["wifi", "media"]));
		assert_eq!(with_hidden(&List(&["wifi", "media"]), "quick.cast", true), List(&["wifi", "media", "quick.cast"]));
		assert_eq!(with_hidden(&List(&["wifi", "media", "quick.cast"]), "quick.dark", true), List(&["wifi", "media", "quick.dark", "quick.cast"]));
		assert_eq!(with_hidden(&List(&["wifi", "media"]), "media", true), List(&["wifi", "media"]), "hidden twice is hidden once");
		assert_eq!(with_hidden(&List(&["wifi", "media"]), "wifi", false), List(&["media"]));
		assert_eq!(with_hidden(&List(&["media"]), "wifi", false), List(&["media"]), "shown again when it was not hidden: nothing");
		assert_eq!(with_hidden(&List(&["gelecek", "media", "media"]), "sound", true), List(&["media", "sound", "gelecek"]), "a name of a later version is kept");

	}

	#[test]
	fn the_line_names_who_uses_the_microphone_and_the_camera() {

		let U = InUse { microphone: vec!["chrome".into(), "Discord".into()], camera: vec!["Zoom".into()] };
		assert_eq!(in_use_text(&U, TR), "Mikrofon: chrome, Discord · Kamera: Zoom");
		assert_eq!(in_use_text(&U, EN), "Microphone: chrome, Discord · Camera: Zoom");
		assert_eq!(in_use_text(&InUse { microphone: Vec::new(), camera: vec!["Zoom".into()] }, TR), "Kamera: Zoom");
		assert_eq!(in_use_text(&InUse::default(), TR), "");

	}

	#[test]
	fn the_brightness_card_is_one_row_for_every_display_and_the_media_card_says_where_the_track_is() {

		let One = Shown { brightness: 1, ..Default::default() };
		assert_eq!(sections(&One), vec![Section::Brightness(1), Section::Bottom]);
		assert_eq!(section_height(&Section::Brightness(1)), BRIGHTNESS_H);
		assert_eq!(section_height(&Section::Brightness(4)), BRIGHTNESS_H, "the displays share one row");
		assert_eq!(height(&Shown { brightness: 3, ..One }), height(&One));
		assert_eq!(sections(&Shown { brightness: 0, ..One }), vec![Section::Bottom]);
		assert_eq!(media_source_line("Chrome", 0, 1), "Chrome");
		assert_eq!(media_source_line("Chrome", 0, 2), "Chrome · 1/2");
		assert_eq!(media_source_line("Spotify", 2, 3), "Spotify · 3/3");
		assert_eq!(media_source_line("Spotify", 9, 3), "Spotify · 3/3", "a place past the end is the last");
		let Now = std::time::Instant::now();
		let T = Timeline { duration_ms: 200_000, position_ms: 65_000, at: Now };
		assert_eq!(media_time(&T, true, Now), "1:05 / 3:20");
		assert_eq!(media_time(&T, true, Now + std::time::Duration::from_secs(5)), "1:10 / 3:20");
		assert_eq!(media_time(&T, false, Now + std::time::Duration::from_secs(5)), "1:05 / 3:20");

	}

	#[test]
	fn a_radios_button_shows_what_was_pressed_until_windows_says_so() {

		assert_eq!(shown_power(Power::Off, None), Power::Off);
		assert_eq!(shown_power(Power::On, None), Power::On);
		assert_eq!(shown_power(Power::Off, Some((true, 300))), Power::On);
		assert_eq!(shown_power(Power::On, Some((false, 300))), Power::Off);
		assert_eq!(shown_power(Power::Off, Some((true, RADIO_PENDING_MS))), Power::Off);
		assert_eq!(shown_power(Power::Disabled, None), Power::Disabled);
		assert_eq!(shown_power(Power::Disabled, Some((true, RADIO_PENDING_MS))), Power::Disabled);
		assert_eq!(shown_power(Power::Disabled, Some((true, 1_500))), Power::On);

	}

	#[test]
	fn the_wifi_tile_says_off_on_or_the_network_it_is_on() {

		assert_eq!(wifi_text(&wifi(Power::Off, &[]), None, TR), TileText { title: "Wi-Fi".into(), subtitle: "Kapalı".into(), active: false });
		assert_eq!(wifi_text(&wifi(Power::Off, &[]), None, EN).subtitle, "Off");
		assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false)]), None, TR), TileText { title: "Wi-Fi".into(), subtitle: "Bağlı değil".into(), active: true });
		assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false)]), None, EN).subtitle, "Not connected");
		assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false), ("Ev", 5, true)]), None, TR).subtitle, "Ev");
		assert_eq!(wifi_text(&wifi(Power::Disabled, &[]), None, EN).subtitle, "Unavailable");
		let OnWifi = net(Link::WiFi { name: "Ev".into(), bars: 4 }, Reach::Internet);
		assert_eq!(wifi_text(&wifi(Power::On, &[]), Some(&OnWifi), TR).subtitle, "Ev");
		assert_eq!(wifi_text(&wifi(Power::On, &[]), Some(&net(Link::Ethernet, Reach::Internet)), TR).subtitle, "Bağlı değil");
		assert_eq!(wifi_icon(&wifi(Power::Off, &[])), L::WifiOff);
		assert_eq!(wifi_icon(&wifi(Power::On, &[("Komşu", 5, false)])), L::Wifi);
		assert_eq!(wifi_icon(&wifi(Power::On, &[("Ev", 2, true)])), L::WifiLow);
		assert_eq!(wifi_icon(&wifi(Power::On, &[("Ev", 5, true)])), L::Wifi);
		assert_eq!([0u8, 1, 3, 5].map(signal_icon), [L::WifiZero, L::WifiLow, L::WifiHigh, L::Wifi]);

	}

	#[test]
	fn the_network_tile_says_what_the_machine_is_connected_through_in_both_languages() {

		let Eth = net(Link::Ethernet, Reach::Internet);
		assert_eq!(network_text(&Eth, TR), TileText { title: "Ethernet".into(), subtitle: "Bağlı".into(), active: true });
		assert_eq!(wired_text(false, Some(&Eth), TR), TileText { title: "Ethernet".into(), subtitle: "Kapalı".into(), active: false });
		assert_eq!(wired_text(true, Some(&Eth), TR).subtitle, "Bağlı");
		assert!(wired_text(true, Some(&Eth), TR).active);
		assert_eq!(wired_text(true, Some(&net(Link::Ethernet, Reach::Local)), TR).subtitle, "İnternet yok");
		assert_eq!(wired_text(true, None, TR).subtitle, "Bağlı değil", "on, with nothing on the cable");
		assert_eq!(network_text(&Eth, EN), TileText { title: "Ethernet".into(), subtitle: "Connected".into(), active: true });
		let none = net(Link::Disconnected, Reach::None);
		assert_eq!(network_text(&none, TR), TileText { title: "Ağ".into(), subtitle: "Bağlı değil".into(), active: false });
		assert_eq!(network_text(&none, EN), TileText { title: "Network".into(), subtitle: "Not connected".into(), active: false });
		let Wifi = net(Link::WiFi { name: "Evim".into(), bars: 5 }, Reach::Internet);
		assert_eq!(network_text(&Wifi, TR), TileText { title: "Evim".into(), subtitle: "Wi-Fi · Güçlü".into(), active: true });
		assert_eq!(network_text(&Wifi, EN).subtitle, "Wi-Fi · Strong");
		let Weak = net(Link::WiFi { name: "Evim".into(), bars: 1 }, Reach::Internet);
		assert_eq!(network_text(&Weak, EN).subtitle, "Wi-Fi · Weak");
		assert_eq!(network_text(&net(Link::WiFi { name: "Evim".into(), bars: 3 }, Reach::Internet), TR).subtitle, "Wi-Fi · Orta");
		let Local = net(Link::WiFi { name: "Evim".into(), bars: 5 }, Reach::Local);
		assert_eq!(network_text(&Local, TR).subtitle, "Wi-Fi · İnternet yok");
		assert_eq!(network_text(&Local, EN).subtitle, "Wi-Fi · No internet");
		assert_eq!(network_text(&net(Link::WiFi { name: "  ".into(), bars: 2 }, Reach::Internet), TR).title, "Wi-Fi");
		assert_eq!(network_text(&net(Link::Ethernet, Reach::Local), EN).subtitle, "No internet");
		assert_eq!(network_text(&net(Link::Cellular, Reach::Internet), EN).title, "Mobile data");
		assert_eq!(network_text(&net(Link::Other, Reach::Internet), TR).subtitle, "Bağlı");
		let Train = net(Link::WiFi { name: "Train".into(), bars: 4 }, Reach::SignIn);
		assert_eq!(network_text(&Train, TR).subtitle, "Wi-Fi · Eylem gerekiyor");
		assert_eq!(network_text(&Train, EN).subtitle, "Wi-Fi · Action needed");
		assert_eq!(wired_text(true, Some(&net(Link::Ethernet, Reach::SignIn)), EN).subtitle, "Action needed");

	}

	#[test]
	fn the_bluetooth_tile_says_off_on_or_who_is_connected() {

		assert_eq!(bluetooth_text(&bt(Power::Off, &[]), TR), TileText { title: "Bluetooth".into(), subtitle: "Kapalı".into(), active: false });
		assert_eq!(bluetooth_text(&bt(Power::Off, &[]), EN).subtitle, "Off");
		assert_eq!(bluetooth_text(&bt(Power::On, &[]), TR), TileText { title: "Bluetooth".into(), subtitle: "Açık".into(), active: true });
		assert_eq!(bluetooth_text(&bt(Power::On, &[]), EN).subtitle, "On");
		assert_eq!(bluetooth_text(&bt(Power::On, &["Kulaklık"]), TR).subtitle, "Kulaklık");
		assert_eq!(bluetooth_text(&bt(Power::On, &["Kulaklık", "Fare", "Klavye"]), EN).subtitle, "Kulaklık +2");
		assert_eq!(bluetooth_text(&bt(Power::Disabled, &[]), TR).subtitle, "Kullanılamıyor");
		assert_eq!(bluetooth_text(&bt(Power::Disabled, &[]), EN).subtitle, "Unavailable");
		assert!(!bluetooth_text(&bt(Power::Disabled, &[]), TR).active);
		assert_eq!(bluetooth_text(&bt(Power::Off, &["Kulaklık"]), TR).subtitle, "Kapalı");

	}

	#[test]
	fn the_battery_blocks_fill_stays_inside_its_rounded_corners() {

		let (W, H, R) = (32.0f32, 16.0f32, 5.0f32);
		let Inside = |X: f32, Y: f32| {
			let (Cx, Cy) = (X.clamp(R, W - R), Y.clamp(R, H - R));
			(X - Cx).powi(2) + (Y - Cy).powi(2) <= R * R + 0.01
		};
		for FillW in [0.5, 2.9, 3.5, 5.0, 12.0, 31.0, 32.0] {
			let Pts = battery_fill_outline(W, H, R, FillW);
			assert!(Pts.len() >= 3, "{FillW}: a shape");
			for &(X, Y) in &Pts {
				assert!(Inside(X, Y), "{FillW}: ({X}, {Y}) is outside the block");
				assert!(X <= FillW + 0.001, "{FillW}: ({X}, {Y}) is past the level");
			}
		}
		let Sliver = battery_fill_outline(W, H, R, 32.0 * 0.09);
		let Top = Sliver.iter().map(|P| P.1).fold(f32::MAX, f32::min);
		assert!(Top > 0.5, "the sliver starts below the block's top ({Top})");
		assert!(battery_fill_outline(W, H, R, 0.0).is_empty());

	}

	#[test]
	fn the_battery_block_fills_to_the_level_and_says_the_state_before_the_number() {

		let Full = battery_block(&bat(Some(80), false, true, false));
		assert_eq!(Full, BatteryBlock { fill: 0.8, number: "80".into(), glyph: None, tone: BatteryTone::Plain });
		let Charging = battery_block(&bat(Some(45), true, true, false));
		assert_eq!((Charging.glyph, Charging.tone), (Some(L::Zap), BatteryTone::Charging));
		let Low = battery_block(&bat(Some(12), false, false, false));
		assert_eq!((Low.glyph, Low.tone, Low.number.as_str()), (Some(L::TriangleAlert), BatteryTone::Critical, "12"));
		assert_eq!(battery_block(&bat(Some(30), false, false, true)).glyph, Some(L::Leaf));
		assert_eq!(battery_block(&bat(Some(9), false, false, true)).glyph, Some(L::TriangleAlert));
		assert_eq!(battery_block(&bat(Some(20), false, false, true)).glyph, Some(L::Leaf));
		assert_eq!(battery_block(&bat(Some(11), true, true, false)).glyph, Some(L::Zap));
		let Unknown = battery_block(&bat(None, false, true, false));
		assert_eq!((Unknown.fill, Unknown.number.as_str()), (0.0, ""));

	}

	#[test]
	fn the_battery_tile_says_the_percent_and_what_it_is_doing_in_the_languages_own_order() {

		assert_eq!(battery_text(&bat(Some(63), false, false, false), TR), TileText { title: "Pil".into(), subtitle: "%63".into(), active: false });
		assert_eq!(battery_text(&bat(Some(63), false, false, false), EN), TileText { title: "Battery".into(), subtitle: "63%".into(), active: false });
		assert_eq!(battery_text(&bat(Some(80), true, true, false), TR).subtitle, "%80 · Şarj oluyor");
		assert_eq!(battery_text(&bat(Some(80), true, true, false), EN).subtitle, "80% · Charging");
		assert!(battery_text(&bat(Some(80), true, true, false), TR).active);
		assert_eq!(battery_text(&bat(Some(100), false, true, false), EN).subtitle, "100% · Plugged in");
		assert_eq!(battery_text(&bat(Some(18), false, false, true), TR).subtitle, "%18 · Pil tasarrufu");
		assert_eq!(battery_text(&bat(Some(18), false, false, true), EN).subtitle, "18% · Battery saver");
		assert_eq!(battery_text(&bat(None, false, true, false), TR).subtitle, "Prize takılı");
		assert_eq!(battery_text(&bat(None, false, false, false), TR).subtitle, "");

	}

	#[test]
	fn the_sound_card_and_the_media_card_have_their_lines() {

		let s = AudioSnapshot { available: true, volume: 0.5, device: "Hoparlör".into(), ..Default::default() };
		assert_eq!(sound_device_text(&s, TR), "Hoparlör");
		assert_eq!(sound_device_text(&AudioSnapshot { available: true, ..Default::default() }, TR), "Ses aygıtı");
		assert_eq!(sound_device_text(&AudioSnapshot { available: true, ..Default::default() }, EN), "Sound device");
		let M = MediaSession { app: "Spotify".into(), title: "Şarkı".into(), artist: "Sanatçı".into(), playing: true, can_previous: true, can_next: true, can_toggle: true, can_seek: true, artwork: None };
		assert_eq!(media_lines(&M, TR), ("Spotify".into(), "Şarkı".into(), "Sanatçı".into()));
		let Untitled = MediaSession { title: " ".into(), artist: "x".into(), ..M.clone() };
		assert_eq!(media_lines(&Untitled, TR), ("Spotify".into(), "Spotify".into(), String::new()));
		let Nameless = MediaSession { app: String::new(), title: String::new(), ..M };
		assert_eq!(media_lines(&Nameless, TR).1, "Şimdi çalıyor");
		assert_eq!(media_lines(&Nameless, EN).1, "Now playing");

	}

	#[test]
	fn every_symbol_follows_its_state() {

		assert_eq!(network_icon(NetworkGlyph::Off), L::WifiOff);
		assert_eq!(network_icon(NetworkGlyph::Ethernet), L::EthernetPort);
		assert_eq!(network_icon(NetworkGlyph::NoInternet), L::GlobeOff, "issue 1325: Windows' globe for no internet");
		let Steps: Vec<L> = (0..=3).map(|s| network_icon(NetworkGlyph::WiFi(s))).collect();
		assert_eq!(Steps, vec![L::WifiZero, L::WifiLow, L::WifiHigh, L::Wifi]);
		assert_eq!(volume_icon(VolumeGlyph::Muted), L::VolumeX);
		assert_eq!(volume_icon(VolumeGlyph::Unavailable), L::VolumeOff);
		let Levels = [VolumeGlyph::Silent, VolumeGlyph::Low, VolumeGlyph::High].map(volume_icon);
		assert_eq!(Levels, [L::Volume, L::Volume1, L::Volume2]);
		assert_eq!(bluetooth_icon(&bt(Power::Off, &[])), L::BluetoothOff);
		assert_eq!(bluetooth_icon(&bt(Power::Disabled, &[])), L::BluetoothOff);
		assert_eq!(bluetooth_icon(&bt(Power::On, &[])), L::Bluetooth);
		assert_eq!(bluetooth_icon(&bt(Power::On, &["x"])), L::BluetoothConnected);
		assert_eq!(battery_icon(&bat(Some(5), false, false, false)), L::BatteryWarning);
		assert_eq!(battery_icon(&bat(Some(30), false, false, false)), L::BatteryLow);
		assert_eq!(battery_icon(&bat(Some(50), false, false, false)), L::BatteryMedium);
		assert_eq!(battery_icon(&bat(Some(95), false, false, false)), L::BatteryFull);
		assert_eq!(battery_icon(&bat(Some(5), true, true, false)), L::BatteryCharging, "charging wins over low");
		assert_eq!(battery_icon(&bat(None, false, false, false)), L::Battery);

	}

	#[test]
	fn the_speaker_flips_the_state_the_previous_click_asked_for_until_windows_has_answered() {

		assert!(mute_target(false, None));
		assert!(!mute_target(true, None));
		assert!(!mute_target(false, Some((true, 80))));
		assert!(mute_target(false, Some((false, 150))));
		assert!(mute_target(false, Some((true, MUTE_PENDING_MS))));
		assert!(!mute_target(true, Some((false, MUTE_PENDING_MS + 500))));

	}

	#[test]
	fn the_arrow_keys_move_a_slider_by_one_step_and_shift_or_the_page_keys_by_ten() {

		let Close = |Got: Option<f32>, Want: f32| Got.is_some_and(|G| (G - Want).abs() < 1e-5);
		let Parts = slider_parts(51);
		assert_eq!(Parts, 50);
		let One = 1.0 / 50.0;
		assert!(Close(slider_key(0.5, "right", false, Parts), 0.5 + One));
		assert!(Close(slider_key(0.5, "up", false, Parts), 0.5 + One));
		assert!(Close(slider_key(0.5, "left", false, Parts), 0.5 - One));
		assert!(Close(slider_key(0.5, "down", false, Parts), 0.5 - One));
		let Ten = 10.0 / 50.0;
		assert!(Close(slider_key(0.5, "right", true, Parts), 0.5 + Ten));
		assert!(Close(slider_key(0.5, "pagedown", false, Parts), 0.5 - Ten));
		assert!(Close(slider_key(0.5, "pageup", false, Parts), 0.5 + Ten));
		assert!(Close(slider_key(0.5, "home", false, Parts), 0.0));
		assert!(Close(slider_key(0.5, "end", false, Parts), 1.0));
		assert!(Close(slider_key(1.0, "right", false, Parts), 1.0));
		assert!(Close(slider_key(0.0, "left", true, Parts), 0.0));
		assert_eq!(slider_key(0.5, "tab", false, Parts), None);
		assert_eq!(slider_key(0.5, "a", false, Parts), None);
		assert_eq!(slider_parts(0), 100);
		assert_eq!(slider_parts(1), 100);
		assert_eq!(slider_parts(1000), 100);
		assert!(Close(slider_key(0.3, "right", false, slider_parts(11)), 0.4));

	}

	#[test]
	fn the_pointer_maps_to_the_slider_the_way_the_thumb_is_placed() {

		let Half = crate::liquid::SL_REST_W / 2.0;
		for (Left, Width) in [(100.0, 240.0), (940.0, 424.0)] {
			assert_eq!(slider_fraction_at(Left + Half, Left, Width), 0.0);
			assert_eq!(slider_fraction_at(Left + Width - Half, Left, Width), 1.0);
			assert_eq!(slider_fraction_at(Left - 50.0, Left, Width), 0.0, "left of the box");
			assert_eq!(slider_fraction_at(Left + Width + 50.0, Left, Width), 1.0, "right of the box");
			for Frac in [0.0f32, 0.25, 0.5, 0.99, 1.0] {
				let Centre = Left + crate::liquid::slider_layout(Width, Frac).centre(false);
				assert!((slider_fraction_at(Centre, Left, Width) - Frac).abs() < 1e-4, "{Frac}");
			}
		}
		assert!(slider_fraction_at(5.0, 0.0, 0.0).is_finite());

	}

	#[test]
	fn volume_chime_plays_at_once_past_cooldown_and_defers_rapid_steps() {

		assert_eq!(volume_chime_delay(None), None);
		assert_eq!(volume_chime_delay(Some(0)), Some(VOLUME_CHIME_COOLDOWN_MS));
		assert_eq!(volume_chime_delay(Some(50)), Some(VOLUME_CHIME_COOLDOWN_MS - 50));
		assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS - 1)), Some(1));
		assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS)), None);
		assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS + 500)), None);

	}

	#[test]
	fn every_turkish_text_the_model_uses_has_an_english_pair() {

		for link in [Link::Disconnected, Link::Ethernet, Link::WiFi { name: "a".into(), bars: 4 }, Link::Cellular, Link::Other] {
			for Reach in [Reach::None, Reach::Local, Reach::SignIn, Reach::Internet] {
				let _ = network_text(&net(link.clone(), Reach), EN);
				let _ = network_rows(&net(link.clone(), Reach), EN);
			}
		}
		for P in [Power::Off, Power::On, Power::Disabled] {
			let _ = bluetooth_text(&bt(P, &[]), EN);
		}
		for (C, A, s) in [(false, false, false), (true, true, false), (false, true, false), (false, false, true)] {
			let _ = battery_text(&bat(Some(40), C, A, s), EN);
		}
		for Bars in 0..=5 {
			let _ = signal_word(Bars, EN);
		}
		let _ = sound_device_text(&AudioSnapshot::default(), EN);
		let _ = media_lines(&MediaSession { app: String::new(), title: String::new(), artist: String::new(), playing: false, can_previous: false, can_next: false, can_toggle: false, can_seek: false, artwork: None }, EN);

	}
}

#[cfg(test)]
mod mixer_tests {
	use super::{Detail, detail_rows, mixer_rows, mixer_set, mixer_slot};

	#[test]
	fn the_mixer_is_a_detail_of_its_own_above_the_sound_card() {

		assert!(Detail::Mixer.upwards());
		assert_eq!(detail_rows(Detail::Mixer, None, None, None, None, None), 0, "its rows are counted by the panel, which holds the programs");
		assert_eq!(mixer_rows(&[]), 2, "no device read yet: a line that says so, and the way to Windows' page");
		assert_eq!(mixer_rows(&[0]), 3, "a device nothing plays on: its name and its own slider");
		assert_eq!(mixer_rows(&[5]), 8);
		assert_eq!(mixer_rows(&[2, 0, 1]), 4 + 2 + 3 + 1, "the heads of the sections are rows too, so the panel scrolls in time");

	}

	#[test]
	fn a_mixer_slider_is_a_device_s_own_or_one_of_its_programs() {

		let Apps = [2, 0, 1];
		let All: Vec<_> = (0..7).map(|s| mixer_slot(&Apps, s)).collect();
		assert_eq!(All, [Some((0, None)), Some((0, Some(0))), Some((0, Some(1))), Some((1, None)), Some((2, None)), Some((2, Some(0))), None]);
		assert_eq!(mixer_slot(&[], 0), None);
		assert_eq!(mixer_slot(&[0], 1), None);

	}

	#[test]
	fn a_level_set_in_the_mixer_stays_when_the_next_slider_is_moved() {

		let mut Set = Vec::new();
		mixer_set(&mut Set, "first", 0.4);
		mixer_set(&mut Set, "second", 0.7);
		mixer_set(&mut Set, "second", 0.6);
		assert_eq!(Set, [("first", 0.4), ("second", 0.6)]);

	}
}

#[cfg(test)]
mod battery_tone_tests {
	use super::{BatteryTone, battery_tone};
	use fw_win::sysstatus::power::BatterySnapshot;

	fn b(Percent: u8, Charging: bool, OnAc: bool) -> BatterySnapshot {
		BatterySnapshot { present: true, percent: Some(Percent), charging: Charging, on_ac: OnAc, ..Default::default() }
	}

	#[test]
	fn the_battery_turns_orange_then_red_only_on_the_battery() {

		assert_eq!(battery_tone(&b(80, false, false)), BatteryTone::Plain);
		assert_eq!(battery_tone(&b(25, false, false)), BatteryTone::Low);
		assert_eq!(battery_tone(&b(15, false, false)), BatteryTone::Critical);
		assert_eq!(battery_tone(&b(10, true, true)), BatteryTone::Charging, "charging wins over low");
		assert_eq!(battery_tone(&b(10, false, true)), BatteryTone::Plain, "plugged in but not charging: not a warning");
		assert_eq!(battery_tone(&BatterySnapshot { present: true, ..Default::default() }), BatteryTone::Plain, "no reading");

	}
}
