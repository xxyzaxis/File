use fw_win::cliphist::caret;
use fw_win::dock::layout::Rect;
use fw_win::winkey::ClipKey;

pub const CELL: f32 = 40.;
pub const PAD: f32 = 8.;
pub const HEAD: f32 = 40.;
pub const SEARCH: f32 = 40.;
pub const STRIP: f32 = 36.;
pub const TITLE: f32 = 24.;
pub const FOOT: f32 = 36.;
pub const GROUPS: usize = 9;
const CHROME: f32 = 2. * PAD + HEAD + SEARCH + STRIP + FOOT;

#[derive(Clone, Copy, PartialEq)]
pub struct Layout {
	pub anchor: caret::Anchor,
	pub rect: Rect,
	pub scale: f32,
	pub width: f32,
	pub height: f32,
	pub cols: usize,
}

impl Layout {
	pub fn at(Anchor: &caret::Anchor, Scale: f32, Work: (i32, i32, i32, i32)) -> Option<Self> {

		let Width = 360_f32.min(((Work.2 - Work.0) as f32 / Scale).floor());
		let Height = (CHROME + TITLE + 6. * CELL).min(((Work.3 - Work.1) as f32 / Scale).floor());
		if Width < 2. * PAD + 4. * CELL || Height < CHROME + TITLE + CELL {
			return None;
		}
		let Cols = ((Width - 2. * PAD) / CELL) as usize;
		let (W, H) = ((Width * Scale).round() as i32, (Height * Scale).round() as i32);
		let (X, Y) = caret::place(Anchor, (W, H), Work);
		Some(Self { anchor: *Anchor, rect: Rect::from_xywh(X, Y, W, H), scale: Scale, width: Width, height: Height, cols: Cols })

	}

	pub fn monitor(Anchor: caret::Anchor) -> Option<Self> {

		let (Scale, Work) = caret::monitor_at(Anchor.rect.0, Anchor.rect.3)?;
		Self::at(&Anchor, Scale, Work)

	}

	pub fn viewport(self) -> f32 {
		self.height - CHROME
	}

	pub fn inset(self) -> f32 {
		(self.width - self.cols as f32 * CELL) / 2. - PAD
	}
}

pub struct Row {
	pub group: usize,
	pub first: usize,
	pub len: usize,
	pub y: f32,
	pub heading: bool,
}

impl Row {
	pub fn start(&self) -> f32 {
		if self.heading { self.y - TITLE } else { self.y }
	}
}

pub struct Grid {
	pub layout: Layout,
	pub ids: Vec<usize>,
	pub rows: Vec<Row>,
	pub selected: usize,
	pub strip: bool,
	pub scroll: f32,
	starts: Vec<usize>,
	pub categories: Vec<usize>,
	recent: bool,
}

impl Grid {
	pub fn browse(Layout: Layout, mut Recent: Vec<usize>, Index: &super::data::Index) -> Option<Self> {

		Recent.retain(|&Id| Index.entries()[Id].supported);
		Self::new(Layout, Recent, Index.entries().iter().enumerate()
			.filter(|(Id, E)| *Id == E.family && E.supported).map(|(Id, E)| (Id, usize::from(E.group))))

	}

	fn new(Layout: Layout, Recent: Vec<usize>, Items: impl Iterator<Item = (usize, usize)>) -> Option<Self> {

		let HasRecent = !Recent.is_empty();
		let Items = Recent.into_iter().map(|Id| (Id, 0)).chain(Items.map(|(Id, Group)| (Id, Group + 1)));
		let mut Grid = Self::sections(Layout, Items, GROUPS + 1)?;
		if Grid.starts.len() <= usize::from(HasRecent) { return None; }
		Grid.recent = HasRecent;
		Some(Grid)

	}

	pub(super) fn sections(Layout: Layout, Items: impl Iterator<Item = (usize, usize)>, Groups: usize) -> Option<Self> {

		let mut Ids = Vec::new();
		let mut Rows = Vec::new();
		let mut Starts = Vec::with_capacity(Groups);
		let mut Categories = Vec::with_capacity(Groups);
		let mut Items = Items.peekable();
		let mut Y = 0.;
		for Category in 0..Groups {
			let Begin = Ids.len();
			while let Some(&(Id, G)) = Items.peek() && G == Category {
				Ids.push(Id);
				Items.next();
			}
			if Ids.len() == Begin { continue; }
			let Group = Starts.len();
			Starts.push(Rows.len());
			Categories.push(Category);
			Y += TITLE;
			for First in (Begin..Ids.len()).step_by(Layout.cols) {
				Rows.push(Row { group: Group, first: First, len: (Ids.len() - First).min(Layout.cols), y: Y, heading: First == Begin });
				Y += CELL;
			}
		}
		if Ids.is_empty() { return None; }
		Some(Self { layout: Layout, ids: Ids, rows: Rows, starts: Starts, categories: Categories, recent: false, selected: 0, strip: false, scroll: 0. })

	}

	pub fn results(Layout: Layout, Ids: Vec<usize>) -> Self {

		let Rows = (0..Ids.len()).step_by(Layout.cols).enumerate().map(|(I, First)| Row {
			group: 0, first: First, len: (Ids.len() - First).min(Layout.cols), y: I as f32 * CELL, heading: false,
		}).collect();
		Self { layout: Layout, ids: Ids, rows: Rows, starts: Vec::new(), categories: Vec::new(), recent: false, selected: 0, strip: false, scroll: 0. }

	}

	pub fn has_recent(&self) -> bool {
		self.recent
	}

	pub fn recent(&self, Pos: usize) -> bool {
		self.has_recent() && Pos < self.rows[self.starts[1]].first
	}

	pub fn choice(&self, Index: &super::data::Index, Pos: usize, Tone: u8) -> usize {

		let Id = self.ids[Pos];
		if self.recent(Pos) { Id } else { Index.toned(Id, Tone) }

	}

	pub fn clear_recent(&mut self) {

		if !self.has_recent() { return; }
		let end = self.starts[1];
		let First = self.rows[end].first;
		let Height = self.rows[end].start();
		self.ids.drain(..First);
		self.rows.drain(..end);
		self.starts.remove(0);
		self.categories.remove(0);
		self.recent = false;
		for Start in &mut self.starts { *Start -= end; }
		for Row in &mut self.rows {
			Row.first -= First;
			Row.group -= 1;
			Row.y -= Height;
		}
		self.jump(0);

	}

	fn row(&self) -> usize {
		self.rows.partition_point(|R| R.first <= self.selected) - 1
	}

	pub fn active(&self) -> usize {

		if self.rows.first().is_none_or(|R| !R.heading) { return 0; }
		self.starts.partition_point(|&I| self.rows[I].start() <= self.scroll).saturating_sub(1)

	}

	pub fn visible(&self) -> std::ops::Range<usize> {

		let First = self.rows.partition_point(|R| R.y + CELL <= self.scroll);
		let end = self.rows.partition_point(|R| R.start() < self.scroll + self.layout.viewport());
		First.saturating_sub(1)..(end + 1).min(self.rows.len())

	}

	pub fn scroll_to(&mut self, Top: f32) {

		let Some(Last) = self.rows.last().map(|R| R.y + CELL) else { return };
		let Heading = self.starts.last().map_or(0., |&I| self.rows[I].start());
		self.scroll = Top.clamp(0., (Last - self.layout.viewport()).max(Heading));
		let Row = &self.rows[self.row()];
		if Row.y < self.scroll || Row.y + CELL > self.scroll + self.layout.viewport() {
			let I = self.rows.partition_point(|R| R.y < self.scroll).min(self.rows.len() - 1);
			self.selected = self.rows[I].first;
		}

	}

	pub fn jump(&mut self, Group: usize) {

		let Row = &self.rows[self.starts[Group]];
		self.selected = Row.first;
		self.scroll_to(Row.start());

	}

	pub fn resize(&mut self, Layout: Layout) {

		if self.rows.is_empty() {
			self.layout = Layout;
			return;
		}
		if self.layout.cols != Layout.cols && !self.rows[0].heading {
			let Selected = self.selected;
			*self = Self::results(Layout, std::mem::take(&mut self.ids));
			self.selected = Selected;
		} else if self.layout.cols != Layout.cols {
			let Items = self.rows.iter().flat_map(|R| self.ids[R.first..R.first + R.len].iter().map(move |&Id| (Id, R.group)));
			let Some(Rebuilt) = Grid::sections(Layout, Items, self.starts.len()) else { return };
			self.rows = Rebuilt.rows;
			self.starts = Rebuilt.starts;
		}
		self.layout = Layout;
		self.reveal();
		self.scroll_to(self.scroll);

	}

	pub fn navigate(&mut self, Key: ClipKey) {

		use ClipKey::*;
		if self.ids.is_empty() { return; }
		if Key == Tab {
			self.strip = !self.starts.is_empty() && !self.strip;
			return;
		}
		if self.strip {
			let Group = self.active();
			match Key {
				Left | Up | PageUp => self.jump(Group.saturating_sub(1)),
				Right | Down | PageDown => self.jump((Group + 1).min(self.starts.len() - 1)),
				Home => self.jump(0),
				End => self.jump(self.starts.len() - 1),
				Enter => {
					self.jump(Group);
					self.strip = false;
				}
				_ => {}
			}
			return;
		}
		let I = self.row();
		let R = &self.rows[I];
		let Page = (self.layout.viewport() / CELL).floor() as usize;
		self.selected = match Key {
			Home => 0,
			End => self.ids.len() - 1,
			Left => self.selected.saturating_sub(1),
			Right => (self.selected + 1).min(self.ids.len() - 1),
			Up | Down | PageUp | PageDown => {
				let Step = if matches!(Key, PageUp | PageDown) { Page } else { 1 };
				let Next = if matches!(Key, Up | PageUp) { I.saturating_sub(Step) } else { (I + Step).min(self.rows.len() - 1) };
				let Row = &self.rows[Next];
				Row.first + (self.selected - R.first).min(Row.len - 1)
			}
			_ => return,
		};
		self.reveal();

	}

	fn reveal(&mut self) {

		let Row = &self.rows[self.row()];
		let Top = if Row.heading { Row.start() } else { Row.y };
		self.scroll = self.scroll.min(Top).max(Row.y + CELL - self.layout.viewport());

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fit(Scale: f32) -> Layout {

		let A = caret::Anchor { rect: (-20, 900, -20, 920), kind: caret::AnchorKind::Caret };
		Layout::at(&A, Scale, (-1500, 0, 0, 1000)).unwrap()

	}

	#[test]
	fn scaled_panel_flips_and_clamps_on_the_caret_monitor() {
		for Scale in [1., 1.5, 2.] {
			let L = fit(Scale);
			assert_eq!((L.cols, L.inset(), L.viewport()), (8, 12., 264.));
			assert_eq!((L.rect.right, L.rect.bottom), (0, 896));
			assert_eq!(L.rect.width(), (360. * Scale) as i32);
			assert!(L.rect.contains(L.rect.left, L.rect.top));
			assert!(!L.rect.contains(L.rect.right, L.rect.bottom - 1));
			assert!(!L.rect.contains(L.rect.left, L.rect.bottom));
		}
	}

	#[test]
	fn a_smaller_work_area_keeps_the_same_choice_visible() {

		let L = fit(1.5);
		let mut G = Grid::new(L, vec![], (0..900).map(|I| (I, I / 100))).unwrap();
		G.selected = 407;
		G.resize(Layout::at(&L.anchor, 2., (-520, 0, 0, 560)).unwrap());
		assert_eq!(G.layout.cols, 6);
		assert_eq!(G.ids[G.selected], 407);
		let R = &G.rows[G.row()];
		assert!(R.y >= G.scroll && R.y + CELL <= G.scroll + G.layout.viewport());
		assert!(Layout::at(&L.anchor, 2., (0, 0, 160, 160)).is_none());

	}

	#[test]
	fn empty_and_short_results_have_no_category_offsets() {

		let L = fit(1.);
		assert_eq!(L.height, 432.);
		let mut G = Grid::results(L, Vec::new());
		G.navigate(ClipKey::End);
		G.scroll_to(12.);
		G.resize(L);
		assert!(G.visible().is_empty());
		let mut G = Grid::results(L, (0..10).collect());
		assert_eq!(G.rows[0].y, 0.);
		G.selected = 5;
		G.navigate(ClipKey::Down);
		assert_eq!(G.selected, 9);
		G.resize(Layout::at(&L.anchor, 2., (-520, 0, 0, 560)).unwrap());
		assert_eq!((G.selected, G.rows[1].first), (9, 6));

	}

	#[test]
	fn only_browse_and_unmodified_search_hits_follow_the_tone() {

		let Index = crate::emoji_panel::data::cached("tr").unwrap();
		let Id = |S: &str| Index.entries().iter().position(|E| E.sequence.as_ref() == S).unwrap();
		let Wave = Id("👋");
		let G = Grid::new(fit(1.), vec![Wave], (0..GROUPS).map(|Group| (Wave, Group))).unwrap();
		assert_eq!(G.choice(&Index, 0, 3), Wave);
		assert_eq!(G.choice(&Index, 1, 3), Id("👋🏽"));
		let G = Grid::results(fit(1.), vec![Wave, Id("👋🏻")]);
		assert_eq!(G.choice(&Index, 0, 3), Id("👋🏽"));
		assert_eq!(G.choice(&Index, 1, 3), Id("👋🏻"));
		assert_eq!(Index.words(G.choice(&Index, 0, 3)).unwrap().0.name, "el sallama: orta cilt tonu");

	}

	#[test]
	fn recent_and_browse_keep_original_ids_and_hide_unsupported_choices() {

		let Index = crate::emoji_panel::data::emoji_13();
		let Id = |S: &str| Index.entries().iter().position(|E| E.sequence.as_ref() == S).unwrap();
		let G = Grid::browse(fit(1.), vec![Id("🫠"), Id("👋🏽")], &Index).unwrap();
		assert!(G.recent(0) && !G.recent(1));
		assert_eq!(G.ids[0], Id("👋🏽"));
		assert!(G.ids.contains(&Id("👋")) && !G.ids.contains(&Id("🫠")));
		assert!(!Grid::browse(fit(1.), vec![Id("🤝🏿")], &Index).unwrap().has_recent());

	}

	#[test]
	fn empty_categories_leave_no_keyboard_stops_after_filtering() {

		let L = fit(1.);
		let mut G = Grid::new(L, vec![42], [(7, 1), (42, 8)].into_iter()).unwrap();
		assert_eq!(G.categories, [0, 2, 9]);
		G.resize(Layout::at(&L.anchor, 2., (-400, 0, 0, 560)).unwrap());
		G.clear_recent();
		assert_eq!(G.categories, [2, 9]);
		G.navigate(ClipKey::Tab);
		G.navigate(ClipKey::Right);
		assert_eq!((G.active(), G.ids[G.selected]), (1, 42));

	}

	#[test]
	fn recent_is_a_separate_section_even_when_a_choice_also_appears_below() {

		let L = fit(1.);
		let mut G = Grid::new(L, (0..9).collect(), (0..900).map(|I| (I, I / 100))).unwrap();
		assert!(G.recent(8) && !G.recent(9));
		assert_eq!(G.rows[2].start(), TITLE + 2. * CELL);
		G.navigate(ClipKey::Tab);
		G.navigate(ClipKey::Right);
		assert_eq!((G.active(), G.selected, G.ids[G.selected]), (1, 9, 0));
		G.resize(Layout::at(&L.anchor, 2., (-400, 0, 0, 560)).unwrap());
		assert!(G.recent(8) && !G.recent(9));
		G.navigate(ClipKey::End);
		assert_eq!((G.active(), G.selected), (9, 809));
		G.clear_recent();
		assert!(!G.has_recent());
		assert_eq!((G.active(), G.selected, G.scroll, G.rows[0].y), (0, 0, 0., TITLE));
		G.navigate(ClipKey::End);
		assert_eq!((G.active(), G.selected), (8, 800));

	}

	#[test]
	fn a_short_row_clamps_the_column_and_headings_are_skipped() {

		let mut G = Grid::new(fit(1.), vec![], (0..900).map(|I| (I, I / 100))).unwrap();
		G.selected = 95;
		G.navigate(ClipKey::Down);
		assert_eq!(G.selected, 99);
		G.navigate(ClipKey::Down);
		assert_eq!(G.selected, 103);
		assert!(G.visible().contains(&G.row()));
		G.navigate(ClipKey::Home);
		assert_eq!(G.scroll, 0.);
		G.navigate(ClipKey::Tab);
		G.navigate(ClipKey::End);
		assert_eq!((G.active(), G.selected), (8, 800));
		G.navigate(ClipKey::Enter);
		G.navigate(ClipKey::End);
		assert_eq!(G.selected, 899);
		G.scroll_to(-50.);
		assert_eq!(G.selected, 0);

	}
}
