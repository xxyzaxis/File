use fw_win::dock::layout::{self, Rect, Widths, px};
use fw_win::dock::tray_order::{Dest, StableId, TrayOrder};
use fw_win::dock::tray_strip as ts;
use fw_win::dock::tray_tip as tip;

const ISLAND_WITHOUT_STRIP: f32 = 8.0 + 32.0 + 4.0 + 32.0 + 8.0 + 1.0 + 8.0 + 78.0 + 4.0 + 32.0 + 8.0;

fn main() {

	let Arg = |I: usize| std::env::args().nth(I);
	let Icons: usize = Arg(1).and_then(|A| A.parse().ok()).unwrap_or(6);
	let WorkW: i32 = Arg(2).and_then(|A| A.parse().ok()).unwrap_or(2560);
	let Scale: f32 = Arg(3).and_then(|A| A.parse().ok()).unwrap_or(1.0);
	let HideLast: usize = Arg(4).and_then(|A| A.parse().ok()).unwrap_or(0);

	let Ids: Vec<StableId> = (0..Icons).map(|I| StableId::from_program(&format!("C:\\Fake\\App{I}.exe"), I as u32)).collect();
	let mut Order = TrayOrder::new();
	for I in Icons.saturating_sub(HideLast)..Icons {
		Order.reorder(&Ids, I, Dest::Hidden, usize::MAX);
	}
	let Arr = Order.arrange(&Ids);
	let Limit = ts::strip_limit(WorkW as f32 / Scale);
	let Lay = ts::layout(&Arr.all, &Arr.hidden, Limit);
	println!("{Icons} icons, {HideLast} hidden by the user, work area {WorkW} px wide at {Scale} x: the strip block may be {Limit} px wide");
	println!("in the strip: {:?}   in the overflow: {:?}   chevron: {}", Lay.visible, Lay.overflow, Lay.chevron);
	println!("the strip adds {} px to the right island: {} -> {} px wide", Lay.extra_width(), ISLAND_WITHOUT_STRIP, ISLAND_WITHOUT_STRIP + Lay.extra_width());

	let Work = Rect::new(0, 0, WorkW, 1392);
	let Widths = Widths { left: 330.0, middle: 600.0, right: ISLAND_WITHOUT_STRIP + Lay.extra_width() };
	let Islands = layout::islands(Work, Scale, Widths);
	let Placements = layout::placements(&Islands, Rect::new(0, 0, WorkW, 1440), Scale, false);
	let (Glass, Window) = (Placements.right.glass, Placements.right.window);
	println!("right island: glass {Glass:?}  window {Window:?}");
	let [Ml, Mt, ..] = Placements.right.margins();
	println!("-- client coordinates of the right island's window (device px, origin at the window's top left)");
	for J in 0..Lay.visible.len() {
		let c = ts::cell_rect(Glass, Scale, J);
		println!("cell {J}: x {}..{}  y {}..{}  (centre {}, {})", c.left - Window.left, c.right - Window.left, c.top - Window.top, c.bottom - Window.top, (c.left + c.right) / 2 - Window.left, (c.top + c.bottom) / 2 - Window.top);
	}
	let Ch = ts::chevron_rect(Glass, Scale, Lay.visible.len());
	println!("chevron: x {}..{}  y {}..{}  (centre {}, {})", Ch.left - Window.left, Ch.right - Window.left, Ch.top - Window.top, Ch.bottom - Window.top, (Ch.left + Ch.right) / 2 - Window.left, (Ch.top + Ch.bottom) / 2 - Window.top);
	println!("(the window's margin to the glass is {Ml} px left, {Mt} px top)");

	let (Pw, Ph) = ts::ovf_size(Lay.overflow.len());
	let Panel = fw_win::dock::panel::place(Glass, (Pw, Ph), Scale, fw_win::dock::panel::Side::Right, Work);
	println!("-- overflow panel ({} cells in {:?} columns x rows): {Pw} x {Ph} logical px, on the screen {Panel:?}", Lay.overflow.len(), ts::ovf_dims(Lay.overflow.len()));
	for K in 0..Lay.overflow.len() {
		let [X, Y, W, H] = ts::ovf_cell(Lay.overflow.len(), K);
		println!("overflow cell {K}: panel client x {}..{}  y {}..{}", px(X, Scale), px(X + W, Scale), px(Y, Scale), px(Y + H, Scale));
	}

	if !Lay.visible.is_empty() {
		let c = ts::cell_rect(Glass, Scale, 0);
		let Size = tip::size(120.0, 1);
		let R = tip::rect((c.left + c.right) / 2, c.top, c.bottom, Size, Scale, Work);
		println!("-- a one-line tip of 120 px over cell 0: {Size:?} logical px, on the screen {R:?}");
	}

}
