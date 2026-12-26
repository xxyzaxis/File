use std::ops::Range;

use gpui::SharedString;

pub(super) const UNIT: f32 = 4.;
pub(super) const GAP: f32 = 4.;

pub(super) const OTHER_W: f32 = 76.;
pub(super) const OTHER_PITCH: f32 = 104.;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
	pub start: usize,
	pub end: usize,
	pub height: f32,
}

pub fn justify_rows(Aspects: &[f32], Width: f32, TargetH: f32, Gap: f32) -> Vec<Row> {

	let N = Aspects.len();
	let A = |I: usize| Aspects[I].clamp(0.2, 6.0);
	let mut Rows = Vec::new();
	if N == 0 || TargetH <= 0. {
		return Rows;
	}
	if Width <= 0. {
		return (0..N).map(|I| Row { start: I, end: I + 1, height: TargetH }).collect();
	}
	let mut Start = 0;
	while Start < N {
		let mut Sum = 0.;
		let mut J = Start;
		loop {
			Sum += A(J);
			let Count = (J - Start + 1) as f32;
			let Natural = Sum * TargetH + Gap * (Count - 1.);
			if Natural >= Width {
				let With = (Width - Gap * (Count - 1.)).max(1.) / Sum;
				if Count > 1. {
					let Less = Sum - A(J);
					let Without = (Width - Gap * (Count - 2.)).max(1.) / Less;
					if (Without / TargetH).ln().abs() < (With / TargetH).ln().abs() {
						Rows.push(Row { start: Start, end: J, height: Without });
						Start = J;
						break;
					}
				}
				Rows.push(Row { start: Start, end: J + 1, height: With });
				Start = J + 1;
				break;
			}
			J += 1;
			if J == N {
				Rows.push(Row { start: Start, end: N, height: TargetH });
				Start = N;
				break;
			}
		}
	}
	Rows

}

pub(super) struct Section {
	pub header: Option<(SharedString, usize)>,
	pub items: Vec<usize>,
}

pub(super) enum LineKind {
	Header(SharedString, usize),
	Pics { items: Vec<(usize, f32, f32)>, height: f32 },
	Others { items: Vec<(usize, f32)> },
}

pub(super) struct Line {
	pub kind: LineKind,
	pub first: usize,
	pub units: usize,
}

pub(super) struct Layout {
	pub lines: Vec<Line>,
	pub total: usize,
	pub order: Vec<usize>,
	pub pos_of: Vec<usize>,
	pub line_of: Vec<usize>,
}

pub(super) fn sections(Rows: &[super::Row], Count: usize) -> Vec<Section> {

	if Rows.is_empty() {
		return vec![Section { header: None, items: (0..Count).collect() }];
	}
	let mut Out: Vec<Section> = Vec::new();
	for R in Rows {
		match R {
			super::Row::Header(Label, N) => Out.push(Section { header: Some((Label.clone(), *N)), items: Vec::new() }),
			super::Row::Item(Vi) => match Out.last_mut() {
				Some(S) => S.items.push(*Vi),
				None => Out.push(Section { header: None, items: vec![*Vi] }),
			},
		}
	}
	Out

}

pub(super) fn layout(Sections: &[Section], Count: usize, IsPic: impl Fn(usize) -> bool, Aspect: impl Fn(usize) -> f32, Width: f32, TargetH: f32) -> Layout {

	let mut Lines: Vec<Line> = Vec::new();
	let mut Total = 0;
	let mut Order = Vec::with_capacity(Count);
	let mut Push = |Kind: LineKind, Units: usize, Lines: &mut Vec<Line>| {
		Lines.push(Line { kind: Kind, first: Total, units: Units });
		Total += Units;
	};
	for S in Sections {
		if let Some((Label, N)) = &S.header {
			Push(LineKind::Header(Label.clone(), *N), 9usize, &mut Lines);
		}
		let Pics: Vec<usize> = S.items.iter().copied().filter(|&Vi| IsPic(Vi)).collect();
		let Others: Vec<usize> = S.items.iter().copied().filter(|&Vi| !IsPic(Vi)).collect();
		let Aspects: Vec<f32> = Pics.iter().map(|&Vi| Aspect(Vi)).collect();
		for Row in justify_rows(&Aspects, Width, TargetH, GAP) {
			let Units = (((Row.height + GAP) / UNIT).round() as usize).max(3);
			let Height = Units as f32 * UNIT - GAP;
			let mut X = 0.;
			let Items = (Row.start..Row.end)
				.map(|I| {
					let W = Aspects[I].clamp(0.2, 6.0) * Row.height;
					let It = (Pics[I], X, W);
					X += W + GAP;
					It
				})
				.collect();
			Order.extend(Pics[Row.start..Row.end].iter().copied());
			Push(LineKind::Pics { items: Items, height: Height }, Units, &mut Lines);
		}
		let PerRow = (((Width + GAP) / (OTHER_W + GAP)).floor() as usize).max(1);
		for Chunk in Others.chunks(PerRow) {
			let Items = Chunk.iter().enumerate().map(|(K, &Vi)| (Vi, K as f32 * (OTHER_W + GAP))).collect();
			Order.extend(Chunk.iter().copied());
			Push(LineKind::Others { items: Items }, (OTHER_PITCH / UNIT) as usize, &mut Lines);
		}
	}
	let mut PosOf = vec![usize::MAX; Count];
	for (Pos, &Vi) in Order.iter().enumerate() {
		if let Some(P) = PosOf.get_mut(Vi) {
			*P = Pos;
		}
	}
	let mut LineOf = vec![usize::MAX; Count];
	for (Li, L) in Lines.iter().enumerate() {
		let Vis: Vec<usize> = match &L.kind {
			LineKind::Header(..) => continue,
			LineKind::Pics { items: Items, .. } => Items.iter().map(|I| I.0).collect(),
			LineKind::Others { items: Items } => Items.iter().map(|I| I.0).collect(),
		};
		for Vi in Vis {
			if let Some(P) = LineOf.get_mut(Vi) {
				*P = Li;
			}
		}
	}
	Layout { lines: Lines, total: Total, order: Order, pos_of: PosOf, line_of: LineOf }

}

impl Layout {
	pub fn line_at(&self, U: usize) -> usize {
		self.lines.partition_point(|L| L.first + L.units <= U).min(self.lines.len().saturating_sub(1))
	}

	pub fn header_at(&self, U: usize) -> Option<&SharedString> {

		let At = self.line_at(U);
		self.lines.get(..=At)?.iter().rev().find_map(|L| match &L.kind {
			LineKind::Header(Label, _) => Some(Label),
			_ => None,
		})

	}

	fn span(Kind: &LineKind, Vi: usize) -> Option<(f32, f32)> {
		match Kind {
			LineKind::Header(..) => None,
			LineKind::Pics { items: Items, .. } => Items.iter().find(|I| I.0 == Vi).map(|I| (I.1, I.2)),
			LineKind::Others { items: Items } => Items.iter().find(|I| I.0 == Vi).map(|I| (I.1, OTHER_W)),
		}
	}

	pub fn vertical(&self, Vi: usize, Down: bool) -> usize {

		let Some(&Li) = self.line_of.get(Vi).filter(|&&L| L != usize::MAX) else { return Vi };
		let Some((X, W)) = Self::span(&self.lines[Li].kind, Vi) else { return Vi };
		let Mid = X + W / 2.;
		let mut At = Li as isize;
		loop {
			At += if Down { 1 } else { -1 };
			let Some(Line) = usize::try_from(At).ok().and_then(|A| self.lines.get(A)) else { return Vi };
			let Cands: Vec<(usize, f32, f32)> = match &Line.kind {
				LineKind::Header(..) => continue,
				LineKind::Pics { items: Items, .. } => Items.clone(),
				LineKind::Others { items: Items } => Items.iter().map(|&(V, X)| (V, X, OTHER_W)).collect(),
			};
			return Cands
				.iter()
				.min_by(|A, B| (A.1 + A.2 / 2. - Mid).abs().total_cmp(&(B.1 + B.2 / 2. - Mid).abs()))
				.map_or(Vi, |C| C.0);
		}

	}

	pub fn hit(&self, Y: Range<f32>, X: Range<f32>) -> Vec<usize> {

		let (U0, U1) = ((Y.start.max(0.) / UNIT) as usize, (Y.end.max(0.) / UNIT) as usize);
		if self.lines.is_empty() || U0 >= self.total {
			return Vec::new();
		}
		let mut Out = Vec::new();
		for Line in &self.lines[self.line_at(U0)..=self.line_at(U1.min(self.total - 1))] {
			let Spans: Vec<(usize, f32, f32)> = match &Line.kind {
				LineKind::Header(..) => continue,
				LineKind::Pics { items: Items, .. } => Items.clone(),
				LineKind::Others { items: Items } => Items.iter().map(|&(V, X)| (V, X, OTHER_W)).collect(),
			};
			Out.extend(Spans.into_iter().filter(|&(_, Sx, Sw)| Sx <= X.end && Sx + Sw >= X.start).map(|S| S.0));
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn row_width(Aspects: &[f32], R: &Row, Gap: f32) -> f32 {
		Aspects[R.start..R.end].iter().map(|A| A * R.height).sum::<f32>() + Gap * (R.end - R.start - 1) as f32
	}

	#[test]
	fn rows_fill_the_width() {

		let Aspects: Vec<f32> = (0..40).map(|I| [1.5, 0.67, 1.0, 1.78, 0.75][I % 5]).collect();
		let Rows = justify_rows(&Aspects, 1000., 200., 4.);
		assert!(Rows.len() > 3);
		for R in &Rows[..Rows.len() - 1] {
			assert!((row_width(&Aspects, R, 4.) - 1000.).abs() < 1., "{R:?} is {}", row_width(&Aspects, R, 4.));
		}
		assert_eq!(Rows[0].start, 0);
		assert!(Rows.windows(2).all(|w| w[0].end == w[1].start));
		assert_eq!(Rows.last().unwrap().end, Aspects.len());

	}

	#[test]
	fn last_row_keeps_the_target_height() {

		let Rows = justify_rows(&[1.5, 1.5, 1.5, 1.5, 1.5], 1000., 200., 4.);
		let Last = Rows.last().unwrap();
		assert_eq!(Last.height, 200.);
		assert!(row_width(&[1.5; 5], Last, 4.) < 1000.);

	}

	#[test]
	fn a_panorama_has_a_row_of_its_own() {

		let Aspects = [1.5, 1.5, 6.0, 1.5, 1.5];
		let Rows = justify_rows(&Aspects, 1000., 200., 4.);
		let Pano = Rows.iter().find(|R| R.start <= 2 && 2 < R.end).unwrap();
		assert_eq!((Pano.start, Pano.end), (2, 3));
		assert!((row_width(&Aspects, Pano, 4.) - 1000.).abs() < 1.);

	}

	#[test]
	fn nothing_makes_no_rows() {
		assert!(justify_rows(&[], 1000., 200., 4.).is_empty());
	}

	#[test]
	fn a_single_picture_is_the_last_row() {

		let Rows = justify_rows(&[1.5], 1000., 200., 4.);
		assert_eq!(Rows, vec![Row { start: 0, end: 1, height: 200. }]);

	}

	#[test]
	fn no_width_is_a_row_each() {
		assert_eq!(justify_rows(&[1.0, 2.0], 0., 100., 4.).len(), 2);
	}

	fn sample() -> (Vec<Section>, Layout) {

		let Secs = vec![
			Section { header: Some(("A".into(), 3)), items: vec![0, 1, 2] },
			Section { header: Some(("B".into(), 3)), items: vec![3, 4, 5] },
		];
		let L = layout(&Secs, 6, |Vi| Vi != 2 && Vi != 5, |_| 1.5, 1000., 200.);
		(Secs, L)

	}

	#[test]
	fn pictures_come_before_the_others_inside_a_group() {

		let (_, L) = sample();
		assert_eq!(L.order, vec![0, 1, 2, 3, 4, 5]);
		let (Secs, _) = sample();
		let L = layout(&Secs, 6, |Vi| Vi != 0 && Vi != 3, |_| 1.5, 1000., 200.);
		assert_eq!(L.order, vec![1, 2, 0, 4, 5, 3]);
		assert_eq!(L.pos_of[0], 2);

	}

	#[test]
	fn lines_follow_each_other_without_a_gap() {

		let (_, L) = sample();
		let mut At = 0;
		for Line in &L.lines {
			assert_eq!(Line.first, At);
			At += Line.units;
		}
		assert_eq!(L.total, At);
		assert!(matches!(L.lines[0].kind, LineKind::Header(..)));
		assert_eq!(L.line_at(0), 0);
		assert_eq!(L.line_at(L.total - 1), L.lines.len() - 1);

	}

	#[test]
	fn up_and_down_cross_headers() {

		let (_, L) = sample();
		assert_eq!(L.vertical(0, true), 2);
		assert_eq!(L.vertical(2, true), 3);
		assert_eq!(L.vertical(3, false), 2);
		assert_eq!(L.vertical(0, false), 0);
		assert_eq!(L.vertical(5, true), 5);

	}

	#[test]
	fn header_label_follows_the_top_of_the_view() {

		let (_, L) = sample();
		assert_eq!(L.header_at(0).map(|s| s.to_string()), Some("A".into()));
		assert_eq!(L.header_at(L.total - 1).map(|s| s.to_string()), Some("B".into()));

	}

	#[test]
	fn a_rectangle_picks_what_it_touches() {

		let (_, L) = sample();
		let Hit = L.hit(0.0..(L.total as f32 * UNIT), 0.0..1.0);
		assert!(Hit.contains(&0) && Hit.contains(&2) && Hit.contains(&3));
		assert!(!Hit.contains(&1));

	}
}
