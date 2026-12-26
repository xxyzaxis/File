use std::collections::HashSet;

use crate::folder_view::GroupBy;

pub const KEYS: [GroupBy; 4] = [GroupBy::None, GroupBy::Type, GroupBy::Modified, GroupBy::Size];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
	Heading(usize),
	Row(usize),
}

#[derive(Default)]
pub struct Groups {
	groups: Vec<(String, Vec<usize>)>,
	folded: HashSet<String>,
	lines: Vec<Line>,
}

impl Groups {
	pub fn set(&mut self, Groups: Vec<(String, Vec<usize>)>) {

		self.groups = Groups;
		self.lay_out();

	}

	pub fn reset(&mut self) {
		*self = Self::default();
	}

	pub fn on(&self) -> bool {
		!self.groups.is_empty()
	}

	pub fn lines(&self) -> &[Line] {
		&self.lines
	}

	pub fn heading(&self, N: usize) -> Option<(&str, usize, bool)> {
		self.groups.get(N).map(|(Label, Items)| (Label.as_str(), Items.len(), self.folded.contains(Label)))
	}

	pub fn items(&self, N: usize) -> &[usize] {
		self.groups.get(N).map_or(&[], |(_, Items)| Items)
	}

	pub fn count(&self) -> usize {
		self.groups.iter().map(|(_, Items)| Items.len()).sum()
	}

	pub fn fold(&mut self, N: usize, Fold: bool) {

		let Some((Label, _)) = self.groups.get(N) else { return };
		if Fold {
			self.folded.insert(Label.clone());
		} else {
			self.folded.remove(Label);
		}
		self.lay_out();

	}

	pub fn dissolve(&mut self) -> Vec<usize> {

		self.lines.clear();
		std::mem::take(&mut self.groups).into_iter().flat_map(|(_, Items)| Items).collect()

	}

	pub fn shown(&self) -> Vec<usize> {
		self.groups.iter().filter(|(Label, _)| !self.folded.contains(Label)).flat_map(|(_, Items)| Items.iter().copied()).collect()
	}

	fn lay_out(&mut self) {

		self.lines.clear();
		let mut Place = 0;
		for (N, (Label, Items)) in self.groups.iter().enumerate() {
			self.lines.push(Line::Heading(N));
			if !self.folded.contains(Label) {
				self.lines.extend((Place..Place + Items.len()).map(Line::Row));
				Place += Items.len();
			}
		}

	}

	pub fn line_of(&self, Place: usize) -> usize {
		self.lines.iter().position(|L| *L == Line::Row(Place)).unwrap_or(Place)
	}

	pub fn band(&self, Top: f32, Bottom: f32, RowH: f32) -> Vec<usize> {

		let All: Vec<usize> = (0..self.lines.len()).collect();
		let Met = fw_core::recycle_bin::band_selection(&All, &HashSet::new(), Top, Bottom, RowH);
		Met.into_iter().filter_map(|L| if let Line::Row(Place) = self.lines[L] { Some(Place) } else { None }).collect()

	}
}

#[cfg(test)]
mod tests {
	use super::{Groups, Line};

	fn three() -> Groups {

		let mut G = Groups::default();
		G.set(vec![("PDF".into(), vec![4, 1]), ("ZIP".into(), vec![0]), ("TXT".into(), vec![3, 2])]);
		G

	}

	#[test]
	fn a_folded_group_keeps_its_heading_and_its_count_and_gives_up_its_rows() {

		let mut G = three();
		assert_eq!(G.shown(), [4, 1, 0, 3, 2]);
		assert_eq!(G.lines().len(), 8);
		G.fold(0, true);
		assert_eq!(G.shown(), [0, 3, 2]);
		assert_eq!(G.lines(), [Line::Heading(0), Line::Heading(1), Line::Row(0), Line::Heading(2), Line::Row(1), Line::Row(2)]);
		assert_eq!(G.heading(0), Some(("PDF", 2, true)));
		assert_eq!(G.count(), 5, "the bar's count is of the items, folded or not");
		G.set(vec![("PDF".into(), vec![0]), ("ZIP".into(), vec![1])]);
		assert_eq!(G.shown(), [1]);
		G.fold(0, false);
		assert_eq!(G.shown(), [0, 1]);
		G.fold(1, true);
		assert_eq!(G.dissolve(), [0, 1], "nothing stays hidden without a heading to open it by");
		assert!(!G.on() && G.lines().is_empty());

	}

	#[test]
	fn a_row_is_found_under_the_headings_and_a_box_never_takes_a_heading() {

		let mut G = three();
		assert_eq!(G.line_of(0), 1);
		assert_eq!(G.line_of(2), 4);
		G.fold(0, true);
		assert_eq!(G.line_of(0), 2, "two headings above it now");
		let mut Met = G.band(40.0, 100.0, 32.0);
		Met.sort();
		assert_eq!(Met, [0]);
		assert!(G.band(0.0, 60.0, 32.0).is_empty());

	}
}
