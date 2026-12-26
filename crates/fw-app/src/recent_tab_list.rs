use std::sync::Arc;

use gpui::*;
use fw_ui::{FluentBuilder as _, Icon, IconName as L, h_flex, tokens::icon, v_flex};

use crate::theme::{self, Palette};

pub const WAIT_MS: u64 = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comes {
	Never,
	Soon,
	Now,
}

pub fn comes(Tabs: usize, Held: bool, Again: bool) -> Comes {
	if !Held || Tabs <= 2 {
		Comes::Never
	} else if Again {
		Comes::Now
	} else {
		Comes::Soon
	}
}

pub struct RecentTabList {
	pub up: bool,
	pub scroll: ScrollHandle,
	pub scrolled_to: Option<usize>,
	pub _wait: Option<Task<()>>,
}

pub struct Row {
	pub icon: L,
	pub picture: Option<Arc<RenderImage>>,
	pub windows_home: bool,
	pub name: SharedString,
	pub place: SharedString,
	pub pick: Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>,
}

pub fn width(ViewportW: f32) -> f32 {
	460.0f32.min(ViewportW - 32.).max(0.)
}

fn text_room(PanelW: f32) -> f32 {
	(PanelW - 2. * (1. + 8.0f32 + 12.0f32) - f32::from(icon::SM) - 2. * 12.0f32).max(0.)
}

pub fn place_room(PanelW: f32, NameW: f32) -> f32 {

	let Room = text_room(PanelW);
	Room - NameW.min(Room * 0.6f32)

}

pub fn wheel(Scroll: &ScrollHandle) -> AnyElement {

	let Scroll = Scroll.clone();
	canvas(
		|_, _, _| {},
		move |_, _, Window, _| {
			let View = Window.current_view();
			Window.on_mouse_event(move |Ev: &ScrollEvent, Phase, Window, Cx| {
				if Phase != DispatchPhase::Capture || !Scroll.bounds().dilate(px(8.0f32 + 1.)).contains(&Ev.position) {
					return;
				}
				let D = Ev.delta.pixel_delta(Window.line_height());
				let By = if D.y != px(0.) { D.y } else { D.x };
				let Y = (Scroll.offset().y + By).clamp(-Scroll.max_offset().y, px(0.));
				Scroll.set_offset(point(px(0.), Y));
				Cx.stop_propagation();
				Cx.notify(View);
			});
		},
	)
	.absolute()
	.size_0()
	.into_any_element()

}

pub fn panel(Rows: Vec<Row>, Front: usize, Scroll: &ScrollHandle, Viewport: Size<Pixels>, P: &Palette) -> AnyElement {

	let W = width(f32::from(Viewport.width));
	let NameMax = text_room(W) * 0.6f32;
	let MostH = (12usize as f32 * (34.0f32 + 2.0f32) - 2.0f32).min(f32::from(Viewport.height) - 64.).max(34.0f32);
	let mut List = v_flex().id("recent-tabs").gap(px(2.0f32)).max_h(px(MostH)).overflow_y_scroll().track_scroll(Scroll);
	for (I, Row) in Rows.into_iter().enumerate() {
		let Sel = I == Front;
		let HasPlace = !Row.place.is_empty();
		List = List.child(
			h_flex()
				.id(("recent-tab", I))
				.h(px(34.0f32))
				.flex_shrink_0()
				.px(px(12.0f32))
				.gap(px(12.0f32))
				.items_center()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.cursor_pointer()
				.when(Sel, |D| D.bg(P.selection))
				.when(!Sel, |D| D.hover(|S| S.bg(P.hover)))
				.on_mouse_down(MouseButton::Left, Row.pick)
				.child(match Row.picture {
					Some(Image) => img(Image).size(icon::SM).flex_shrink_0().into_any_element(),
					None if Row.windows_home => crate::icons::windows_home_icon(icon::SM),
					None => Icon::new(Row.icon).size(icon::SM).text_color(if Sel { P.accent } else { P.text_secondary }).into_any_element(),
				})
				.child(
					div()
						.min_w_0()
						.overflow_hidden()
						.text_ellipsis()
						.whitespace_nowrap()
						.map(|D| if HasPlace { D.flex_shrink_0().max_w(px(NameMax)) } else { D.flex_1() })
						.child(Row.name),
				)
				.when(HasPlace, |D| {
					D.child(
						div()
							.flex_1()
							.min_w_0()
							.overflow_hidden()
							.text_ellipsis()
							.whitespace_nowrap()
							.text_right()
							.text_xs()
							.text_color(P.text_tertiary)
							.child(Row.place),
					)
				}),
		);
	}
	div()
		.absolute()
		.inset_0()
		.flex()
		.items_center()
		.justify_center()
		.child(
			v_flex().w(px(W)).p(px(8.0f32)).rounded(theme::RADIUS).bg(P.card_bg).border_1().border_color(P.border).shadow_lg().occlude().child(List),
		)
		.into_any_element()

}

#[cfg(test)]
mod tests {
	use super::{Comes, comes, place_room, width};

	#[test]
	fn the_list_waits_at_the_first_press_and_is_there_at_the_second() {

		assert_eq!(comes(5, true, false), Comes::Soon);
		assert_eq!(comes(5, true, true), Comes::Now);
		assert_eq!(comes(3, true, true), Comes::Now);

	}

	#[test]
	fn there_is_no_list_with_two_tabs_or_with_no_key_held() {
		for Again in [false, true] {
			assert_eq!(comes(2, true, Again), Comes::Never);
			assert_eq!(comes(1, true, Again), Comes::Never);
			assert_eq!(comes(9, false, Again), Comes::Never, "nothing would take it away again");
		}
	}

	#[test]
	fn a_place_has_the_room_a_short_name_leaves_and_never_less_than_its_share() {

		let Room = 460. - 2. * (1. + 8. + 12.) - 14. - 2. * 12.;
		assert_eq!(place_room(460., 50.), Room - 50.);
		assert!((place_room(460., 5000.) - Room * 0.4).abs() < 0.01, "a long name does not push the place out");
		assert_eq!(place_room(20., 50.), 0., "a window too small for anything asks for no less than nothing");
		assert_eq!((width(1200.), width(300.), width(10.)), (460., 268., 0.));

	}
}
