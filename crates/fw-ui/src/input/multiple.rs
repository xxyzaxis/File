use super::{InputState, Rows, Value, keys::step, state::plain};
use gpui::{Context, Window};
use std::ops::Range;

impl Value {
	pub(super) fn carets(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
		std::iter::once((self.anchor, self.head)).chain(self.extra.as_deref().unwrap_or_default().iter().copied())
	}

	fn ranges(&self, Delete: Option<(bool, bool)>) -> Vec<(Range<usize>, bool)> {

		let mut Spans: Vec<_> = self.carets().enumerate().map(|(I, (mut A, B))| {
			if A == B && let Some((Back, Word)) = Delete {
				A = step(&self.text, B, Back, Word);
			}
			(A.min(B)..A.max(B), I == 0)
		}).collect();
		Spans.sort_unstable_by_key(|(R, _)| (R.start, R.end));
		Spans.dedup_by(|(Next, Active), (Prev, Primary)| {
			if Next.start < Prev.end || Next.start == Prev.start {
				Prev.end = Prev.end.max(Next.end);
				*Primary |= *Active;
				true
			} else { false }
		});
		Spans

	}

	pub(super) fn copied(&self) -> String {
		self.ranges(None).into_iter().filter(|(R, _)| !R.is_empty())
			.map(|(R, _)| &self.text[R]).collect::<Vec<_>>().join("\n")
	}

	fn replace_many(&mut self, Text: &str, Paste: bool, rows: Option<Rows>, Delete: Option<(bool, bool)>) {

		let Ranges = self.ranges(Delete);
		let Distribute = Paste && Text.split_terminator('\n').count() == Ranges.len();
		let Insertion = if Distribute { std::borrow::Cow::Borrowed(Text) } else { plain(Text, rows, false) };
		let mut Lines = Text.split_terminator('\n');
		let mut Result = String::with_capacity(self.text.len());
		let mut Extra = Vec::with_capacity(Ranges.len() - 1);
		let mut From = 0;
		let mut Head = 0;
		for (R, Active) in Ranges {
			Result.push_str(&self.text[From..R.start]);
			Result.push_str(if Distribute { Lines.next().unwrap_or_default() } else { &Insertion });
			if Active {
				Head = Result.len();
			} else {
				Extra.push((Result.len(), Result.len()));
			}
			From = R.end;
		}
		Result.push_str(&self.text[From..]);
		self.text = Result.into();
		self.head = Head;
		self.anchor = Head;
		self.set_extra(Extra);

	}

	pub(super) fn set_extra(&mut self, mut Carets: Vec<(usize, usize)>) {

		Carets.sort_unstable();
		Carets.dedup();
		Carets.retain(|&Pair| Pair != (self.anchor, self.head));
		self.extra = (!Carets.is_empty()).then(|| Carets.into_boxed_slice());

	}
}

impl InputState {
	pub(super) fn add_carets(&mut self, At: Option<usize>, Up: bool, window: &mut Window, Cx: &mut Context<Self>) {

		if self.rows.is_none() || self.composition.is_some() { return; }
		let Some(L) = &self.layout else { return };
		let mut All: Vec<_> = self.value.carets().collect();
		let (Visible, Upstream) = if let Some(At) = At {
			(At, false)
		} else {
			let Key = if Up { "up" } else { "down" };
			let mut Newest = None;
			for (_, Head) in self.value.carets() {
				let (To, _, Upstream) = L.vertical(Head, None, Key);
				if Head != To && !All.iter().any(|&(_, B)| B == To) {
					All.push((To, To));
					Newest.get_or_insert((To, Upstream));
				}
			}
			let Some(Head) = Newest else { return };
			Head
		};
		self.set_selected_range(Visible..Visible, Cx);
		if Upstream && let Some(L) = &mut self.layout { L.set_upstream(Some(Visible)); }
		self.value.set_extra(All);
		window.notify_text_selection_changed(&self.focus);

	}

	pub(super) fn batch(&mut self, Text: &str, Paste: bool, Delete: Option<(bool, bool)>, window: &mut Window, Cx: &mut Context<Self>) {

		let Before = self.value.clone();
		self.value.replace_many(Text, Paste, self.rows, Delete);
		self.replaced = None;
		self.commit(Before, false, window, Cx);

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn paste_distributes_lines_in_document_order_and_remembers_the_active_row() {

		let mut V = Value { text: "a\nb".into(), head: 3, anchor: 3, ..Default::default() };
		V.set_extra(vec![(1, 1), (1, 1)]);
		V.replace_many("猫\n😀\n", true, Some(Rows::List { min: 2, max: 8 }), None);
		assert_eq!(V.text.as_str(), "a猫\nb😀");
		assert_eq!(V.head, V.text.len());
		V.replace_many("", false, None, Some((true, false)));
		assert_eq!(V.text.as_str(), "a\nb");
		assert_eq!(V.carets().collect::<Vec<_>>(), [(3, 3), (1, 1)]);

	}

	#[test]
	fn wrapped_name_distributes_matching_lines_and_strips_breaks_otherwise() {

		let rows = Some(Rows::Name { max: 3 });
		let mut V = Value { text: "-".into(), ..Default::default() };
		V.set_extra(vec![(1, 1)]);
		V.replace_many("a\nb\n", true, rows, None);
		assert_eq!(V.text.as_str(), "a-b");
		V.replace_many("1\n2\n3", true, rows, None);
		assert_eq!(V.text.as_str(), "a123-b123");
		assert_eq!(V.carets().collect::<Vec<_>>(), [(4, 4), (9, 9)]);

	}

	#[test]
	fn overlapping_ranges_replace_the_same_bytes_once() {

		let mut V = Value { text: "abcde".into(), head: 1, anchor: 4, ..Default::default() };
		V.set_extra(vec![(0, 3)]);
		assert_eq!(V.copied(), "abcd");
		V.replace_many("x", false, None, None);
		assert_eq!(V.text.as_str(), "xe");
		assert!(V.extra.is_none());

	}
}
