use fw_win::dock::empty_spot;
use fw_win::dock::hover::{Slot, slot_spans};
use fw_win::dock::layout::{self, ICON_REST, MIDDLE_HEIGHT, Rect, radius, Widths};
use fw_win::dock::size::{self, DockSize};

fn main() {

	let Monitor = Rect::new(0, 0, 1920, 1080);
	let Work = Rect::new(0, 0, 1920, 1032);
	let (LeftUnits, RightUnits) = (276.0, 215.0);
	let MiddleUnits = layout::middle_width(&[ICON_REST; 8], 1);
	let Widths = Widths { left: LeftUnits, middle: MiddleUnits, right: RightUnits };
	let mut Slots = vec![Slot::Icon; 6];
	Slots.push(Slot::Separator);
	Slots.extend([Slot::Icon; 2]);
	let Spans = slot_spans(&Slots, &[ICON_REST; 8]);

	for S in DockSize::ALL {
		let Unit = size::unit(1.0, S.factor());
		let Islands = layout::islands(Work, Unit, Widths);
		let P = layout::placements(&Islands, Monitor, Unit, false);
		println!("== {S:?} (factor {}, unit {Unit}) ==", S.factor());
		for (Name, Pl) in [("left  ", P.left), ("middle", P.middle), ("right ", P.right)] {
			let M = Pl.margins();
			println!(
				"{Name}: glass {:?} ({} x {})  window {:?}  client {} x {}  margins l{} t{} r{} b{}",
				Pl.glass,
				Pl.glass.width(),
				Pl.glass.height(),
				Pl.window,
				Pl.window.width(),
				Pl.window.height(),
				M[0],
				M[1],
				M[2],
				M[3]
			);
		}
		println!("growth room each side: {} px; band reserved above the taskbar: {} px", layout::growth_room(&Islands, Unit), layout::reserved_thickness(Unit));
		let Centre = |I: usize| P.middle.glass.left as f32 + (Spans[I].0 + Spans[I].1 / 2.0) * Unit;
		println!("rest centres of icons 0..2 (screen x): {:.1} {:.1} {:.1}", Centre(0), Centre(1), Centre(2));

		let GapX = (Spans[0].0 + Spans[0].1 + Spans[1].0) / 2.0;
		let GlassLocal = [0.0, 0.0, P.middle.glass.width() as f32, P.middle.glass.height() as f32];
		let Local = (GapX * Unit, GlassLocal[3] / 2.0);
		let Boxes: Vec<[f32; 4]> = Slots
			.iter()
			.zip(&Spans)
			.filter(|(Sl, _)| **Sl == Slot::Icon)
			.map(|(_, &(X, W))| [X * Unit, (MIDDLE_HEIGHT - 12.0 - W) * Unit, W * Unit, W * Unit])
			.collect();
		let Empty = empty_spot::is_empty(GlassLocal, radius() * Unit, &Boxes, Local);
		let [Ml, Mt, ..] = P.middle.margins();
		let Client = (Ml as f32 + Local.0, Mt as f32 + Local.1);
		let Screen = (P.middle.glass.left as f32 + Local.0, P.middle.glass.top as f32 + Local.1);
		println!("empty spot of the middle island: client ({:.1}, {:.1}), screen ({:.1}, {:.1}), is_empty = {Empty}", Client.0, Client.1, Screen.0, Screen.1);
		println!();
	}

}
