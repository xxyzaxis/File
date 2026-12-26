use gpui::*;

use crate::settings::Settings;
#[cfg(any(windows, test))]
use crate::settings::SnowConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Season {
	pub first: (i32, u32, u32),
	pub last: (i32, u32, u32),
}

impl Season {
	pub fn holds(&self, Date: chrono::NaiveDate) -> bool {

		let Day = |(Y, M, D): (i32, u32, u32)| chrono::NaiveDate::from_ymd_opt(Y, M, D);
		matches!((Day(self.first), Day(self.last)), (Some(a), Some(b)) if a <= Date && Date <= b)

	}
}

pub const SEASON: Option<Season> = Some(Season { first: (2026, 12, 10), last: (2027, 1, 7) });

pub fn season_now() -> Option<Season> {
	SEASON.filter(|S| S.holds(chrono::Local::now().date_naive()))
}

pub fn on(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|S| S.seasonal_decor) && season_now().is_some()
}

#[cfg(any(windows, test))]
pub fn dock_decorated(S: &Settings) -> bool {
	S.seasonal_decor && !S.seasonal_decor_no_dock
}

#[cfg(windows)]
pub fn desktop_snow_on(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|S| S.seasonal_desktop_snow) && season_now().is_some()
}

#[cfg(windows)]
pub fn on_dock(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(dock_decorated) && season_now().is_some()
}

#[cfg(windows)]
pub fn snow_cap(Glass: Option<[f32; 4]>, Radius: f32, Dark: bool) -> AnyElement {
	canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			let (Ox, Oy) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			let [Gx, Gy, Gw, Gh] = Glass.unwrap_or([0.0, 0.0, f32::from(Bounds.size.width), f32::from(Bounds.size.height)]);
			let Some((Top, Bottom)) = snow_outline(Gw, Gh, Radius) else { return };
			let At = |P: &(f32, f32), Dy: f32| point(px(Ox + Gx + P.0), px(Oy + Gy + P.1 + Dy));
			let Shade: Vec<Point<Pixels>> = Top.iter().map(|P| At(P, 0.0)).chain(Bottom.iter().rev().map(|P| At(P, 1.3))).collect();
			let Body: Vec<Point<Pixels>> = Top.iter().map(|P| At(P, 0.0)).chain(Bottom.iter().rev().map(|P| At(P, 0.0))).collect();
			let ShadeColour = if Dark { hsla(210. / 360., 0.30, 0.78, 0.32) } else { hsla(212. / 360., 0.32, 0.58, 0.38) };
			if let Some(Path) = fill(&Shade) {
				Window.paint_path(Path, ShadeColour);
			}
			if let Some(Path) = fill(&Body) {
				Window.paint_path(Path, hsla(200. / 360., 0.30, 0.985, if Dark { 0.90 } else { 0.96 }));
			}
			let Deep = |T: &(f32, f32), B: &(f32, f32)| ((B.0 - T.0).powi(2) + (B.1 - T.1).powi(2)).sqrt() > 1.6;
			let Crest: Vec<Point<Pixels>> = Top.iter().zip(&Bottom).filter(|(T, B)| Deep(T, B)).map(|(T, _)| At(T, 0.4)).collect();
			if let Some(Path) = stroke(&Crest, 0.8) {
				Window.paint_path(Path, hsla(0., 0., 1., 0.85));
			}
		},
	)
	.absolute()
	.left(px(0.))
	.top(px(0.))
	.size_full()
	.into_any_element()
}

#[cfg(any(windows, test))]
pub fn snow_outline(W: f32, H: f32, Radius: f32) -> Option<(Vec<(f32, f32)>, Vec<(f32, f32)>)> {

	if W < 24.0 || H < 12.0 {
		return None;
	}
	let R = Radius.clamp(0.0, (W.min(H) / 2.0).max(0.0));
	let Depth = (H * 0.09).clamp(2.5, 5.5);
	let Centre = W / 2.0;
	let mut Top: Vec<(f32, f32)> = Vec::new();
	let mut Inward: Vec<(f32, f32)> = Vec::new();
	let Corner = |Cx: f32, A0: f32, A1: f32, Top: &mut Vec<(f32, f32)>, Inward: &mut Vec<(f32, f32)>| {
		let Steps = ((A1 - A0).abs() * R / 2.0).ceil().max(2.0) as usize;
		for K in 0..=Steps {
			let A = (A0 + (A1 - A0) * K as f32 / Steps as f32).to_radians();
			Top.push((Cx + R * A.cos(), R + R * A.sin()));
			Inward.push((-A.cos(), -A.sin()));
		}
	};
	if R > 0.5 {
		Corner(R, 205.0, 270.0, &mut Top, &mut Inward);
	}
	let (X0, X1) = (R, W - R);
	let mut X = X0;
	while X < X1 {
		Top.push((X, 0.0));
		Inward.push((0.0, 1.0));
		X += 2.0;
	}
	Top.push((X1, 0.0));
	Inward.push((0.0, 1.0));
	if R > 0.5 {
		Corner(W - R, 270.0, 335.0, &mut Top, &mut Inward);
	}
	let First = Top.first().map_or(0.0, |P| P.0);
	let Last = Top.last().map_or(W, |P| P.0);
	let Span = (Last - First).max(1.0);
	let Bottom = Top
		.iter()
		.zip(&Inward)
		.map(|(&(X, Y), &(Nx, Ny))| {
			let D = X - Centre;
			let Lumps = 0.78 + 0.16 * (D * 0.11 + 0.7).sin() + 0.10 * (D * 0.27 + 2.1).sin();
			let Drips = drip(D);
			let U = ((X - First) / Span).clamp(0.0, 1.0);
			let Ends = smoothstep((U / 0.16).min((1.0 - U) / 0.16).clamp(0.0, 1.0));
			let T = (Depth * Lumps + Drips) * Ends;
			(X + Nx * T, Y + Ny * T)
		})
		.collect();
	Some((Top, Bottom))

}

#[cfg(windows)]
pub fn snow_strip(Dark: bool) -> AnyElement {
	canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			let (Ox, Oy) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			let W = f32::from(Bounds.size.width);
			let (Top, Bottom) = flat_outline(W);
			let At = |P: &(f32, f32), Dy: f32| point(px(Ox + P.0), px(Oy + P.1 + Dy));
			let Shade: Vec<Point<Pixels>> = Top.iter().map(|P| At(P, 0.0)).chain(Bottom.iter().rev().map(|P| At(P, 1.3))).collect();
			let Body: Vec<Point<Pixels>> = Top.iter().map(|P| At(P, 0.0)).chain(Bottom.iter().rev().map(|P| At(P, 0.0))).collect();
			let ShadeColour = if Dark { hsla(210. / 360., 0.30, 0.78, 0.32) } else { hsla(212. / 360., 0.32, 0.58, 0.38) };
			if let Some(Path) = fill(&Shade) {
				Window.paint_path(Path, ShadeColour);
			}
			if let Some(Path) = fill(&Body) {
				Window.paint_path(Path, hsla(200. / 360., 0.30, 0.985, if Dark { 0.90 } else { 0.96 }));
			}
			let Crest: Vec<Point<Pixels>> = Top.iter().map(|P| At(P, 0.4)).collect();
			if let Some(Path) = stroke(&Crest, 0.8) {
				Window.paint_path(Path, hsla(0., 0., 1., 0.85));
			}
		},
	)
	.absolute()
	.left(px(0.))
	.top(px(0.))
	.size_full()
	.into_any_element()
}

#[cfg(any(windows, test))]
pub fn flat_outline(W: f32) -> (Vec<(f32, f32)>, Vec<(f32, f32)>) {

	let Depth = 4.0;
	let Centre = W / 2.0;
	let mut Top = Vec::new();
	let mut X = 0.0;
	while X < W {
		Top.push((X, 0.0));
		X += 2.0;
	}
	Top.push((W, 0.0));
	let Bottom = Top
		.iter()
		.map(|&(X, _)| {
			let D = X - Centre;
			(X, Depth * (0.78 + 0.16 * (D * 0.11 + 0.7).sin() + 0.10 * (D * 0.27 + 2.1).sin()) + drip(D.rem_euclid(420.0) - 210.0))
		})
		.collect();
	(Top, Bottom)

}

#[cfg(windows)]
pub fn snow_on_square(X: f32, Y: f32, Side: f32, Dark: bool) -> AnyElement {

	let Over = (Side * 0.07).max(0.6);
	let Rise = (Side * 0.32).max(1.6);
	let White = hsla(200. / 360., 0.30, 0.99, 0.97);
	let Shade = if Dark { hsla(210. / 360., 0.30, 0.78, 0.45) } else { hsla(212. / 360., 0.32, 0.55, 0.55) };
	let Drip = (Side * 0.16).max(1.0);
	div()
		.absolute()
		.left(px(0.))
		.top(px(0.))
		.size_full()
		.child(div().absolute().left(px(X - Over)).top(px(Y - Rise + 0.9)).w(px(Side + 2.0 * Over)).h(px(Rise + 0.4)).rounded_t(px(Rise)).rounded_b(px(Over)).bg(Shade))
		.child(div().absolute().left(px(X - Over)).top(px(Y - Rise)).w(px(Side + 2.0 * Over)).h(px(Rise + 0.5)).rounded_t(px(Rise)).rounded_b(px(Over)).bg(White))
		.child(div().absolute().left(px(X + Side * 0.24)).top(px(Y)).w(px(Drip * 0.8)).h(px(Drip)).rounded_b(px(Drip * 0.4)).bg(White))
		.child(div().absolute().left(px(X + Side * 0.68)).top(px(Y)).w(px(Drip * 0.6)).h(px(Drip * 0.7)).rounded_b(px(Drip * 0.3)).bg(White))
		.into_any_element()

}

#[cfg(any(windows, test))]
fn drip(D: f32) -> f32 {

	const AT: [f32; 8] = [-118.0, -71.0, -34.0, 9.0, 47.0, 96.0, 141.0, 190.0];
	const DEEP: [f32; 8] = [1.6, 2.4, 1.1, 1.9, 2.2, 1.3, 2.0, 1.5];
	AT.iter().zip(DEEP).map(|(&C, Deep)| Deep * (-((D - C) / 3.2).powi(2)).exp()).sum()

}

#[cfg(any(windows, test))]
fn smoothstep(T: f32) -> f32 {
	T * T * (3.0 - 2.0 * T)
}

fn fill(Points: &[Point<Pixels>]) -> Option<Path> {

	let mut B = PathBuilder::fill();
	B.add_polygon(Points, true);
	B.build().ok()

}

#[cfg(windows)]
fn stroke(Points: &[Point<Pixels>], Width: f32) -> Option<Path> {

	if Points.len() < 2 {
		return None;
	}
	let mut B = PathBuilder::stroke(px(Width));
	B.add_polygon(Points, false);
	B.build().ok()

}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(any(windows, test))]
pub struct Flake {
	pub x: f32,
	pub y: f32,
	pub r: f32,
	pub a: f32,
}

#[cfg(any(windows, test))]
pub fn flakes(W: f32, H: f32, Snow: SnowConfig, T: f32) -> Vec<Flake> {

	if W < 8.0 || H < 8.0 {
		return Vec::new();
	}
	let Snow = Snow.clamped();
	let Count = ((f32::from(Snow.amount) * (W * H) / (1920.0 * 1080.0)).round() as usize).clamp(12, 320);
	(0..Count)
		.map(|I| {
			let mut Seed = 0x9E37_79B9u32 ^ (I as u32).wrapping_mul(0x85EB_CA6B);
			let mut Next = move || {
				Seed ^= Seed << 13;
				Seed ^= Seed >> 17;
				Seed ^= Seed << 5;
				(Seed % 10_000) as f32 / 10_000.0
			};
			let Lane = Next();
			let Start = Next();
			let Depth = Next();
			let Phase = Next() * std::f32::consts::TAU;
			let R = (1.5 + Depth * 3.5) * f32::from(Snow.size) / 100.0;
			let Fall = (26.0 + Depth * 46.0) * f32::from(Snow.speed) / 100.0;
			let Y = (Start * (H + 24.0) + Fall * T).rem_euclid(H + 24.0) - 12.0;
			let Sway = (T * (0.35 + Depth * 0.4) + Phase).sin() * (6.0 + Depth * 14.0) * f32::from(Snow.sway) / 100.0;
			let Drift = T * 4.0;
			let X = (Lane * (W + 40.0) + Sway + Drift).rem_euclid(W + 40.0) - 20.0;
			Flake { x: X, y: Y, r: R, a: 0.45 + Depth * 0.50 }
		})
		.collect()

}

#[cfg(windows)]
pub fn falling_snow(Snow: SnowConfig, T: f32) -> AnyElement {
	canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			let (Ox, Oy) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			let (W, H) = (f32::from(Bounds.size.width), f32::from(Bounds.size.height));
			for F in flakes(W, H, Snow, T) {
				let mut Disc = |R: f32, A: f32| {
					let B = Bounds::new(point(px(Ox + F.x - R), px(Oy + F.y - R)), size(px(R * 2.0), px(R * 2.0)));
					Window.paint_quad(gpui::fill(B, hsla(205. / 360., 0.25, 0.99, A)).corner_radii(px(R)));
				};
				Disc(F.r * 1.9, F.a * 0.16);
				Disc(F.r, F.a);
			}
		},
	)
	.absolute()
	.left(px(0.))
	.top(px(0.))
	.size_full()
	.into_any_element()
}

pub fn frost(Radius: f32, Dark: bool) -> AnyElement {
	frost_corners(Radius, Radius, Dark)
}

pub fn frost_corners(Top: f32, Bottom: f32, Dark: bool) -> AnyElement {

	let Ice = if Dark { hsla(198. / 360., 0.45, 0.86, 0.18) } else { hsla(200. / 360., 0.55, 0.97, 0.75) };
	let Sheet = |Angle: f32| {
		div()
			.absolute()
			.inset_0()
			.rounded_t(px(Top))
			.rounded_b(px(Bottom))
			.bg(linear_gradient(Angle, linear_color_stop(Ice, 0.0), linear_color_stop(Ice.opacity(0.0), 0.36)))
	};
	let Grain = if Dark { hsla(195. / 360., 0.40, 0.95, 1.0) } else { hsla(204. / 360., 0.35, 0.62, 1.0) };
	let Strength = if Dark { 0.60 } else { 0.50 };
	div()
		.absolute()
		.inset_0()
		.child(Sheet(90.))
		.child(Sheet(270.))
		.child(
			canvas(
				|_, _, _| {},
				move |Bounds, _, Window, _| {
					let (Ox, Oy) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
					let (W, H) = (f32::from(Bounds.size.width), f32::from(Bounds.size.height));
					for (X, Y, R, A) in grains(W, H, Top, Bottom) {
						let mut Pts = Vec::with_capacity(6);
						for K in 0..6 {
							let T = (K as f32 * 60.0).to_radians();
							Pts.push(point(px(Ox + X + T.cos() * R), px(Oy + Y + T.sin() * R)));
						}
						if let Some(Path) = fill(&Pts) {
							Window.paint_path(Path, Grain.opacity(Strength * A));
						}
					}
				},
			)
			.absolute()
			.inset_0(),
		)
		.into_any_element()

}

pub fn grains(W: f32, H: f32, Top: f32, Bottom: f32) -> Vec<(f32, f32, f32, f32)> {

	if W < 8.0 || H < 8.0 {
		return Vec::new();
	}
	let mut Seed: u32 = 0x9E37_79B9;
	let mut Next = move || {
		Seed ^= Seed << 13;
		Seed ^= Seed >> 17;
		Seed ^= Seed << 5;
		(Seed % 10_000) as f32 / 10_000.0
	};
	let Depth = (2.5 * H).min(W * 0.45);
	let mut Out = Vec::new();
	for End in 0..2 {
		for _ in 0..70 {
			let D = Next().powf(2.2) * Depth;
			let Y = 1.5 + Next() * (H - 3.0);
			let X = if End == 0 { D + 1.0 } else { W - D - 1.0 };
			if !in_field(X, Y, W, H, Top, Bottom) {
				continue;
			}
			let Fade = 1.0 - D / Depth;
			let Size = 0.35 + Next() * 0.75;
			Out.push((X, Y, Size, Fade * (0.35 + 0.65 * Next())));
		}
	}
	Out

}

fn in_field(X: f32, Y: f32, W: f32, H: f32, Top: f32, Bottom: f32) -> bool {

	let R = if Y < H / 2.0 { Top } else { Bottom }.min(H / 2.0).min(W / 2.0);
	let Cx = X.clamp(R, W - R);
	let Cy = Y.clamp(R, H - R);
	(X - Cx).powi(2) + (Y - Cy).powi(2) <= (R - 1.0).max(0.0).powi(2) + 0.01 || (X >= R && X <= W - R && Y >= 1.0 && Y <= H - 1.0)

}

#[cfg(test)]
mod tests {
	use super::{Season, flakes, snow_outline};
	use crate::settings::SnowConfig;

	#[test]
	fn the_dock_can_be_left_undecorated_while_the_windows_keep_their_frost() {

		let mut S = crate::settings::Settings { seasonal_decor: true, ..Default::default() };
		assert!(!S.seasonal_decor_no_dock);
		assert!(super::dock_decorated(&S));
		S.seasonal_decor_no_dock = true;
		assert!(!super::dock_decorated(&S));
		assert!(S.seasonal_decor);
		S.seasonal_decor = false;
		assert!(!super::dock_decorated(&S));
		S.seasonal_decor_no_dock = false;
		assert!(!super::dock_decorated(&S));

	}

	#[test]
	fn the_falling_snow_falls_wraps_and_stays_in_bounds() {

		let (W, H) = (1920.0, 1080.0);
		let Snow = SnowConfig::default();
		let Now = flakes(W, H, Snow, 10.0);
		assert_eq!(Now.len(), 180, "the amount names the count on 1920x1080");
		assert_eq!(flakes(W, H, SnowConfig { amount: 60, ..Snow }, 10.0).len(), 60);
		assert_eq!(flakes(W, H, SnowConfig { amount: 320, ..Snow }, 10.0).len(), 320);
		assert!(flakes(7680.0, 4320.0, SnowConfig { amount: 320, ..Snow }, 0.0).len() <= 320, "capped on a huge monitor");
		assert!(flakes(4.0, 1080.0, Snow, 0.0).is_empty());
		for F in &Now {
			assert!(F.x >= -20.0 && F.x <= W + 20.0 && F.y >= -12.0 && F.y <= H + 12.0, "{F:?}");
			assert!(F.r >= 1.5 && F.r <= 5.0 && (0.45..=0.95).contains(&F.a), "{F:?}");
		}
		let Later = flakes(W, H, Snow, 11.0);
		for (A, B) in Now.iter().zip(&Later) {
			assert_eq!(A.r, B.r);
			assert!(B.y > A.y || B.y < 80.0, "fell or wrapped: {A:?} -> {B:?}");
		}
		assert_eq!(Now, flakes(W, H, Snow, 10.0));

	}

	#[test]
	fn the_snow_sliders_change_size_speed_and_sway_and_are_cut_to_their_ranges() {

		let (W, H) = (1920.0, 1080.0);
		let Snow = SnowConfig::default();
		let Big = flakes(W, H, SnowConfig { size: 200, ..Snow }, 10.0);
		for (A, B) in flakes(W, H, Snow, 10.0).iter().zip(&Big) {
			assert!((B.r - A.r * 2.0).abs() < 0.001, "{A:?} -> {B:?}");
		}
		let Fast = flakes(W, H, SnowConfig { speed: 200, sway: 0, ..Snow }, 10.0);
		let Slow = flakes(W, H, SnowConfig { sway: 0, ..Snow }, 20.0);
		for (A, B) in Fast.iter().zip(&Slow) {
			assert!((A.y - B.y).abs() < 0.01, "{A:?} -> {B:?}");
		}
		let Wild = SnowConfig { amount: 10_000, size: 10_000, speed: 10_000, sway: 10_000 };
		assert_eq!(Wild.clamped(), SnowConfig { amount: 320, size: 200, speed: 250, sway: 200 });
		assert_eq!(flakes(W, H, Wild, 0.0).len(), 320);
		assert!(flakes(W, H, Wild, 0.0).iter().all(|f| f.r <= 10.0));
		let none = SnowConfig { amount: 0, size: 0, speed: 0, sway: 0 };
		assert_eq!(none.clamped(), SnowConfig { amount: 20, size: 50, speed: 25, sway: 0 });

	}

	#[test]
	fn a_field_narrower_than_two_radii_does_not_panic() {

		assert!(super::in_field(12.0, 5.0, 25.107693, 40.0, 12.8, 12.8));
		let _ = super::in_field(1.0, 1.0, 3.0, 3.0, 12.8, 12.8);

	}

	#[test]
	fn a_season_holds_from_its_first_day_to_its_last() {

		let S = Season { first: (2026, 12, 10), last: (2027, 1, 7) };
		let D = |Y, M, D| chrono::NaiveDate::from_ymd_opt(Y, M, D).unwrap();
		assert!(!S.holds(D(2026, 12, 9)));
		assert!(S.holds(D(2026, 12, 10)));
		assert!(S.holds(D(2026, 12, 31)));
		assert!(S.holds(D(2027, 1, 7)));
		assert!(!S.holds(D(2027, 1, 8)));
		assert!(!S.holds(D(2027, 12, 20)));
		assert!(!Season { first: (2026, 2, 30), last: (2027, 1, 7) }.holds(D(2026, 12, 20)), "a day that does not exist holds nothing");

	}

	#[test]
	fn the_snow_stays_inside_the_glass_and_is_thin() {

		for (W, H, R) in [(600.0, 72.0, 24.0), (300.0, 48.0, 16.0), (40.0, 48.0, 24.0), (900.0, 36.0, 0.0)] {
			let (Top, Bottom) = snow_outline(W, H, R).expect("a cap");
			assert_eq!(Top.len(), Bottom.len());
			for (T, B) in Top.iter().zip(&Bottom) {
				assert!(T.0 >= -0.01 && T.0 <= W + 0.01 && T.1 >= -0.01, "{T:?} outside a {W}x{H} glass");
				assert!(B.1 >= T.1 - 0.01, "the snow's bottom is below its top");
				assert!(((B.0 - T.0).powi(2) + (B.1 - T.1).powi(2)).sqrt() <= 8.0, "never deeper than a few px ({T:?} -> {B:?} on {W}x{H})");
				assert!(B.0 >= -0.01 && B.0 <= W + 0.01);
			}
		}
		assert!(snow_outline(10.0, 48.0, 8.0).is_none(), "a sliver carries none");

	}

	#[test]
	fn the_frost_stays_in_the_field_is_dense_at_the_ends_and_is_the_same_every_time() {

		let (W, H) = (240.0, 32.0);
		let G = super::grains(W, H, 16.0, 16.0);
		assert_eq!(G, super::grains(W, H, 16.0, 16.0), "no shimmer from frame to frame");
		assert!(G.len() > 60);
		let Middle = G.iter().filter(|P| P.0 > W * 0.4 && P.0 < W * 0.6).count();
		assert_eq!(Middle, 0, "the middle stays clear");
		for (X, Y, R, A) in G {
			assert!(X >= 0.0 && X <= W && Y >= 0.0 && Y <= H && R > 0.0 && (0.0..=1.0).contains(&A));
		}
		assert!(super::grains(4.0, 32.0, 8.0, 8.0).is_empty());

	}

	#[test]
	fn the_frost_keeps_to_corners_rounded_at_the_top_only() {

		let (W, H) = (640.0, 60.0);
		assert!(!super::in_field(1.5, 1.5, W, H, 8.0, 0.0), "outside the rounded top left corner");
		assert!(!super::in_field(W - 1.5, 1.5, W, H, 8.0, 0.0), "outside the rounded top right corner");
		assert!(super::in_field(1.5, H - 1.5, W, H, 8.0, 0.0), "a square bottom corner is frosted to its end");
		assert!(super::in_field(W - 1.5, H - 1.5, W, H, 8.0, 0.0));
		assert!(!super::in_field(1.5, H - 1.5, W, H, 8.0, 8.0), "where it is rounded it is not");
		for (X, Y, _, _) in super::grains(W, H, 8.0, 0.0) {
			assert!(super::in_field(X, Y, W, H, 8.0, 0.0), "({X}, {Y})");
		}

	}

	#[test]
	fn a_widening_island_keeps_its_snow_pattern_around_the_centre() {

		let DepthAtCentre = |W: f32| {
			let (Top, Bottom) = snow_outline(W, 72.0, 24.0).unwrap();
			let I = Top.iter().position(|P| (P.0 - W / 2.0).abs() < 1.01).unwrap();
			Bottom[I].1 - Top[I].1
		};
		assert!((DepthAtCentre(600.0) - DepthAtCentre(640.0)).abs() < 0.05);

	}
}
