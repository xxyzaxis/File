use std::time::{Duration, Instant};

use fw_win::dock::layout::{self, Rect, Widths};
use fw_win::dock::size::unit;
use fw_win::dock::size_live::{self as live, Act, File, Live, Msg, Outbox};

fn main() {

	let Work = Rect::new(0, 0, 1920, 1032);
	let Widths = Widths { left: 330.0, middle: layout::middle_width(&[44.0; 8], 1), right: 280.0 };
	println!("== the 16 positions (1920 x 1080 at 100 %, work area 1920 x 1032) ==");
	for Pos in 0..=live::POSITIONS {
		let Pm = live::at_position(Pos);
		let U = unit(1.0, live::factor(Pm));
		let I = layout::islands(Work, U, Widths);
		println!(
			"pos {Pos:2}  {Pm:4}  {:>5} / {:<5}  unit {U:.4}  middle {} x {}  side {} x {}  reserved band {} px",
			live::percent_text(Pm, true),
			live::percent_text(Pm, false),
			I.middle.width(),
			I.middle.height(),
			I.left.width(),
			I.left.height(),
			layout::reserved_thickness(U)
		);
	}

	println!("\n== reading values ==");
	for Name in ["small", "medium", "large", "xlarge", "gigantic"] {
		println!("name {Name:>9} -> {:?}", live::from_legacy_name(Name));
	}
	for V in [1.0, 1.25, 1.23, 0.75, 1.5, 0.7, 0.0, -3.0, 2.0, 1e300, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
		println!("number {V:>10e} -> {}", live::from_number(V));
	}

	println!("\n== a drag: 0.75 -> 1.5 -> 1.0 over one second, an event every {{1, 4}} ms, released at the end ==");
	for Every in [1u64, 4] {
		let T0 = Instant::now();
		let mut l = Live::new(live::DEFAULT);
		let (Layouts, Settles) = (std::cell::Cell::new(0u32), std::cell::Cell::new(0u32));
		let (mut Events, mut Stamp) = (0u32, 0u64);
		let mut Order: Vec<&'static str> = Vec::new();
		let mut Due: Option<Instant> = None;
		let mut Outbox = Outbox::new();
		let mut Written = 0u32;
		let Run = |out: live::Out, Order: &mut Vec<&'static str>, Due: &mut Option<Instant>, Now: Instant| {
			for act in out.acts {
				match act {
					Act::Layout(_) => {
						Layouts.set(Layouts.get() + 1);
						Order.push("L");
					}
					Act::Settle(_) => {
						Settles.set(Settles.get() + 1);
						Order.push("S");
					}
				}
			}
			if let Some(W) = out.wake {
				let At = Now + W;
				*Due = Some(Due.map_or(At, |D| D.min(At)));
			}
		};
		let mut Ms = 0u64;
		while Ms < 1000 {
			let Now = T0 + Duration::from_millis(Ms);
			if Due.is_some_and(|D| D <= Now) {
				Due = None;
				Run(l.tick(Now), &mut Order, &mut Due, Now);
			}
			let Pm = if Ms < 333 { 1000 - (250 * Ms / 333) } else if Ms < 666 { 750 + (750 * (Ms - 333) / 333) } else { 1500 - (500 * (Ms - 666) / 334) };
			Stamp += 1;
			Events += 1;
			let M = Msg { stamp: Stamp, permille: live::clamp(Pm as u16), released: false };
			Outbox.push(M);
			if Ms.is_multiple_of(8) {
				while Outbox.pop().is_some() {
					Written += 1;
				}
			}
			Run(l.message(Now, M), &mut Order, &mut Due, Now);
			Ms += Every;
		}
		let End = T0 + Duration::from_millis(1000);
		let LayoutsWhileDragging = Layouts.get();        Stamp += 1;
		Outbox.push(Msg { stamp: Stamp, permille: 1000, released: true });
		while Outbox.pop().is_some() {
			Written += 1;
		}
		Run(l.message(End, Msg { stamp: Stamp, permille: 1000, released: true }), &mut Order, &mut Due, End);
		let Settles = Settles.get();
		println!(
			"every {Every} ms: {Events} pointer events -> {LayoutsWhileDragging} layouts while dragging (one a frame at most: {} in 1000 ms), then at the release {} more, {Settles} settle (reserved band + icons), the last acts in order: {:?}, pipe writes ~{Written}",            1000 / live::FRAME.as_millis() + 1,
			Layouts.get() - LayoutsWhileDragging,
			&Order[Order.len().saturating_sub(3)..]
		);
	}

	println!("\n== a drag that is never released: the rest check settles it after {} ms ==", live::IDLE.as_millis());
	let T0 = Instant::now();
	let mut l = Live::new(live::DEFAULT);
	let mut out = l.message(T0, Msg { stamp: 1, permille: 1300, released: false });
	let mut Now = T0;
	let mut Log = vec![format!("t+0: {:?}", out.acts)];
	while let Some(W) = out.wake {
		Now += W;
		out = l.tick(Now);
		Log.push(format!("t+{}: {:?}", (Now - T0).as_millis(), out.acts));
	}
	println!("{}", Log.join("   "));

	println!("\n== the settings file read during and after a drag (it may hold an earlier step) ==");
	let mut l = Live::new(live::DEFAULT);
	let T0 = Instant::now();
	l.message(T0, Msg { stamp: 1, permille: 1300, released: true });
	for After in [100u64, 1000, 1499, 1500, 4000] {
		let mut Copy = Live::new(live::DEFAULT);
		Copy.message(T0, Msg { stamp: 1, permille: 1300, released: true });
		let V = Copy.file(T0 + Duration::from_millis(After), 1100);
		println!("file says 1100, {After:4} ms after the release: {}", match V {
			File::Keep { .. } => "kept the slider's 1300".to_string(),
			File::Take { settle } => format!("took the file's 1100 (settle: {settle})"),
		});
	}
	println!("\nout of order: a step stamped 1 after a release stamped 2 -> {:?}", {
		let mut l = Live::new(live::DEFAULT);
		l.message(T0, Msg { stamp: 2, permille: 1300, released: true });
		l.message(T0, Msg { stamp: 1, permille: 900, released: false })
	});
	println!("wire: {:?} -> {:?}", live::message(Msg { stamp: 7, permille: 1250, released: true }), live::parse_message("size 7 1250 1"));

}
