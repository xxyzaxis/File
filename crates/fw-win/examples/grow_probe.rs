use fw_win::dock::grow::{self, Corner, Motion, Spec};
use fw_win::dock::hit;
use fw_win::dock::layout::{self, Rect, Widths};
use fw_win::dock::panel::{self, Side};
use fw_win::dock::{size, startpage};

fn main() {

	let A: Vec<f32> = std::env::args().skip(1).filter_map(|S| S.parse().ok()).collect();
	let (Dpi, Factor) = (A.first().copied().unwrap_or(1.0), A.get(1).copied().unwrap_or(1.0));
	let Work = Rect::new(0, 0, A.get(2).copied().unwrap_or(2560.0) as i32, A.get(3).copied().unwrap_or(1392.0) as i32);
	let Unit = size::unit(Dpi, Factor);
	let Islands = layout::islands(Work, Unit, Widths { left: 330.0, middle: 600.0, right: 280.0 });
	let Island = Islands.left;
	let PanelRect = panel::place(Island, (startpage::PANEL_W, startpage::PANEL_MAX_H), Dpi, Side::Left, Work);
	let Spec = Spec::new(Island, PanelRect, Corner::BottomLeft, layout::radius() * Unit, 8.0 * Dpi);
	println!("dpi {Dpi}, dock size {Factor}, unit {Unit}, work area {}x{}", Work.width(), Work.height());
	println!("island glass {Island:?}\npanel        {PanelRect:?}\ngrown glass  {:?} (the panel's window), corner fixed: {}", Spec.grown, Spec.corner_is_fixed());
	let RegionArea = |S: f32| {
		let F = Spec.at(S);
		let Parts = hit::parts(Spec.in_window(&F), F.radius, &[], Spec.grown.width(), Spec.grown.height());
		hit::bounds(&Parts).map_or(0, |B| B.width() * B.height())
	};
	for (Name, Opening) in [("opening", true), ("closing", false)] {
		let mut M = Motion::closed();
		if Opening {
			M.open(0, true);
		} else {
			M.open(0, false);
			M.close(1_000, true);
		}
		let T0 = if Opening { 0 } else { 1_000 };
		println!("{Name} ({} ms):", if Opening { grow::OPEN_MS } else { grow::CLOSE_MS });
		let Times: [u64; 4] = if Opening { [0, 60, 120, 220] } else { [0, 40, 80, 160] };
		for T in Times {
			let S = M.s_at(T0 + T);
			let F = Spec.at(S);
			println!(
				"  +{T:>3} ms  s {S:.3}  glass x {:>6.1} y {:>6.1} w {:>6.1} h {:>6.1}  radius {:>5.1}  content {:.2}  region {} px2",
				F.rect[0], F.rect[1], F.rect[2], F.rect[3], F.radius, F.content, RegionArea(S)
			);
		}
	}

}
