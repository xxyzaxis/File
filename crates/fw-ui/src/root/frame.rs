use gpui::{
	Bounds, ContentMask, CursorStyle, Div, Edges, Hsla, InteractiveElement, MouseButton,
	ParentElement, Pixels, ResizeEdge, Styled, Tiling, Window, canvas, div, point, px,
};
use crate::tokens::{BORDER, frame::{INSET, RESIZE, shadow}};

fn margins(Tiled: Tiling, Width: Pixels) -> Edges<Pixels> {

	let Side = |Fixed| if Fixed { px(0.) } else { Width };
	Edges { top: Side(Tiled.top), bottom: Side(Tiled.bottom), left: Side(Tiled.left), right: Side(Tiled.right) }

}

fn handles(Bounds: Bounds<Pixels>, Tiled: Tiling) -> [Option<(ResizeEdge, Bounds<Pixels>)>; 8] {

	use ResizeEdge::*;
	let Tl = Bounds.origin;
	let Tr = point(Bounds.right(), Bounds.top());
	let Bl = point(Bounds.left(), Bounds.bottom());
	let Br = point(Bounds.right(), Bounds.bottom());
	let Band = |Edge, Start, End| (Edge, Bounds::from_corners(Start, End).dilate(RESIZE));
	[
		(!Tiled.top).then(|| Band(Top, Tl, Tr)),
		(!Tiled.bottom).then(|| Band(Bottom, Bl, Br)),
		(!Tiled.left).then(|| Band(Left, Tl, Bl)),
		(!Tiled.right).then(|| Band(Right, Tr, Br)),
		(!Tiled.top && !Tiled.left).then(|| Band(TopLeft, Tl, Tl)),
		(!Tiled.top && !Tiled.right).then(|| Band(TopRight, Tr, Tr)),
		(!Tiled.bottom && !Tiled.left).then(|| Band(BottomLeft, Bl, Bl)),
		(!Tiled.bottom && !Tiled.right).then(|| Band(BottomRight, Br, Br)),
	]

}

fn cursor(Edge: ResizeEdge) -> CursorStyle {

	use ResizeEdge::*;
	match Edge {
		Left | Right => CursorStyle::ResizeLeftRight,
		Top | Bottom => CursorStyle::ResizeUpDown,
		TopLeft | BottomRight => CursorStyle::ResizeUpLeftDownRight,
		TopRight | BottomLeft => CursorStyle::ResizeUpRightDownLeft,
	}

}

fn strips(Outer: Bounds<Pixels>, Inner: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {

	let Rect = |X, Y, Right, Bottom| Bounds::from_corners(point(X, Y), point(Right, Bottom));
	[
		Rect(Outer.left(), Outer.top(), Outer.right(), Inner.top()),
		Rect(Outer.left(), Inner.bottom(), Outer.right(), Outer.bottom()),
		Rect(Outer.left(), Inner.top(), Inner.left(), Inner.bottom()),
		Rect(Inner.right(), Inner.top(), Outer.right(), Inner.bottom()),
	]

}

pub(super) fn client(Surface: Div, Tiled: Tiling, Border: Hsla, window: &mut Window) -> Div {

	if window.client_inset() != Some(INSET) { window.set_client_inset(INSET); }
	let Gap = margins(Tiled, INSET);
	let Line = margins(Tiled, BORDER);
	let Surface = Surface.absolute().top(Gap.top).bottom(Gap.bottom).left(Gap.left).right(Gap.right)
		.border_t(Line.top).border_b(Line.bottom).border_l(Line.left).border_r(Line.right)
		.border_color(Border).overflow_hidden();
	let Root = div().size_full().child(Surface);
	if Tiled == Tiling::tiled() { return Root; }

	let Resize = window.is_resizable();
	let Frame = Bounds::from_corners(point(Gap.left, Gap.top),
		point(window.viewport_size().width - Gap.right, window.viewport_size().height - Gap.bottom));
	let Decoration = canvas(move |_, window, _| {
		Resize.then(|| handles(Frame, Tiled).map(|Zone| Zone.map(|(Edge, Rect)| {
			(cursor(Edge), window.insert_hitbox(Rect, Default::default()))
		})))
	}, move |Outer, Hits, window, _| {
		if !Tiled.is_tiled() {
			let Layers = shadow(window.is_window_active());
			for Bounds in strips(Outer, Frame) {
				window.with_content_mask(Some(ContentMask { bounds: Bounds }), |window| {
					window.paint_drop_shadows(Frame, Default::default(), &Layers);
				});
			}
		}
		if let Some(Hits) = Hits {
			for (Style, Hit) in Hits.into_iter().flatten() {
				window.set_cursor_style(Style, &Hit);
			}
		}
	}).absolute().inset_0();
	let Root = Root.child(Decoration);
	if !Resize { return Root; }
	Root.on_mouse_down(MouseButton::Left, move |Event, window, Cx| {
		if let Some((Edge, _)) = handles(Frame, Tiled).into_iter().rev().flatten().find(|(_, R)| R.contains(&Event.position)) {
			Cx.stop_active_drag(window);
			Cx.stop_propagation();
			window.start_window_resize(Edge);
		}
	})

}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::size;

	#[test]
	fn tiled_sides_lose_their_gap_border_and_corner_handles() {

		let Tiled = Tiling { left: true, ..Default::default() };
		for Width in [INSET, BORDER] {
			assert_eq!(margins(Tiled, Width), Edges { left: px(0.), ..Edges::all(Width) });
		}
		let Rect = Bounds::new(point(px(0.), INSET), size(px(300.), px(200.)));
		let Hit = |X, Y| handles(Rect, Tiled).into_iter().rev().flatten()
			.find(|(_, R)| R.contains(&point(px(X), px(Y)))).map(|(Edge, _)| Edge);
		assert_eq!(Hit(0., 40.), None);
		assert_eq!(Hit(0., 20.), Some(ResizeEdge::Top));
		assert_eq!(Hit(302., 18.), Some(ResizeEdge::TopRight));
		assert_eq!(Hit(298., 100.), Some(ResizeEdge::Right));
		assert_eq!(Hit(300., 10.), None);
		assert!(handles(Rect, Tiling::tiled()).into_iter().all(|zone| zone.is_none()));

	}

	#[test]
	fn shadow_covers_only_the_margin_once() {

		let Outer = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(200.)));
		let Inner = Outer.inset(INSET);
		let Area = |B: Bounds<Pixels>| f32::from(B.size.width) * f32::from(B.size.height);
		let Bands = strips(Outer, Inner);
		for (I, Band) in Bands.iter().enumerate() {
			assert!(!Band.intersects(&Inner));
			assert!(Bands[..I].iter().all(|other| !Band.intersects(other)));
		}
		assert_eq!(Bands.into_iter().map(Area).sum::<f32>(), Area(Outer) - Area(Inner));

	}
}
