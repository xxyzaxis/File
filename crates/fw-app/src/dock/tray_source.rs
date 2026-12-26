use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use fw_win::dock::layout::Rect;
use fw_win::dock::tray_order::StableId;
use fw_win::dock::tray_strip::ClickKind;

pub type IconKey = u64;

#[derive(Clone, PartialEq, Eq)]
pub struct Bitmap {
	pub width: u32,
	pub height: u32,
	pub rgba: Vec<u8>,
}

impl fmt::Debug for Bitmap {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(F, "Bitmap({}x{})", self.width, self.height)
	}
}

impl Bitmap {
	pub fn is_whole(&self) -> bool {
		self.width > 0 && self.height > 0 && self.rgba.len() == self.width as usize * self.height as usize * 4
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
	pub key: IconKey,
	pub id: StableId,
	pub tip: String,
	pub picture: Option<Arc<Bitmap>>,
	pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraySnapshot {
	pub generation: u64,
	pub icons: Vec<TrayIcon>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayClick {
	pub kind: ClickKind,
	pub id: StableId,
	pub at: (i32, i32),
}

pub struct Subscription(Option<Box<dyn FnOnce() + Send>>);

impl Subscription {
	pub fn new(OnDrop: impl FnOnce() + Send + 'static) -> Subscription {
		Subscription(Some(Box::new(OnDrop)))
	}
}

impl Drop for Subscription {
	fn drop(&mut self) {
		if let Some(F) = self.0.take() {
			F();
		}
	}
}

impl fmt::Debug for Subscription {
	fn fmt(&self, F: &mut fmt::Formatter<'_>) -> fmt::Result {
		F.write_str("Subscription")
	}
}

pub fn available() -> bool {
	true
}

pub fn snapshot() -> Option<TraySnapshot> {
	if fake::on() { Some(fake::snapshot()) } else { super::tray_feed::snapshot() }
}

pub fn subscribe(OnChange: impl Fn() + Send + Sync + 'static) -> Option<Subscription> {
	if fake::on() { Some(fake::subscribe(Arc::new(OnChange))) } else { Some(super::tray_feed::subscribe(Arc::new(OnChange))) }
}

pub fn deliver_click(Key: IconKey, Click: TrayClick) -> bool {
	if fake::on() { fake::click(Key, Click) } else { super::tray_feed::deliver_click(Key, Click) }
}

pub fn has_host() -> bool {
	!fake::on() && super::tray_feed::has_host()
}

pub fn click_program(Path: &std::path::Path, Kind: ClickKind, At: (i32, i32)) -> bool {
	if fake::on() { false } else { super::tray_feed::click_program(Path, Kind, At) }
}

pub fn report_icon_rects(Rects: &[(IconKey, Rect)]) {
	if fake::on() {
		fake::rects(Rects.len());
	} else {
		super::tray_feed::report_icon_rects(Rects);
	}
}

pub fn report_fallback_rect(rect: Option<Rect>) {
	if !fake::on() {
		super::tray_feed::report_fallback_rect(rect);
	}
}

pub fn fake_focus_after_ms() -> Option<u64> {

	if !fake::on() {
		return None;
	}
	std::env::var("FOLDWICK_TRAY_FAKE_FOCUS_MS").ok().and_then(|V| V.trim().parse().ok())

}

mod fake {
	use super::*;

	pub fn on() -> bool {

		static ON: OnceLock<bool> = OnceLock::new();
		*ON.get_or_init(|| std::env::var("FOLDWICK_TRAY_FAKE").is_ok_and(|V| V.trim() == "1"))

	}

	pub fn square(Rgb: [u8; 3]) -> Bitmap {

		let mut Rgba = Vec::with_capacity((16i32 * 16i32 * 4) as usize);
		for Y in 0..16i32 {
			for X in 0..16i32 {
				let (Dx, Dy) = (X.min(16i32 - 1 - X), Y.min(16i32 - 1 - Y));
				let Inside = Dx + Dy >= 3 && X >= 1 && Y >= 1 && X < 16i32 - 1 && Y < 16i32 - 1;
				let Lift = if Y < 16i32 / 2 { 36u8 } else { 0 };
				let c = |V: u8| V.saturating_add(Lift);
				if Inside {
					Rgba.extend_from_slice(&[c(Rgb[0]), c(Rgb[1]), c(Rgb[2]), 255]);
				} else {
					Rgba.extend_from_slice(&[0, 0, 0, 0]);
				}
			}
		}
		Bitmap { width: 16i32 as u32, height: 16i32 as u32, rgba: Rgba }

	}

	pub struct FakeIcon {
		pub key: IconKey,
		pub id: StableId,
		pub tip: &'static str,
		pub rgb: [u8; 3],
	}

	pub fn icons() -> Vec<FakeIcon> {

		let Guid = |n: u8| StableId::from_guid(&format!("{{fa4e0000-0000-4000-8000-0000000000{n:02x}}}")).expect("a valid guid");
		vec![
			FakeIcon { key: 101, id: Guid(1), tip: "Posta", rgb: [0x2b, 0x7c, 0xd6] },
			FakeIcon { key: 102, id: StableId::from_program("C:\\Fake\\Bulut.exe", 1), tip: "Bulut eşitleme: güncel", rgb: [0x2f, 0x9e, 0x5b] },
			FakeIcon { key: 103, id: StableId::from_program("C:\\Fake\\Ses.exe", 2), tip: "Ses karıştırıcı", rgb: [0xe0, 0x8a, 0x1e] },
			FakeIcon { key: 104, id: Guid(4), tip: "VPN: bağlı (Frankfurt)\nGönderilen: 1,2 MB", rgb: [0xc8, 0x3c, 0x3c] },
			FakeIcon { key: 105, id: StableId::from_program("C:\\Fake\\Guncelle.exe", 7), tip: "Güncelleme var", rgb: [0x8a, 0x4f, 0xc9] },
			FakeIcon { key: 106, id: Guid(6), tip: "", rgb: [0x1c, 0x9c, 0xa8] },
		]

	}

	#[derive(Default)]
	pub struct Model {
		pub messages: u32,
		pub generation: u64,
		pub clicks: u64,
	}

	impl Model {
		pub fn snapshot(&self) -> TraySnapshot {

			let icons = icons()
				.into_iter()
				.map(|F| {
					let Mail = F.key == 101;
					let Tip = if Mail { format!("Posta - {} yeni ileti", 3 + self.messages) } else { F.tip.to_string() };
					let Rgb = if Mail { F.rgb.map(|c| c.saturating_add((self.messages * 24).min(120) as u8)) } else { F.rgb };
					let Generation = if Mail { 1 + u64::from(self.messages) } else { 1 };
					TrayIcon { key: F.key, id: F.id, tip: Tip, picture: Some(Arc::new(square(Rgb))), generation: Generation }
				})
				.collect();
			TraySnapshot { generation: self.generation + 1, icons }

		}

		pub fn click(&mut self, Key: IconKey, click: TrayClick) -> bool {

			if !icons().iter().any(|F| F.key == Key && F.id == click.id) {
				return false;
			}
			self.clicks += 1;
			if Key == 101 && matches!(click.kind, ClickKind::Left | ClickKind::KeySelect) {
				self.messages += 1;
				self.generation += 1;
				return true;
			}
			false

		}
	}

	type Callback = Arc<dyn Fn() + Send + Sync>;

	#[derive(Default)]
	struct Shared {
		model: Model,
		subs: Vec<(u64, Callback)>,
		next: u64,
		rects: usize,
	}

	static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

	fn with<R>(F: impl FnOnce(&mut Shared) -> R) -> R {

		let mut G = SHARED.lock().unwrap_or_else(|P| P.into_inner());
		F(G.get_or_insert_with(Shared::default))

	}

	pub fn snapshot() -> TraySnapshot {
		with(|S| S.model.snapshot())
	}

	pub fn subscribe(Cb: Callback) -> Subscription {

		let Id = with(|S| {
			S.next += 1;
			let Id = S.next;
			S.subs.push((Id, Cb));
			Id
		});
		Subscription(Some(Box::new(move || with(|S| S.subs.retain(|(I, _)| *I != Id)))))

	}

	pub fn click(Key: IconKey, click: TrayClick) -> bool {

		if matches!(click.kind, ClickKind::HoverIn | ClickKind::HoverMove | ClickKind::HoverOut) {
			return icons().iter().any(|F| F.key == Key && F.id == click.id);
		}
		let (Known, Changed, Callbacks, n) = with(|S| {
			let Known = icons().iter().any(|F| F.key == Key && F.id == click.id);
			let Changed = S.model.click(Key, click.clone());
			let Cbs: Vec<Callback> = if Changed { S.subs.iter().map(|(_, c)| c.clone()).collect() } else { Vec::new() };
			(Known, Changed, Cbs, S.model.clicks)
		});
		log::info!("tray fake: click #{n} {:?} on icon {Key} at {:?}{}", click.kind, click.at, if Changed { " (its picture and tip changed)" } else { "" });
		for c in Callbacks {
			c();
		}
		Known

	}

	pub fn rects(n: usize) {

		let Changed = with(|S| std::mem::replace(&mut S.rects, n) != n);
		if Changed {
			log::debug!("tray fake: {n} icon rectangles reported");
		}

	}
}

#[cfg(test)]
pub fn test_snapshot(Messages: u32) -> TraySnapshot {
	fake::Model { messages: Messages, ..Default::default() }.snapshot()
}

#[cfg(test)]
mod tests {
	use super::fake::{Model, icons, square};
	use super::*;

	#[test]
	fn six_icons_with_distinct_keys_and_identities() {

		let List = icons();
		assert_eq!(List.len(), 6);
		let mut Keys: Vec<_> = List.iter().map(|F| F.key).collect();
		Keys.sort();
		Keys.dedup();
		assert_eq!(Keys.len(), 6);
		let mut Ids: Vec<_> = List.iter().map(|F| F.id.clone()).collect();
		Ids.sort();
		Ids.dedup();
		assert_eq!(Ids.len(), 6, "no two icons share an identity");
		assert_eq!(List.iter().filter(|F| F.id.as_str().starts_with("guid:")).count(), 3);
		assert_eq!(List.iter().filter(|F| F.id.as_str().starts_with("exe:")).count(), 3);
		assert_eq!(List.iter().filter(|F| F.tip.is_empty()).count(), 1, "one icon without a tip");
		assert_eq!(List.iter().filter(|F| F.tip.contains('\n')).count(), 1, "one tip of two lines");

	}

	#[test]
	fn a_square_is_a_whole_sixteen_pixel_picture_with_cut_corners() {

		let B = square([200, 100, 50]);
		assert!(B.is_whole());
		assert_eq!((B.width, B.height), (16, 16));
		let Alpha = |X: usize, Y: usize| B.rgba[(Y * 16 + X) * 4 + 3];
		assert_eq!(Alpha(0, 0), 0, "the corner is cut");
		assert_eq!(Alpha(8, 8), 255);
		assert_eq!(Alpha(15, 15), 0);
		assert!(B.rgba[(2 * 16 + 8) * 4] > B.rgba[(12 * 16 + 8) * 4]);

	}

	#[test]
	fn a_bitmap_with_the_wrong_number_of_bytes_is_not_whole() {

		assert!(!Bitmap { width: 2, height: 2, rgba: vec![0; 15] }.is_whole());
		assert!(!Bitmap { width: 0, height: 2, rgba: vec![] }.is_whole());
		assert!(Bitmap { width: 2, height: 2, rgba: vec![0; 16] }.is_whole());

	}

	#[test]
	fn a_left_click_on_the_mail_icon_counts_a_message_and_changes_what_the_strip_would_convert() {

		let mut M = Model::default();
		let Before = M.snapshot();
		let click = |Kind| TrayClick { kind: Kind, at: (1, 2), id: icons()[0].id.clone() };
		assert!(M.click(101, click(ClickKind::Left)));
		let After = M.snapshot();
		assert_ne!(Before.generation, After.generation);
		let (A, B) = (&Before.icons[0], &After.icons[0]);
		assert_ne!(A.generation, B.generation, "the icon's generation moves with its picture and tip");
		assert_ne!(A.tip, B.tip);
		assert_ne!(A.picture, B.picture);
		assert_eq!(A.id, B.id, "the identity does not follow the tip");
		for (X, Y) in Before.icons.iter().zip(&After.icons).skip(1) {
			assert_eq!(X, Y);
		}
		assert!(!M.click(101, click(ClickKind::Right)));
		assert!(!M.click(102, click(ClickKind::Left)), "the identity is the mail icon's, the key is the cloud icon's");
		assert!(!M.click(999, click(ClickKind::Left)));
		assert!(M.click(101, click(ClickKind::KeySelect)), "Enter on it counts as a left click");

	}

	#[test]
	fn a_click_for_a_key_that_now_belongs_to_another_icon_is_refused() {

		let mut M = Model::default();
		let List = icons();
		let Stale = TrayClick { kind: ClickKind::Left, at: (0, 0), id: List[1].id.clone() };
		assert!(!M.click(101, Stale));
		assert_eq!(M.clicks, 0, "nothing was delivered");
		assert!(M.click(101, TrayClick { kind: ClickKind::Left, at: (0, 0), id: List[0].id.clone() }));
		assert_eq!(M.clicks, 1);

	}

	#[test]
	fn a_subscription_is_called_until_it_is_dropped() {

		use std::sync::atomic::{AtomicUsize, Ordering};
		let n = Arc::new(AtomicUsize::new(0));
		let N2 = n.clone();
		let Sub = fake::subscribe(Arc::new(move || {
			N2.fetch_add(1, Ordering::SeqCst);
		}));
		let Mail = || TrayClick { kind: ClickKind::Left, at: (0, 0), id: icons()[0].id.clone() };
		assert!(fake::click(101, Mail()));
		assert_eq!(n.load(Ordering::SeqCst), 1);
		drop(Sub);
		assert!(fake::click(101, Mail()));
		assert_eq!(n.load(Ordering::SeqCst), 1, "no call after the subscription is gone");

	}

	#[test]
	fn without_the_switch_and_with_no_host_there_are_no_icons() {
		if std::env::var_os("FOLDWICK_TRAY_FAKE").is_none() {
			assert!(available(), "the strip is made, and follows the host when it comes");
			assert!(snapshot().is_none(), "no host: the island is what it was");
			assert!(subscribe(|| {}).is_some(), "a subscription works while the host is off");
			assert!(!deliver_click(1, TrayClick { kind: ClickKind::Left, at: (0, 0), id: StableId::from_program("x", 1) }));
			assert_eq!(fake_focus_after_ms(), None);
		}
	}
}
