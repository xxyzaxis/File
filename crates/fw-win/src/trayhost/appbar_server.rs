use crate::tray_wire::Rect;
use crate::tray_wire::appbar::{AbMessage, AppBarRequest};

pub fn band_of(Monitor: Rect, Work: Rect) -> Option<(u32, Rect)> {

	let M = Monitor;
	if Work.bottom < M.bottom {
		Some((3u32, Rect { left: M.left, top: Work.bottom, right: M.right, bottom: M.bottom }))
	} else if Work.top > M.top {
		Some((1u32, Rect { left: M.left, top: M.top, right: M.right, bottom: Work.top }))
	} else if Work.right < M.right {
		Some((2u32, Rect { left: Work.right, top: M.top, right: M.right, bottom: M.bottom }))
	} else if Work.left > M.left {
		Some((0u32, Rect { left: M.left, top: M.top, right: Work.left, bottom: M.bottom }))
	} else {
		None
	}

}

pub fn state_of(Band: Option<(u32, Rect)>) -> isize {
	2isize | if Band.is_none() { 1isize } else { 0 }
}

pub trait AppBarServer {
	fn band(&self) -> Option<(u32, Rect)>;
	fn write(&self, Req: &AppBarRequest, Edge: u32, rect: Rect) -> bool;
}

pub fn answer(Server: &dyn AppBarServer, Req: &AppBarRequest) -> Option<isize> {
	match Req.message {
		AbMessage::GetTaskbarPos => {
			let (Edge, rect) = Server.band()?;
			Server.write(Req, Edge, rect).then_some(1)
		}
		AbMessage::GetState => Some(state_of(Server.band())),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const MON: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1080 };

	#[test]
	fn the_band_is_what_the_work_area_leaves_out() {

		let Work = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };
		assert_eq!(band_of(MON, Work), Some((3u32, Rect { left: 0, top: 1032, right: 1920, bottom: 1080 })));
		let Right = Rect { left: 0, top: 0, right: 1860, bottom: 1080 };
		assert_eq!(band_of(MON, Right), Some((2u32, Rect { left: 1860, top: 0, right: 1920, bottom: 1080 })));
		assert_eq!(band_of(MON, MON), None, "nothing reserved: no band");
		let M = Rect { left: -1920, top: 0, right: 0, bottom: 1080 };
		let W = Rect { left: -1920, top: 0, right: 0, bottom: 1040 };
		assert_eq!(band_of(M, W), Some((3u32, Rect { left: -1920, top: 1040, right: 0, bottom: 1080 })));

	}

	struct Fake(Option<(u32, Rect)>, std::cell::Cell<Option<(u32, Rect)>>);
	impl AppBarServer for Fake {
		fn band(&self) -> Option<(u32, Rect)> {
			self.0
		}
		fn write(&self, _: &AppBarRequest, Edge: u32, rect: Rect) -> bool {

			self.1.set(Some((Edge, rect)));
			true

		}
	}

	fn request(Message: AbMessage) -> AppBarRequest {

		let mut R = AppBarRequest::parse(&crate::tray_wire::appbar::tests_support::golden_v3()).unwrap();
		R.message = Message;
		R

	}

	#[test]
	fn the_taskbar_position_and_state_are_answered_from_the_band() {

		let Band = Some((3u32, Rect { left: 0, top: 1032, right: 1920, bottom: 1080 }));
		let S = Fake(Band, Default::default());
		assert_eq!(answer(&S, &request(AbMessage::GetTaskbarPos)), Some(1));
		assert_eq!(S.1.get(), Band, "the band is written into the shared block");
		assert_eq!(answer(&S, &request(AbMessage::GetState)), Some(2isize));
		assert_eq!(answer(&S, &request(AbMessage::New)), None, "a registration is not ours to answer");
		let none = Fake(None, Default::default());
		assert_eq!(answer(&none, &request(AbMessage::GetTaskbarPos)), None, "no band: nothing to tell");
		assert_eq!(answer(&none, &request(AbMessage::GetState)), Some(2isize | 1isize));

	}

	#[test]
	fn the_state_says_auto_hide_only_without_a_band() {

		assert_eq!(state_of(Some((3u32, MON))), 2isize);
		assert_eq!(state_of(None), 2isize | 1isize);

	}
}
