use super::layout::fit_picture;
use crate::dock::layout::Rect;

pub trait ThumbApi {
	fn register(&mut self, Dest: isize, Source: isize) -> anyhow::Result<isize>;
	fn source_size(&mut self, Thumb: isize) -> Option<(i32, i32)>;
	fn place(&mut self, Thumb: isize, rect: Rect) -> anyhow::Result<()>;
	fn unregister(&mut self, Thumb: isize);
	fn window_size(&mut self, _source: isize) -> Option<(i32, i32)> {
		None
	}
}

pub fn usable_size(Size: Option<(i32, i32)>, Minimized: bool) -> Option<(i32, i32)> {

	let (W, H) = Size?;
	if W <= 0 || H <= 0 || (Minimized && (W < MIN_SOURCE || H < MIN_SOURCE)) {
		return None;
	}
	Some((W, H))

}

pub fn probe_size<A: ThumbApi>(Api: &mut A, Dest: isize, Source: isize, Minimized: bool) -> Option<(i32, i32)> {

	if Source == 0 {
		return None;
	}
	let ViaDwm = Api.register(Dest, Source).ok().and_then(|T| {
		let Size = Api.source_size(T);
		Api.unregister(T);
		Size
	});
	usable_size(ViaDwm.or_else(|| if Minimized { None } else { Api.window_size(Source) }), Minimized)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
	Live(Rect),
	Icon,
}

pub struct ThumbSet<A: ThumbApi> {
	api: A,
	dest: isize,
	origin: (i32, i32),
	registered: Vec<isize>,
}

pub const MIN_SOURCE: i32 = 64;

impl<A: ThumbApi> ThumbSet<A> {
	pub fn new(Api: A, Dest: isize) -> ThumbSet<A> {
		ThumbSet { api: Api, dest: Dest, origin: (0, 0), registered: Vec::new() }
	}

	pub fn with_origin(mut self, Origin: (i32, i32)) -> ThumbSet<A> {

		self.origin = Origin;
		self

	}

	pub fn show(&mut self, Cards: &[(isize, bool, Rect)]) -> Vec<Picture> {
		Cards
			.iter()
			.map(|&(Source, Minimized, Boxr)| {
				if Source == 0 {
					return Picture::Icon;
				}
				let Thumb = match self.api.register(self.dest, Source) {
					Ok(T) => T,
					Err(E) => {
						log::debug!("switcher: no picture of {Source:#x}: {E:#}");
						return Picture::Icon;
					}
				};
				let Size = self.api.source_size(Thumb).unwrap_or((0, 0));
				if Minimized && (Size.0 < MIN_SOURCE || Size.1 < MIN_SOURCE) {
					self.api.unregister(Thumb);
					return Picture::Icon;
				}
				self.registered.push(Thumb);
				let At = fit_picture(Size, Boxr);
				let Sent = Rect::new(At.left + self.origin.0, At.top + self.origin.1, At.right + self.origin.0, At.bottom + self.origin.1);
				match self.api.place(Thumb, Sent) {
					Ok(()) => Picture::Live(At),
					Err(E) => {
						log::debug!("switcher: cannot place the picture of {Source:#x}: {E:#}");
						Picture::Icon
					}
				}
			})
			.collect()
	}

	pub fn count(&self) -> usize {
		self.registered.len()
	}

	pub fn clear(&mut self) {
		for T in self.registered.drain(..) {
			self.api.unregister(T);
		}
	}
}

impl<A: ThumbApi> Drop for ThumbSet<A> {
	fn drop(&mut self) {
		self.clear();
	}
}

pub struct Dwm;

impl ThumbApi for Dwm {
	fn register(&mut self, Dest: isize, Source: isize) -> anyhow::Result<isize> {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::Graphics::Dwm::DwmRegisterThumbnail;
		Ok(unsafe { DwmRegisterThumbnail(HWND(Dest as *mut _), HWND(Source as *mut _))? })

	}

	fn source_size(&mut self, Thumb: isize) -> Option<(i32, i32)> {

		use windows::Win32::Graphics::Dwm::DwmQueryThumbnailSourceSize;
		unsafe { DwmQueryThumbnailSourceSize(Thumb) }.ok().map(|S| (S.cx, S.cy))

	}

	fn place(&mut self, Thumb: isize, R: Rect) -> anyhow::Result<()> {

		use windows::Win32::Foundation::RECT;
		use windows::Win32::Graphics::Dwm::{DWM_THUMBNAIL_PROPERTIES, DwmUpdateThumbnailProperties};
		let Props = DWM_THUMBNAIL_PROPERTIES {
			dwFlags: 0x1 | 0x4 | 0x8,
			rcDestination: RECT { left: R.left, top: R.top, right: R.right, bottom: R.bottom },
			opacity: 255,
			fVisible: true.into(),
			..Default::default()
		};
		unsafe { DwmUpdateThumbnailProperties(Thumb, &Props)? };
		Ok(())

	}

	fn unregister(&mut self, Thumb: isize) {

		use windows::Win32::Graphics::Dwm::DwmUnregisterThumbnail;
		unsafe {
			let _ = DwmUnregisterThumbnail(Thumb);
		}

	}

	fn window_size(&mut self, Source: isize) -> Option<(i32, i32)> {

		use windows::Win32::Foundation::{HWND, RECT};
		use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
		let mut R = RECT::default();
		unsafe { GetWindowRect(HWND(Source as *mut _), &mut R) }.ok()?;
		Some((R.right - R.left, R.bottom - R.top))

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::RefCell;
	use std::rc::Rc;

	#[derive(Default)]
	struct Log {
		calls: Vec<String>,
		next: isize,
		live: Vec<isize>,
	}

	struct Fake {
		log: Rc<RefCell<Log>>,
		refuse: Vec<isize>,
		size: (i32, i32),
		sizes: Vec<(isize, (i32, i32))>,
		of: Vec<(isize, isize)>,
		fail_place: bool,
		window: Option<(i32, i32)>,
		placed: Rc<RefCell<Vec<Rect>>>,
	}

	impl Fake {
		fn new(Log: &Rc<RefCell<Log>>) -> Fake {
			Fake {
				log: Log.clone(),
				refuse: vec![],
				size: (1920, 1080),
				sizes: vec![],
				of: vec![],
				fail_place: false,
				window: None,
				placed: Rc::new(RefCell::new(Vec::new())),
			}
		}
	}

	impl ThumbApi for Fake {
		fn register(&mut self, Dest: isize, Source: isize) -> anyhow::Result<isize> {

			let mut L = self.log.borrow_mut();
			L.calls.push(format!("register {Dest:#x} {Source:#x}"));
			if self.refuse.contains(&Source) {
				anyhow::bail!("access denied");
			}
			L.next += 1;
			let T = L.next;
			L.live.push(T);
			self.of.push((T, Source));
			Ok(T)

		}
		fn source_size(&mut self, Thumb: isize) -> Option<(i32, i32)> {

			self.log.borrow_mut().calls.push(format!("size {Thumb}"));
			let Source = self.of.iter().find(|(T, _)| *T == Thumb).map(|(_, S)| *S);
			Some(self.sizes.iter().find(|(S, _)| Some(*S) == Source).map_or(self.size, |(_, Z)| *Z))

		}
		fn place(&mut self, Thumb: isize, R: Rect) -> anyhow::Result<()> {

			self.log.borrow_mut().calls.push(format!("place {Thumb} {}x{}", R.width(), R.height()));
			self.placed.borrow_mut().push(R);
			if self.fail_place {
				anyhow::bail!("bad rect");
			}
			Ok(())

		}
		fn unregister(&mut self, Thumb: isize) {

			let mut L = self.log.borrow_mut();
			L.calls.push(format!("unregister {Thumb}"));
			L.live.retain(|T| *T != Thumb);

		}
		fn window_size(&mut self, _source: isize) -> Option<(i32, i32)> {
			self.window
		}
	}

	#[test]
	fn an_origin_moves_what_dwm_is_given_and_not_what_the_card_keeps() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let Api = Fake::new(&Log);
		let Placed = Api.placed.clone();
		let mut Set = ThumbSet::new(Api, 1).with_origin((8, 0));
		let Pics = Set.show(&[(0x10, false, BOX)]);
		let Picture::Live(Kept) = Pics[0] else { panic!("live") };
		assert!(BOX.covers(&Kept), "the card keeps the client rectangle {Kept:?}");
		let Sent = Placed.borrow()[0];
		assert_eq!((Sent.left, Sent.top), (Kept.left + 8, Kept.top), "DWM gets it moved by the origin");
		assert_eq!((Sent.width(), Sent.height()), (Kept.width(), Kept.height()), "moved, not resized");
		let Api = Fake::new(&Log);
		let Placed = Api.placed.clone();
		let mut Set = ThumbSet::new(Api, 1);
		let Pics = Set.show(&[(0x10, false, BOX)]);
		assert_eq!(Picture::Live(Placed.borrow()[0]), Pics[0]);

	}

	#[test]
	fn a_size_is_found_before_any_picture_is_drawn_and_nothing_stays_registered() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.sizes = vec![(0x10, (1000, 400))];
		assert_eq!(probe_size(&mut Api, 7, 0x10, false), Some((1000, 400)));
		assert_eq!(Log.borrow().calls, vec!["register 0x7 0x10", "size 1", "unregister 1"]);
		assert!(Log.borrow().live.is_empty());
		assert!(Api.placed.borrow().is_empty(), "nothing was placed");

	}

	#[test]
	fn a_window_dwm_will_not_register_is_sized_by_its_rectangle_unless_it_is_minimized() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.refuse = vec![0x10];
		Api.window = Some((800, 600));
		assert_eq!(probe_size(&mut Api, 7, 0x10, false), Some((800, 600)));
		assert_eq!(probe_size(&mut Api, 7, 0x10, true), None, "a minimized window's rectangle is its stub");
		assert_eq!(probe_size(&mut Api, 7, 0, false), None, "no window");

	}

	#[test]
	fn only_a_size_worth_a_picture_counts() {

		assert_eq!(usable_size(Some((1920, 1080)), false), Some((1920, 1080)));
		assert_eq!(usable_size(None, false), None);
		assert_eq!(usable_size(Some((0, 0)), false), None);
		assert_eq!(usable_size(Some((-3, 20)), false), None);
		assert_eq!(usable_size(Some((160, 28)), true), None, "a minimized stub");
		assert_eq!(usable_size(Some((160, 28)), false), Some((160, 28)), "a small tool window is a picture");
		assert_eq!(usable_size(Some((800, 600)), true), Some((800, 600)), "the last picture DWM keeps");

	}

	const BOX: Rect = Rect::new(10, 10, 214, 134);

	#[test]
	fn each_live_card_is_registered_sized_and_placed_in_that_order() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Set = ThumbSet::new(Fake::new(&Log), 0xd);
		let Pics = Set.show(&[(0x10, false, BOX), (0x20, false, BOX)]);
		assert!(matches!(Pics[0], Picture::Live(r) if r.width() == 204 && BOX.covers(&r)));
		assert_eq!(
			Log.borrow().calls,
			vec!["register 0xd 0x10", "size 1", "place 1 204x115", "register 0xd 0x20", "size 2", "place 2 204x115"]
		);
		assert_eq!(Set.count(), 2);

	}

	#[test]
	fn a_minimized_window_shows_the_last_picture_dwm_has_of_it() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Set = ThumbSet::new(Fake::new(&Log), 1);
		let Pics = Set.show(&[(0x10, true, BOX), (0x20, false, BOX)]);
		assert!(matches!(Pics[0], Picture::Live(_)), "what the taskbar's own preview shows: {:?}", Pics[0]);
		assert!(matches!(Pics[1], Picture::Live(_)));
		assert_eq!(Set.count(), 2);

	}

	#[test]
	fn a_minimized_window_dwm_has_no_picture_of_shows_its_icon_and_keeps_no_registration() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.sizes = vec![(0x10, (160, 28)), (0x30, (0, 0))];
		let mut Set = ThumbSet::new(Api, 1);
		let Pics = Set.show(&[(0x10, true, BOX), (0x20, true, BOX), (0x30, true, BOX)]);
		assert_eq!(Pics[0], Picture::Icon);
		assert!(matches!(Pics[1], Picture::Live(_)));
		assert_eq!(Pics[2], Picture::Icon);
		assert_eq!(Set.count(), 1, "the two without a picture were given back at once");
		assert_eq!(Log.borrow().calls.iter().filter(|c| c.starts_with("unregister")).count(), 2);
		let Log2 = Rc::new(RefCell::new(Log::default()));
		let mut Api2 = Fake::new(&Log2);
		Api2.sizes = vec![(0x10, (40, 40))];
		let mut Set2 = ThumbSet::new(Api2, 1);
		assert!(matches!(Set2.show(&[(0x10, false, BOX)])[0], Picture::Live(_)));

	}

	#[test]
	fn a_window_dwm_refuses_shows_its_icon_and_the_others_still_work() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.refuse = vec![0x10];
		let mut Set = ThumbSet::new(Api, 1);
		let Pics = Set.show(&[(0x10, false, BOX), (0x20, false, BOX)]);
		assert_eq!(Pics[0], Picture::Icon);
		assert!(matches!(Pics[1], Picture::Live(_)));
		assert_eq!(Set.count(), 1);

	}

	#[test]
	fn a_placement_that_fails_shows_the_icon_but_the_thumbnail_is_still_cleaned_up() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.fail_place = true;
		let mut Set = ThumbSet::new(Api, 1);
		let Pics = Set.show(&[(0x10, false, BOX)]);
		assert_eq!(Pics[0], Picture::Icon);
		drop(Set);
		assert!(Log.borrow().live.is_empty(), "nothing is left registered");

	}

	#[test]
	fn closing_unregisters_every_picture_it_made() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Set = ThumbSet::new(Fake::new(&Log), 1);
		Set.show(&[(0x10, false, BOX), (0x20, false, BOX), (0x30, false, BOX)]);
		assert_eq!(Log.borrow().live.len(), 3);
		Set.clear();
		assert!(Log.borrow().live.is_empty());
		assert_eq!(Set.count(), 0);
		let Before = Log.borrow().calls.len();
		Set.clear();
		assert_eq!(Log.borrow().calls.len(), Before);

	}

	#[test]
	fn dropping_the_set_unregisters_too() {

		let Log = Rc::new(RefCell::new(Log::default()));
		{
			let mut Set = ThumbSet::new(Fake::new(&Log), 1);
			Set.show(&[(0x10, false, BOX), (0x20, false, BOX)]);
			assert_eq!(Log.borrow().live.len(), 2);
		}
		assert!(Log.borrow().live.is_empty());

	}

	#[test]
	fn nothing_is_registered_until_asked() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let Set = ThumbSet::new(Fake::new(&Log), 1);
		assert_eq!(Set.count(), 0);
		assert!(Log.borrow().calls.is_empty());

	}

	#[test]
	fn a_source_with_no_known_size_fills_the_box() {

		let Log = Rc::new(RefCell::new(Log::default()));
		let mut Api = Fake::new(&Log);
		Api.size = (0, 0);
		let mut Set = ThumbSet::new(Api, 1);
		let Pics = Set.show(&[(0x10, false, BOX)]);
		assert_eq!(Pics[0], Picture::Live(BOX));

	}
}
