pub use fw_shellguard::tbwork::DockEdge;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
	pub left: i32,
	pub top: i32,
	pub right: i32,
	pub bottom: i32,
}

impl Rect {
	pub const fn new(Left: i32, Top: i32, Right: i32, Bottom: i32) -> Rect {
		Rect { left: Left, top: Top, right: Right, bottom: Bottom }
	}

	pub const fn from_xywh(X: i32, Y: i32, w: i32, H: i32) -> Rect {
		Rect { left: X, top: Y, right: X + w, bottom: Y + H }
	}

	pub const fn width(&self) -> i32 {
		self.right - self.left
	}

	pub const fn height(&self) -> i32 {
		self.bottom - self.top
	}

	pub const fn covers(&self, Other: &Rect) -> bool {
		self.left <= Other.left && self.top <= Other.top && self.right >= Other.right && self.bottom >= Other.bottom
	}

	pub const fn contains(&self, X: i32, Y: i32) -> bool {
		X >= self.left && X < self.right && Y >= self.top && Y < self.bottom
	}
}

pub fn edge_axes(Rect: Rect, Edge: DockEdge) -> Rect {
	match Edge {
		DockEdge::Bottom => Rect,
		DockEdge::Right => Rect::new(Rect.top, Rect.left, Rect.bottom, Rect.right),
	}
}

pub const MARGIN_BOTTOM: f32 = 4.0;
static EDGE_GAP_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4080_0000);
pub fn margin_bottom() -> f32 { f32::from_bits(EDGE_GAP_BITS.load(std::sync::atomic::Ordering::Relaxed)) }
pub fn set_edge_gap(G: f32) { EDGE_GAP_BITS.store(G.clamp(0.0, 16.0).to_bits(), std::sync::atomic::Ordering::Relaxed); }
pub const MARGIN_SIDE: f32 = 12.0;
pub const MIN_GAP: f32 = 8.0;
pub const MIDDLE_HEIGHT: f32 = 72.0;
pub const SIDE_HEIGHT: f32 = 48.0;
pub const DEFAULT_RADIUS: f32 = 24.0;

static RADIUS_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x41C0_0000);

pub fn radius() -> f32 {
	f32::from_bits(RADIUS_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_radius(R: f32) {
	RADIUS_BITS.store(R.clamp(0.0, 32.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
}
pub const ICON_REST: f32 = 44.0;
pub const DOCK_PADDING: f32 = 12.0;
pub const ICON_GAP: f32 = 10.0;
pub const ICON_GAP_RANGE: (f32, f32) = (2.0, 32.0);

static ICON_GAP_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4120_0000);

pub fn icon_gap() -> f32 {
	f32::from_bits(ICON_GAP_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_icon_gap(G: f32) {
	ICON_GAP_BITS.store(G.clamp(ICON_GAP_RANGE.0, ICON_GAP_RANGE.1).to_bits(), std::sync::atomic::Ordering::Relaxed);
}
pub const SEPARATOR_WIDTH: f32 = 1.0;
pub fn reserved_height() -> f32 { MIDDLE_HEIGHT + 2.0 * margin_bottom() }

pub const EDGE_MARGIN: f32 = 4.0;
pub const HEADROOM: f32 = 12.0;
pub const WINDOW_HEADROOM: f32 = 34.0;

pub fn window_headroom(Shadow: bool) -> f32 {
	if Shadow { SHADOW_MARGIN.max(WINDOW_HEADROOM) } else { WINDOW_HEADROOM }
}
pub const SHADOW_MARGIN: f32 = 28.0;
pub const MIDDLE_RESERVE: f32 = 40.0;
pub const LEFT_CENTRE_SPACE: f32 = MIN_GAP + MIDDLE_RESERVE;

pub fn shadow_on() -> bool {

	use std::sync::OnceLock;
	static ON: OnceLock<bool> = OnceLock::new();
	*ON.get_or_init(|| std::env::var("FOLDWICK_DOCK_SHADOW").is_ok_and(|V| V == "1"))

}

pub fn px(Logical: f32, Scale: f32) -> i32 {
	(Logical * Scale).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
	pub left: f32,
	pub middle: f32,
	pub right: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Islands {
	pub left: Rect,
	pub middle: Rect,
	pub right: Rect,
}

pub fn islands(Work: Rect, Scale: f32, Widths: Widths) -> Islands {
	islands_with(Work, Scale, Widths, SIDE_HEIGHT)
}

pub fn side_height(Tall: bool) -> f32 {
	if Tall { MIDDLE_HEIGHT } else { SIDE_HEIGHT }
}

pub fn islands_with(Work: Rect, Scale: f32, Widths: Widths, SideHeight: f32) -> Islands {

	let Bottom = Work.bottom - px(margin_bottom(), Scale);
	let (Lw, Mw, Rw) = (px(Widths.left, Scale).max(0), px(Widths.middle, Scale).max(0), px(Widths.right, Scale).max(0));
	let (Sh, Mh) = (px(SideHeight, Scale), px(MIDDLE_HEIGHT, Scale));
	let Side = px(MARGIN_SIDE, Scale);
	let Gap = px(MIN_GAP, Scale);

	let Left = Rect::from_xywh(Work.left + Side, Bottom - Sh, Lw, Sh);
	let Right = Rect::from_xywh(Work.right - Side - Rw, Bottom - Sh, Rw, Sh);

	let RoomL = Left.right + Gap;
	let RoomR = Right.left - Gap;
	let Room = (RoomR - RoomL).max(0);
	let w = Mw.min(Room);
	let Centred = Work.left + (Work.width() - w) / 2;
	let X = Centred.clamp(RoomL, (RoomR - w).max(RoomL));
	let Middle = Rect::from_xywh(X, Bottom - Mh, w, Mh);
	Islands { left: Left, middle: Middle, right: Right }

}

fn islands_sized_cross(Work: Rect, Scale: f32, SideScale: f32, Widths: Widths, SideTall: bool, SideBase: f32, AppsLeft: bool, LeftCentred: Option<f32>, MergeLeft: bool) -> Islands {

	let Bottom = Work.bottom - px(margin_bottom(), Scale);
	let (Lw, Mw, Rw) = (px(Widths.left, SideScale).max(0), px(Widths.middle, Scale).max(0), px(Widths.right, SideScale).max(0));
	let Mh = px(MIDDLE_HEIGHT, Scale);
	let OwnSh = px(SideBase, SideScale);
	let Sh = if SideTall { OwnSh.max(Mh) } else { OwnSh };
	let Side = px(MARGIN_SIDE, Scale);
	let Gap = px(MIN_GAP, Scale);

	let Left = Rect::from_xywh(Work.left + Side, Bottom - Sh, if MergeLeft { 0 } else { Lw }, if MergeLeft { 0 } else { Sh });
	let Right = Rect::from_xywh(Work.right - Side - Rw, Bottom - Sh, Rw, Sh);

	let RoomL = Left.right + if MergeLeft { 0 } else { Gap };
	let RoomR = Right.left - Gap;
	let Room = (RoomR - RoomL).max(0);
	let Wanted = Mw + if MergeLeft { px(Widths.left, Scale).max(0) } else { 0 };
	let w = Wanted.min(Room);
	let Centred = Work.left + (Work.width() - w) / 2;
	let (Seam, Wide) = match LeftCentred {
		_ if MergeLeft => (0, 0),
		Some(Space) if Space < MIN_GAP => (px(Space, Scale), 0),
		Some(Space) => (Gap, px(Space - MIN_GAP, Scale)),
		None => (Gap, px(MIDDLE_RESERVE, Scale)),
	};
	let X = if AppsLeft { Left.right + Seam + Wide.min((RoomR - w - RoomL).max(0)) } else { Centred.clamp(RoomL, (RoomR - w).max(RoomL)) };
	let (Left, X) = if LeftCentred.is_some() && !AppsLeft {
		let Extra = Wide.min((RoomR - RoomL - w).max(0));
		let Group = Lw + Seam + Extra + w;
		let Start = (Work.left + (Work.width() - Group) / 2).clamp(Left.left, (RoomR - Group).max(Left.left));
		(Rect::from_xywh(Start, Left.top, Lw, Sh), Start + Lw + Seam + Extra)
	} else {
		(Left, X)
	};
	let Middle = Rect::from_xywh(X, Bottom - Mh, w, Mh);
	Islands { left: Left, middle: Middle, right: Right }

}

pub fn islands_sized(Work: Rect, Scale: f32, SideScale: f32, Widths: Widths, SideTall: bool) -> Islands {
	islands_sized_cross(Work, Scale, SideScale, Widths, SideTall, SIDE_HEIGHT, false, None, false)
}

pub fn islands_on_edge(Work: Rect, Scale: f32, Widths: Widths, SideHeight: f32, Edge: DockEdge) -> Islands {

	let Layout = islands_with(edge_axes(Work, Edge), Scale, Widths, SideHeight);
	Islands {
		left: edge_axes(Layout.left, Edge),
		middle: edge_axes(Layout.middle, Edge),
		right: edge_axes(Layout.right, Edge),
	}

}

pub fn islands_sized_on_edge(Work: Rect, Scale: f32, SideScale: f32, Widths: Widths, SideTall: bool, Edge: DockEdge, AppsLeft: bool, LeftCentred: Option<f32>) -> Islands {
	sized_on_edge(Work, Scale, SideScale, Widths, SideTall, Edge, AppsLeft, LeftCentred, false)
}

pub fn two_islands_on_edge(Work: Rect, Scale: f32, SideScale: f32, Widths: Widths, SideTall: bool, Edge: DockEdge, AppsLeft: bool) -> Islands {
	sized_on_edge(Work, Scale, SideScale, Widths, SideTall, Edge, AppsLeft, None, true)
}

fn sized_on_edge(Work: Rect, Scale: f32, SideScale: f32, Widths: Widths, SideTall: bool, Edge: DockEdge, AppsLeft: bool, LeftCentred: Option<f32>, MergeLeft: bool) -> Islands {

	let SideBase = if Edge == DockEdge::Right && SideTall { MIDDLE_HEIGHT } else { SIDE_HEIGHT };
	let AtLeastMiddle = SideTall && Edge != DockEdge::Right;
	let Bottom = Edge == DockEdge::Bottom;
	let Layout = islands_sized_cross(edge_axes(Work, Edge), Scale, SideScale, Widths, AtLeastMiddle, SideBase, AppsLeft && Bottom, LeftCentred.filter(|_| Bottom), MergeLeft);
	Islands {
		left: edge_axes(Layout.left, Edge),
		middle: edge_axes(Layout.middle, Edge),
		right: edge_axes(Layout.right, Edge),
	}

}

pub fn joined(Islands: Islands, Edge: DockEdge) -> Islands {

	let Left = edge_axes(Islands.left, Edge);
	let Middle = edge_axes(Islands.middle, Edge);
	let Right = edge_axes(Islands.right, Edge);
	Islands {
		left: edge_axes(Rect { left: Middle.left - Left.width(), right: Middle.left, ..Left }, Edge),
		middle: Islands.middle,
		right: edge_axes(Rect { left: Middle.right, right: Middle.right + Right.width(), ..Right }, Edge),
	}

}

pub fn joined_centred(Islands: Islands, Area: Rect, Scale: f32, Edge: DockEdge) -> Islands {

	let J = joined(Islands, Edge);
	let a = edge_axes(Area, Edge);
	let L = edge_axes(J.left, Edge);
	let M = edge_axes(J.middle, Edge);
	let R = edge_axes(J.right, Edge);
	let Total = L.width() + M.width() + R.width();
	let Side = px(MARGIN_SIDE, Scale);
	let MinX = a.left + Side;
	let MaxX = (a.right - Side - Total).max(MinX);
	let Start = (a.left + (a.width() - Total) / 2).clamp(MinX, MaxX);
	let Dx = Start - (M.left - L.width());
	let Shift = |Rect: Rect| {
		if Rect.width() == 0 && Rect.height() == 0 {
			Rect
		} else {
			Rect { left: Rect.left + Dx, right: Rect.right + Dx, ..Rect }
		}
	};
	Islands {
		left: edge_axes(Shift(L), Edge),
		middle: edge_axes(Shift(M), Edge),
		right: edge_axes(Shift(R), Edge),
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
	pub window: Rect,
	pub glass: Rect,
}

impl Placement {
	pub fn margins(&self) -> [i32; 4] {
		[self.glass.left - self.window.left, self.glass.top - self.window.top, self.window.right - self.glass.right, self.window.bottom - self.glass.bottom]
	}

	pub fn glass_in_window(&self) -> [f32; 4] {

		let [L, T, ..] = self.margins();
		[L as f32, T as f32, self.glass.width() as f32, self.glass.height() as f32]

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placements {
	pub left: Placement,
	pub middle: Placement,
	pub right: Placement,
}

fn inflate_within(Glass: Rect, Left: i32, Right: i32, Top: i32, Bottom: i32, Monitor: Rect) -> Rect {
	Rect {
		left: (Glass.left - Left).max(Monitor.left.min(Glass.left)),
		top: (Glass.top - Top).max(Monitor.top.min(Glass.top)),
		right: (Glass.right + Right).min(Monitor.right.max(Glass.right)),
		bottom: (Glass.bottom + Bottom).min(Monitor.bottom.max(Glass.bottom)),
	}
}

pub fn placements(Islands: &Islands, Monitor: Rect, Scale: f32, Shadow: bool) -> Placements {

	let Edge = px(if Shadow { SHADOW_MARGIN } else { EDGE_MARGIN }, Scale);
	let (Head, Reserve) = (px(window_headroom(Shadow), Scale), px(MIDDLE_RESERVE, Scale));
	let Make = |Glass: Rect, Side: i32, Top: i32| Placement { window: inflate_within(Glass, Side, Side, Top, Edge, Monitor), glass: Glass };
	let Left = if Islands.left.width() == 0 && Islands.left.height() == 0 {
		Placement { window: Islands.left, glass: Islands.left }
	} else { Make(Islands.left, Edge, Edge) };
	Placements { left: Left, middle: Make(Islands.middle, Edge + Reserve, Head), right: Make(Islands.right, Edge, Edge) }

}

pub fn placements_on_edge(Islands: &Islands, Monitor: Rect, Scale: f32, Shadow: bool, Edge: DockEdge) -> Placements {

	let Logical = Islands {
		left: edge_axes(Islands.left, Edge),
		middle: edge_axes(Islands.middle, Edge),
		right: edge_axes(Islands.right, Edge),
	};
	let P = placements(&Logical, edge_axes(Monitor, Edge), Scale, Shadow);
	let Physical = |P: Placement| Placement {
		window: edge_axes(P.window, Edge),
		glass: edge_axes(P.glass, Edge),
	};
	Placements { left: Physical(P.left), middle: Physical(P.middle), right: Physical(P.right) }

}

pub fn growth_room(Islands: &Islands, Scale: f32) -> i32 {

	let Reserve = px(MIDDLE_RESERVE, Scale);
	let Gap = px(MIN_GAP, Scale);
	let ToRight = Islands.right.left - Gap - Islands.middle.right;
	if Islands.left.width() == 0 && Islands.left.height() == 0 {
		return Reserve.min(ToRight).max(0);
	}
	let ToLeft = Islands.middle.left - (Islands.left.right + Gap);
	Reserve.min(ToLeft).min(ToRight).max(0)

}

pub fn growth_room_on_edge(Islands: &Islands, Scale: f32, Edge: DockEdge) -> i32 {
	growth_room(&Islands {
		left: edge_axes(Islands.left, Edge),
		middle: edge_axes(Islands.middle, Edge),
		right: edge_axes(Islands.right, Edge),
	}, Scale)
}

pub fn middle_width(IconSizes: &[f32], Separators: usize) -> f32 {
	middle_width_with_gap(IconSizes, Separators, icon_gap())
}

pub fn middle_width_with_gap(IconSizes: &[f32], Separators: usize, Gap: f32) -> f32 {

	let Items = IconSizes.len() + Separators;
	if Items == 0 {
		return 2.0 * DOCK_PADDING;
	}
	2.0 * DOCK_PADDING + IconSizes.iter().sum::<f32>() + Separators as f32 * SEPARATOR_WIDTH + (Items - 1) as f32 * Gap

}

pub fn reserved_thickness(Scale: f32) -> i32 {
	px(reserved_height(), Scale)
}

pub fn placement_area(Work: Rect, Band: Option<Rect>, Monitor: Rect) -> Rect {
	match Band {
		Some(B) if B.bottom > Work.bottom && B.bottom <= Monitor.bottom => Rect { bottom: B.bottom, ..Work },
		_ => Work,
	}
}

pub fn placement_area_on_edge(Work: Rect, Band: Option<Rect>, Monitor: Rect, Edge: DockEdge) -> Rect {
	edge_axes(placement_area(edge_axes(Work, Edge), Band.map(|B| edge_axes(B, Edge)), edge_axes(Monitor, Edge)), Edge)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_shared_dock_leaves_no_left_gap_and_keeps_the_right_island() {

		let Work = Rect::new(-1100, -100, 0, 900);
		let Widths = Widths { left: 390.0, middle: 490.0, right: 220.0 };
		for Edge in [DockEdge::Bottom, DockEdge::Right] {
			let Original = islands_sized_on_edge(Work, 1.5, 1.2, Widths, true, Edge, false, None);
			let Joined = two_islands_on_edge(Work, 1.5, 1.2, Widths, true, Edge, false);
			let Middle = edge_axes(Joined.middle, Edge);
			let Right = edge_axes(Joined.right, Edge);
			assert_eq!(Joined.right, Original.right);
			assert_eq!((Joined.left.width(), Joined.left.height()), (0, 0));
			let LeftWindow = placements_on_edge(&Joined, Work, 1.5, false, Edge).left.window;
			assert_eq!(LeftWindow, Joined.left, "no invisible window margins where the left island used to be");
			assert_eq!(Middle.left, edge_axes(Work, Edge).left + px(MARGIN_SIDE, 1.5));
			assert_eq!(Middle.right + px(MIN_GAP, 1.5), Right.left);
			assert!(Work.covers(&Joined.middle));
			assert_eq!(growth_room_on_edge(&Joined, 1.5, Edge), 0);
		}

	}

	#[test]
	fn the_shared_dock_can_widen_only_toward_the_status_island() {

		let Work = Rect::new(0, 0, 1920, 1080);
		let Widths = Widths { left: 280.0, middle: 330.0, right: 200.0 };
		let Joined = two_islands_on_edge(Work, 1.25, 1.0, Widths, false, DockEdge::Bottom, false);
		assert_eq!(Joined.middle.width(), px(Widths.left, 1.25) + px(Widths.middle, 1.25));
		let Growth = growth_room(&Joined, 1.25);
		assert!(Growth > 0);
		let Window = placements(&Joined, Work, 1.25, false).middle.window;
		assert!(Joined.middle.right + Growth < Window.right);
		assert!(Joined.middle.right + Growth <= Joined.right.left - px(MIN_GAP, 1.25));

	}

	const W: Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };

	#[test]
	fn bottom_apps_can_start_next_to_the_left_island() {
		for Width in [1920, 900] {
			let Work = Rect::from_xywh(-1920, 0, Width, 1080);
			let place = |Edge, Left| islands_sized_on_edge(Work, 1.25, 1.0, W, false, Edge, Left, None);
			let Centred = place(DockEdge::Bottom, false);
			let Aligned = place(DockEdge::Bottom, true);
			assert_eq!(Aligned.left, Centred.left);
			assert_eq!(Aligned.right, Centred.right);
			assert_eq!(Aligned.middle.width(), Centred.middle.width());
			assert!(Aligned.middle.right <= Aligned.right.left - px(MIN_GAP, 1.25));
			if Width == 1920 {
				assert!(Aligned.middle.left < Centred.middle.left);
				assert_eq!(Aligned.middle.left, Aligned.left.right + px(MIN_GAP, 1.25) + px(MIDDLE_RESERVE, 1.25));
				assert_eq!(growth_room(&Aligned, 1.25), px(MIDDLE_RESERVE, 1.25));
			} else {
				assert!(Aligned.middle.left >= Aligned.left.right + px(MIN_GAP, 1.25));
			}
			assert_eq!(place(DockEdge::Right, true), place(DockEdge::Right, false));
		}
	}

	#[test]
	fn start_and_the_apps_can_be_centred_together() {
		for Width in [1920, 900] {
			let Work = Rect::from_xywh(-1920, 0, Width, 1080);
			let place = |Edge, AppsLeft, CentredLeft| islands_sized_on_edge(Work, 1.25, 1.0, W, false, Edge, AppsLeft, CentredLeft);
			let Usual = place(DockEdge::Bottom, false, None);
			let Moved = place(DockEdge::Bottom, false, Some(LEFT_CENTRE_SPACE));
			assert_eq!(Moved.right, Usual.right);
			assert_eq!((Moved.left.width(), Moved.left.top, Moved.left.bottom), (Usual.left.width(), Usual.left.top, Usual.left.bottom));
			assert_eq!(Moved.middle.width(), Usual.middle.width());
			assert_eq!((Moved.middle.top, Moved.middle.bottom), (Usual.middle.top, Usual.middle.bottom));
			assert!(Moved.left.left >= Work.left + px(MARGIN_SIDE, 1.25));
			assert!(Moved.left.right + px(MIN_GAP, 1.25) <= Moved.middle.left);
			assert!(Moved.middle.right + px(MIN_GAP, 1.25) <= Moved.right.left);
			if Width == 1920 {
				assert_eq!(Moved.left.right, Moved.middle.left - px(MIN_GAP, 1.25) - px(MIDDLE_RESERVE, 1.25));
				assert_eq!(growth_room(&Moved, 1.25), px(MIDDLE_RESERVE, 1.25));
				assert!(((Moved.left.left + Moved.middle.right) - (Work.left + Work.right)).abs() <= 1);
			} else {
				assert_eq!(Moved, Usual);
			}
			assert_eq!(place(DockEdge::Right, false, Some(LEFT_CENTRE_SPACE)), place(DockEdge::Right, false, None));
			assert_eq!(place(DockEdge::Bottom, true, Some(LEFT_CENTRE_SPACE)), place(DockEdge::Bottom, true, None));
		}
	}

	#[test]
	fn the_space_between_start_and_the_apps_is_the_chosen_one() {

		let Work = Rect::from_xywh(-1920, 0, 1920, 1080);
		let place = |Space| islands_sized_on_edge(Work, 1.25, 1.0, W, false, DockEdge::Bottom, false, Some(Space));
		let Close = place(20.0);
		assert_eq!(Close.middle.left - Close.left.right, px(20.0, 1.25));
		assert!(((Close.left.left + Close.middle.right) - (Work.left + Work.right)).abs() <= 1, "still centred together");
		assert_eq!(growth_room(&Close, 1.25), px(20.0, 1.25) - px(MIN_GAP, 1.25));
		let Closest = place(0.0);
		assert_eq!(Closest.middle.left, Closest.left.right);
		assert!(((Closest.left.left + Closest.middle.right) - (Work.left + Work.right)).abs() <= 1, "still centred together");
		assert_eq!(growth_room(&Closest, 1.25), 0);

	}

	#[test]
	fn the_space_beside_start_counts_with_the_apps_on_the_left() {
		for Width in [1920, 900] {
			let Work = Rect::from_xywh(-1920, 0, Width, 1080);
			let place = |Space: Option<f32>| islands_sized_on_edge(Work, 1.25, 1.0, W, false, DockEdge::Bottom, true, Space);
			let Usual = place(None);
			assert_eq!(place(Some(LEFT_CENTRE_SPACE)), Usual);
			for Space in [-10.0, 0.0, 8.0, 20.0, 64.0] {
				let I = place(Some(Space));
				assert_eq!((I.left, I.right, I.middle.width()), (Usual.left, Usual.right, Usual.middle.width()), "{Space}");
				assert!(I.middle.right + px(MIN_GAP, 1.25) <= I.right.left, "{Space}");
				if Width == 1920 {
					assert_eq!(I.middle.left - I.left.right, px(Space, 1.25), "{Space}");
				} else {
					assert!(I.middle.left - I.left.right <= px(Space.max(MIN_GAP), 1.25), "{Space}");
				}
				let Room = if Width == 1920 { px((Space - MIN_GAP).clamp(0.0, MIDDLE_RESERVE), 1.25) } else { 0 };
				assert_eq!(growth_room(&I, 1.25), Room, "{Space}");
			}
			let I = place(Some(0.0));
			let (X, Y) = (I.left.right, I.left.bottom - 1);
			assert!(I.middle.contains(X, Y) && !I.left.contains(X, Y));
			assert!(I.left.contains(X - 1, Y) && !I.middle.contains(X - 1, Y));
			let Side = |Space| islands_sized_on_edge(Work, 1.25, 1.0, W, false, DockEdge::Right, true, Space);
			assert_eq!(Side(Some(0.0)), Side(None));
		}
	}

	#[test]
	fn the_unified_dock_joins_the_three_islands_without_a_gap() {

		let Work = Rect::from_xywh(0, 0, 1920, 1080);
		let I = islands_on_edge(Work, 1.0, W, SIDE_HEIGHT, DockEdge::Bottom);
		let J = joined(I, DockEdge::Bottom);
		assert_eq!(J.left.right, J.middle.left, "no room between the left island and the middle");
		assert_eq!(J.middle.right, J.right.left, "none between the middle and the right one");
		assert_eq!(J.middle, I.middle);
		assert_eq!((J.left.width(), J.right.width()), (I.left.width(), I.right.width()));
		assert_eq!((J.left.top, J.left.bottom), (I.left.top, I.left.bottom));
		assert_eq!(growth_room(&J, 1.0), 0);
		let V = islands_on_edge(Rect::new(-1920, 100, 0, 1540), 1.0, W, SIDE_HEIGHT, DockEdge::Right);
		let Vj = joined(V, DockEdge::Right);
		assert_eq!(Vj.left.bottom, Vj.middle.top);
		assert_eq!(Vj.middle.bottom, Vj.right.top);
		assert_eq!((Vj.left.height(), Vj.right.height()), (V.left.height(), V.right.height()));
		assert_eq!(Vj.middle, V.middle);

	}

	#[test]
	fn right_edge_uses_the_same_geometry_without_overlap_or_coordinate_drift() {

		let Work = Rect::new(-1920, 100, 0, 1540);
		let Widths = Widths { left: 120.0, middle: 600.0, right: 200.0 };
		for Scale in [0.85, 1.0, 1.25, 1.5] {
			let I = islands_on_edge(Work, Scale, Widths, SIDE_HEIGHT, DockEdge::Right);
			assert_eq!(I.left.right, -px(MARGIN_BOTTOM, Scale));
			assert_eq!(I.middle.right, I.left.right);
			assert_eq!(I.right.right, I.left.right);
			assert_eq!(I.middle.width(), px(MIDDLE_HEIGHT, Scale));
			assert!(I.left.bottom + px(MIN_GAP, Scale) <= I.middle.top);
			assert!(I.middle.bottom + px(MIN_GAP, Scale) <= I.right.top);
			let P = placements_on_edge(&I, Work, Scale, false, DockEdge::Right);
			assert!(P.middle.window.covers(&I.middle));
			assert!(Work.covers(&P.middle.window));
			assert!(P.middle.window.left < I.middle.left);
			assert_eq!(edge_axes(edge_axes(I.middle, DockEdge::Right), DockEdge::Right), I.middle);
			assert_eq!(growth_room_on_edge(&I, Scale, DockEdge::Right), growth_room(&islands_with(edge_axes(Work, DockEdge::Right), Scale, Widths, SIDE_HEIGHT), Scale));
		}
		let Reserve = Rect::new(-80, 100, 0, 1540);
		let Usable = Rect::new(-1920, 100, -80, 1540);
		assert_eq!(placement_area_on_edge(Usable, Some(Reserve), Work, DockEdge::Right), Work);

	}

	#[test]
	fn bottom_edge_layout_is_exactly_the_existing_layout() {

		let Work = Rect::new(-2560, 0, 0, 1440);
		for Scale in [1.0, 1.25, 1.5] {
			let Old = islands_with(Work, Scale, W, SIDE_HEIGHT);
			let Next = islands_on_edge(Work, Scale, W, SIDE_HEIGHT, DockEdge::Bottom);
			assert_eq!(Next, Old);
			assert_eq!(placements_on_edge(&Next, Work, Scale, false, DockEdge::Bottom), placements(&Old, Work, Scale, false));
			assert_eq!(growth_room_on_edge(&Next, Scale, DockEdge::Bottom), growth_room(&Old, Scale));
		}

	}

	#[test]
	fn rounding_is_per_number() {

		assert_eq!(px(10.0, 1.25), 13);
		assert_eq!(px(12.0, 1.5), 18);
		assert_eq!(px(72.0, 1.0), 72);
		assert_eq!(px(0.0, 3.0), 0);

	}

	#[test]
	fn tall_side_islands_reach_as_high_as_the_middle_one_and_nothing_else_moves() {

		assert_eq!((side_height(false), side_height(true)), (SIDE_HEIGHT, MIDDLE_HEIGHT));
		for (Work, Scale) in [(Rect::new(0, 0, 1920, 1032), 1.0f32), (Rect::new(0, 0, 2560, 1392), 1.25), (Rect::new(-1920, 0, 0, 1040), 1.5), (Rect::new(0, 0, 1366, 728), 0.9)] {
			let Usual = islands(Work, Scale, W);
			assert_eq!(islands_with(Work, Scale, W, side_height(false)), Usual, "the usual height is the layout as it was");
			let Tall = islands_with(Work, Scale, W, side_height(true));
			assert_eq!(Tall.middle, Usual.middle);
			for (T, U) in [(Tall.left, Usual.left), (Tall.right, Usual.right)] {
				assert_eq!((T.left, T.right, T.bottom), (U.left, U.right, U.bottom));
				assert_eq!((T.top, T.height()), (Tall.middle.top, Tall.middle.height()), "one height, one line");
			}
		}

	}

	#[test]
	fn full_hd_at_100_percent() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let I = islands(Work, 1.0, W);
		assert_eq!(I.left, Rect::new(12, 1032 - 4 - 48, 12 + 330, 1032 - 4));
		assert_eq!(I.right, Rect::new(1920 - 12 - 280, 1032 - 4 - 48, 1920 - 12, 1032 - 4));
		assert_eq!(I.middle, Rect::new(660, 1032 - 4 - 72, 1260, 1032 - 4));
		for R in [I.left, I.middle, I.right] {
			assert_eq!(R.bottom, 1028, "every bottom is 4 px above the work area's bottom");
		}
		assert_eq!((I.left.height(), I.middle.height(), I.right.height()), (48, 72, 48));
		assert_eq!(I.middle.left + I.middle.right, Work.left + Work.right);

	}

	#[test]
	fn scales_with_the_dpi_and_follows_an_offset_work_area() {

		let Work = Rect::new(100, 50, 100 + 2880, 50 + 1580);
		let I = islands(Work, 1.5, W);
		assert_eq!(I.left.left, 100 + 18);
		assert_eq!(I.left.height(), 72);
		assert_eq!(I.middle.height(), 108);
		assert_eq!(I.right.right, 100 + 2880 - 18);
		assert_eq!(I.middle.bottom, 50 + 1580 - 6);
		assert_eq!(I.left.width(), 495);
		assert_eq!(I.middle.width(), 900);

	}

	#[test]
	fn auto_hide_taskbar_means_the_work_area_is_the_monitor() {

		let I = islands(Rect::new(0, 0, 2560, 1440), 1.0, W);
		assert_eq!(I.middle.bottom, 1436);

	}

	#[test]
	fn a_narrow_screen_squeezes_only_the_middle() {

		let Work = Rect::new(0, 0, 1000, 700);
		let I = islands(Work, 1.0, W);
		assert_eq!(I.left.width(), 330);
		assert_eq!(I.right.width(), 280);
		assert_eq!(I.middle.left, 350);
		assert_eq!(I.middle.right, 700);
		assert!(I.middle.left >= I.left.right + 8 && I.right.left >= I.middle.right + 8);

	}

	#[test]
	fn a_middle_that_cannot_be_centred_is_shifted_not_overlapped() {

		let Work = Rect::new(0, 0, 1400, 800);
		let I = islands(Work, 1.0, Widths { left: 700.0, middle: 500.0, right: 100.0 });
		assert!(I.middle.left >= I.left.right + 8, "{I:?}");
		assert!(I.middle.right <= I.right.left - 8, "{I:?}");
		assert_eq!(I.middle.width(), 500);
		let Tiny = islands(Rect::new(0, 0, 500, 300), 1.0, Widths { left: 400.0, middle: 500.0, right: 400.0 });
		assert_eq!(Tiny.middle.width(), 0);

	}

	#[test]
	fn middle_width_counts_padding_items_and_gaps() {

		assert_eq!(middle_width(&[], 0), 24.0);
		assert_eq!(middle_width(&[44.0], 0), 24.0 + 44.0);
		let Sizes = [44.0; 5];
		assert_eq!(middle_width(&Sizes, 1), 24.0 + 220.0 + 1.0 + 50.0);

	}

	#[test]
	fn the_chosen_icon_gap_widens_every_gap_and_only_the_gaps() {

		let Sizes = [44.0; 5];
		assert_eq!(middle_width_with_gap(&Sizes, 1, ICON_GAP), middle_width(&Sizes, 1));
		assert_eq!(middle_width_with_gap(&Sizes, 1, 20.0), 24.0 + 220.0 + 1.0 + 100.0);
		assert_eq!(middle_width_with_gap(&[44.0], 0, 20.0), 24.0 + 44.0, "one item has no gap");
		assert_eq!(middle_width_with_gap(&[], 0, 20.0), 24.0);
		assert!((ICON_GAP_RANGE.0..=ICON_GAP_RANGE.1).contains(&ICON_GAP));

	}

	#[test]
	fn the_band_is_put_back_into_the_placement_area() {

		let Monitor = Rect::new(0, 0, 1920, 1080);
		let Band = Rect::new(0, 940, 1920, 1032);
		let WorkAfter = Rect::new(0, 0, 1920, 940);
		let a = placement_area(WorkAfter, Some(Band), Monitor);
		assert_eq!(a.bottom, 1032);
		assert_eq!(placement_area(Rect::new(0, 0, 1920, 1032), None, Monitor).bottom, 1032);
		assert_eq!(placement_area(WorkAfter, Some(Rect::new(0, 990, 1920, 1200)), Monitor), WorkAfter);
		assert_eq!(placement_area(Rect::new(0, 0, 1920, 1032), Some(Band), Monitor).bottom, 1032);

	}

	#[test]
	fn the_islands_sit_on_the_monitors_bottom_edge_while_the_host_owns_it() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		let Edge = Rect::new(0, 1362, 2560, 1440);
		for Work in [Rect::new(0, 0, 2560, 1392), Rect::new(0, 0, 2560, 1362), Rect::new(0, 0, 2560, 1314)] {
			assert_eq!(placement_area(Work, Some(Edge), Monitor).bottom, 1440, "{Work:?}");
		}
		let none = Rect::new(0, 1440, 2560, 1440);
		assert_eq!(placement_area(Rect::new(0, 0, 2560, 1392), Some(none), Monitor).bottom, 1440);
		assert_eq!(placement_area(Monitor, Some(none), Monitor).bottom, 1440);
		let I = islands(placement_area(Rect::new(0, 0, 2560, 1392), Some(Edge), Monitor), 1.0, W);
		assert_eq!(I.middle.bottom, 1436);

	}

	#[test]
	fn reserved_band_is_the_dock_plus_its_margins() {

		assert_eq!(reserved_thickness(1.0), 80);
		assert_eq!(reserved_thickness(2.0), 160);

	}

	const MONITOR: Rect = Rect::new(0, 0, 1920, 1080);

	#[test]
	fn the_glass_stays_exactly_where_it_was_and_only_the_windows_grow() {
		for Shadow in [false, true] {
			for (Work, Scale) in [(Rect::new(0, 0, 1920, 1032), 1.0), (Rect::new(100, 50, 2980, 1630), 1.5), (Rect::new(0, 0, 2560, 1440), 1.0)] {
				let I = islands(Work, Scale, W);
				let Monitor = Rect::new(Work.left.min(0), Work.top.min(0), Work.right, Work.bottom + 48);
				let P = placements(&I, Monitor, Scale, Shadow);
				assert_eq!((P.left.glass, P.middle.glass, P.right.glass), (I.left, I.middle, I.right), "the visible glass is where it always was");
				for Pl in [P.left, P.middle, P.right] {
					assert!(Pl.window.covers(&Pl.glass));
					assert_eq!(Pl.glass_in_window()[2] as i32, Pl.glass.width());
					let [L, T, R, B] = Pl.margins();
					assert!(L >= 0 && T >= 0 && R >= 0 && B >= 0);
					assert_eq!(Pl.window.width(), L + Pl.glass.width() + R);
				}
				assert_eq!(P.middle.glass.bottom, Work.bottom - px(MARGIN_BOTTOM, Scale));
			}
		}
	}

	#[test]
	fn the_windows_keep_a_little_room_and_the_middle_one_the_headroom_and_the_widening() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let I = islands(Work, 1.0, W);
		let P = placements(&I, MONITOR, 1.0, false);
		assert_eq!(P.left.margins(), [4, 4, 4, 4]);
		assert_eq!(P.right.margins(), [4, 4, 4, 4]);
		assert_eq!(P.middle.margins(), [44, 34, 44, 4]);
		assert_eq!(P.middle.window, Rect::new(660 - 44, 1028 - 72 - 34, 1260 + 44, 1028 + 4));
		let I15 = islands(Rect::new(0, 0, 2880, 1548), 1.5, W);
		let P15 = placements(&I15, Rect::new(0, 0, 2880, 1620), 1.5, false);
		assert_eq!(P15.middle.margins(), [66, 51, 66, 6]);
		let S = placements(&I, MONITOR, 1.0, true);
		assert_eq!(S.left.margins(), [12, 28, 28, 28], "12 px from the screen's edge: the window stops there");
		assert_eq!(S.right.margins(), [28, 28, 12, 28]);
		assert_eq!(S.middle.margins(), [68, 34, 68, 28]);
		let Area = |R: Rect| R.width() * R.height();
		assert!(Area(P.left.window) * 2 < Area(S.left.window), "{} vs {}", Area(P.left.window), Area(S.left.window));

	}

	#[test]
	fn a_margin_never_reaches_past_the_monitor() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		for Shadow in [false, true] {
			let P = placements(&islands(Monitor, 1.0, W), Monitor, 1.0, Shadow);
			for Pl in [P.left, P.middle, P.right] {
				assert!(Monitor.covers(&Pl.window), "{Pl:?}");
			}
			let Want = if Shadow { 28 } else { 4 };
			assert_eq!(P.middle.margins()[3], Want.min(4), "the margin below is at most the 4 px the glass floats above the screen's edge");
		}
		let Second = Rect::new(-1920, 0, 0, 1080);
		let Q = placements(&islands(Rect::new(-1920, 0, 0, 1032), 1.0, W), Second, 1.0, true);
		assert!(Second.covers(&Q.left.window) && Second.covers(&Q.middle.window) && Second.covers(&Q.right.window));

	}

	#[test]
	fn the_headroom_holds_the_biggest_icon_and_the_reserve_holds_the_widening() {

		let Over = 12.0 + ICON_REST * 1.55 - MIDDLE_HEIGHT;
		assert!(Over > 0.0 && Over + 1.0 <= HEADROOM, "{Over} px over the glass (and a pixel of the region's slack), the headroom is {HEADROOM}");
		const { assert!(EDGE_MARGIN >= 2.0 && HEADROOM <= SHADOW_MARGIN) };
		const { assert!(SHADOW_MARGIN >= 4.0 + 22.0) };

	}

	#[test]
	fn the_window_holds_a_grown_icon_with_names_bouncing() {

		let Over = 12.0 + 13.0 + ICON_REST * 1.55 + 10.0 - MIDDLE_HEIGHT;
		for Shadow in [false, true] {
			assert!(Over + 1.0 <= window_headroom(Shadow), "{Over} px over the glass, the window has {}", window_headroom(Shadow));
		}

	}

	#[test]
	fn the_glass_widens_only_into_free_room() {

		let I = islands(Rect::new(0, 0, 1920, 1032), 1.0, W);
		assert_eq!(growth_room(&I, 1.0), 40, "plenty of room: what the window reserves");
		assert_eq!(growth_room(&islands(Rect::new(0, 0, 2880, 1548), 1.5, W), 1.5), 60, "the reserve scales with the monitor");
		let Tight = islands(Rect::new(0, 0, 1000, 700), 1.0, W);
		assert_eq!(growth_room(&Tight, 1.0), 0);
		let some = islands(Rect::new(0, 0, 1000, 700), 1.0, Widths { left: 330.0, middle: 280.0, right: 280.0 });
		let Room = growth_room(&some, 1.0);
		assert_eq!(Room, 10);
		assert!(some.middle.left - Room >= some.left.right + 8 && some.middle.right + Room <= some.right.left - 8, "never closer than the least gap");

	}

	#[test]
	fn rect_helpers() {

		let R = Rect::from_xywh(10, 20, 30, 40);
		assert_eq!((R.width(), R.height()), (30, 40));
		assert!(R.contains(10, 20) && !R.contains(40, 20) && !R.contains(10, 60));
		assert!(Rect::new(0, 0, 100, 100).covers(&R));
		assert!(!R.covers(&Rect::new(0, 0, 100, 100)));

	}

	#[test]
	fn islands_sized_scales_side_islands_independently_and_matches_when_equal() {

		let Work = Rect::new(0, 0, 1920, 1080);
		for Edge in [DockEdge::Bottom, DockEdge::Right] {
			for Tall in [false, true] {
				assert_eq!(
					islands_sized_on_edge(Work, 1.25, 1.25, W, Tall, Edge, false, None),
					islands_on_edge(Work, 1.25, W, side_height(Tall), Edge),
					"equal scales must match islands_on_edge ({Edge:?}, tall={Tall})"
				);
			}
		}
		let Scaled = islands_sized(Work, 0.75, 1.25, W, false);
		let Base = islands(Work, 0.75, W);
		assert_eq!(Scaled.middle.height(), Base.middle.height());
		assert_eq!(Scaled.middle.width(), Base.middle.width());
		assert_eq!(Scaled.left.bottom, Scaled.middle.bottom);
		assert_eq!(Scaled.right.bottom, Scaled.middle.bottom);
		assert_eq!(Scaled.left.height(), px(SIDE_HEIGHT, 1.25));
		assert_eq!(Scaled.left.width(), px(W.left, 1.25));
		assert_eq!(Scaled.right.width(), px(W.right, 1.25));
		assert!(Scaled.left.height() > Scaled.middle.height(), "125% sides (60 px) exceed 75% middle (54 px)");
		let TallScaled = islands_sized(Work, 0.75, 1.25, W, true);
		assert_eq!(TallScaled.left.height(), px(SIDE_HEIGHT, 1.25));
		let TallGrown = islands_sized(Work, 1.0, 1.25, W, true);
		assert_eq!(TallGrown.left.height(), px(MIDDLE_HEIGHT, 1.0));
		let RightEdge = islands_sized_on_edge(Work, 0.75, 1.25, Widths { left: 120.0, middle: 400.0, right: 120.0 }, true, DockEdge::Right, false, None);
		assert_eq!(RightEdge.left.right, RightEdge.middle.right);
		assert_eq!(RightEdge.right.right, RightEdge.middle.right);
		assert_eq!(RightEdge.left.width(), px(MIDDLE_HEIGHT, 1.25));
		assert_eq!(RightEdge.right.width(), px(MIDDLE_HEIGHT, 1.25));
		assert_eq!(RightEdge.left.height(), px(120.0, 1.25));
		assert_eq!(RightEdge.right.height(), px(120.0, 1.25));
		assert!(RightEdge.left.bottom + px(MIN_GAP, 0.75) <= RightEdge.middle.top);
		assert!(RightEdge.middle.bottom + px(MIN_GAP, 0.75) <= RightEdge.right.top);
		let RightSmallerSides = islands_sized_on_edge(Work, 1.25, 0.75, Widths { left: 120.0, middle: 400.0, right: 120.0 }, true, DockEdge::Right, false, None);
		assert_eq!(RightSmallerSides.left.width(), px(MIDDLE_HEIGHT, 0.75));
		assert_eq!(RightSmallerSides.right.width(), px(MIDDLE_HEIGHT, 0.75));
		assert_eq!(RightSmallerSides.left.right, RightSmallerSides.middle.right);
		let Secondary = Rect::new(1920, 0, 1920 + 1366, 768);
		let Sec = islands_sized(Secondary, 0.85, 1.25, Widths { left: 260.0, middle: 500.0, right: 120.0 }, false);
		assert!(Sec.left.left >= Secondary.left && Sec.right.right <= Secondary.right);
		assert!(Sec.left.right + px(MIN_GAP, 0.85) <= Sec.middle.left);
		assert!(Sec.middle.right + px(MIN_GAP, 0.85) <= Sec.right.left);

	}
}
