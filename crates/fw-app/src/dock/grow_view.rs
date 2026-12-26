use gpui::*;

use super::grow_host::ViewFrame;
use super::look::Palette;

pub fn wash(G: &ViewFrame, Fill: Hsla) -> Div {
	div().absolute().left(px(G.wash[0])).top(px(G.wash[1])).w(px(G.wash[2])).h(px(G.wash[3])).rounded(px(G.wash_radius)).bg(Fill.opacity(G.wash_alpha))
}

pub fn hairline(G: &ViewFrame, Pal: Palette) -> Option<Div> {
	G.line_y.map(|Y| div().absolute().left(px(G.wash[0])).top(px(Y)).w(px(G.wash[2])).h(px(fw_win::dock::startpage::DIVIDER_H)).bg(Pal.separator().hsla()).opacity(G.content))
}

pub fn body(G: &ViewFrame, body: impl IntoElement) -> Div {
	div().absolute().left(px(G.area[0])).top(px(G.area[1])).w(px(G.area[2])).h(px(G.area[3])).opacity(G.content).child(body)
}
