use std::sync::Arc;

use gpui::*;

use super::look::Palette;

pub fn opacity(Pal: Palette, Cx: &App) -> Option<f32> {

	let On = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_icon_shadow);
	(On && Pal.mix > 0.01).then_some(Pal.mix)

}

pub fn of(Icon: &RenderImage) -> Option<Arc<RenderImage>> {

	let Size = Icon.size(0);
	let Data = Icon.as_bytes(0)?.to_vec();
	let Icon = fw_win::thumbs::Bgra { width: Size.width.0.max(0) as u32, height: Size.height.0.max(0) as u32, data: Data };
	super::icons::to_image(fw_win::dock::icon_shadow::shadow(&Icon))

}

pub fn layer(Shadow: Arc<RenderImage>, Opacity: f32) -> Img {

	let Side = Shadow.size(0).width.0.max(0) as u32;
	let Spill = fw_win::dock::icon_shadow::icon_side_of(Side).filter(|&Icon| Icon > 0).map_or(0.0, |Icon| (Side - Icon) as f32 / 2.0 / Icon as f32);
	gpui::img(Shadow).absolute().top(relative(-Spill)).left(relative(-Spill)).w(relative(1.0 + 2.0 * Spill)).h(relative(1.0 + 2.0 * Spill)).opacity(Opacity)

}
