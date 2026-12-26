use super::layout::{DOCK_PADDING, ICON_REST, SEPARATOR_WIDTH, icon_gap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
	Icon,
	Separator,
}

pub fn slot_spans(Slots: &[Slot], IconSizes: &[f32]) -> Vec<(f32, f32)> {

	let Gap = icon_gap();
	let mut X = DOCK_PADDING;
	let mut Icon = 0usize;
	let mut Out = Vec::with_capacity(Slots.len());
	for (I, S) in Slots.iter().enumerate() {
		if I > 0 {
			X += Gap;
		}
		let W = match S {
			Slot::Icon => {
				let W = IconSizes.get(Icon).copied().unwrap_or(ICON_REST);
				Icon += 1;
				W
			}
			Slot::Separator => SEPARATOR_WIDTH,
		};
		Out.push((X, W));
		X += W;
	}
	Out

}

pub fn icon_at(X: f32, Slots: &[Slot], IconSizes: &[f32]) -> Option<usize> {
	icon_at_spans(X, Slots, &slot_spans(Slots, IconSizes))
}

pub fn icon_at_spans(X: f32, Slots: &[Slot], Spans: &[(f32, f32)]) -> Option<usize> {

	let mut Icon = 0usize;
	let mut Icons: Vec<(usize, f32, f32)> = Vec::new();
	for (S, &(Sx, Sw)) in Slots.iter().zip(Spans) {
		if *S == Slot::Icon {
			Icons.push((Icon, Sx, Sx + Sw));
			Icon += 1;
		}
	}
	let First = Icons.first()?;
	let Last = Icons.last()?;
	if X < First.1 {
		return Some(First.0);
	}
	if X >= Last.2 {
		return Some(Last.0);
	}
	for (K, &(I, L, R)) in Icons.iter().enumerate() {
		if X >= L && X < R {
			return Some(I);
		}
		if let Some(&(J, Nl, _)) = Icons.get(K + 1)
			&& X >= R
			&& X < Nl
		{
			let Sep = Spans.iter().zip(Slots).any(|(&(Sx, Sw), S)| *S == Slot::Separator && X >= Sx && X < Sx + Sw);
			if Sep {
				return None;
			}
			return Some(if X - R < Nl - X { I } else { J });
		}
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	fn row() -> (Vec<Slot>, Vec<f32>) {
		(vec![Slot::Icon, Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon], vec![44.0; 5])
	}

	#[test]
	fn spans_follow_padding_gaps_and_sizes() {

		let (Slots, Sizes) = row();
		let S = slot_spans(&Slots, &Sizes);
		assert_eq!(S[0], (12.0, 44.0));
		assert_eq!(S[1], (66.0, 44.0));
		assert_eq!(S[2], (120.0, 44.0));
		assert_eq!(S[3], (174.0, 1.0));
		assert_eq!(S[4], (185.0, 44.0));
		assert_eq!(S[5], (239.0, 44.0));
		assert_eq!(S[5].0 + S[5].1 + 12.0, super::super::layout::middle_width(&Sizes, 1));
		let G = slot_spans(&Slots, &[44.0, 56.0, 44.0, 44.0, 44.0]);
		assert_eq!(G[2].0, 132.0);

	}

	#[test]
	fn hit_testing_picks_the_icon_under_the_pointer() {

		let (Slots, Sizes) = row();
		assert_eq!(icon_at(30.0, &Slots, &Sizes), Some(0));
		assert_eq!(icon_at(5.0, &Slots, &Sizes), Some(0), "the padding belongs to the first icon");
		assert_eq!(icon_at(80.0, &Slots, &Sizes), Some(1));
		assert_eq!(icon_at(500.0, &Slots, &Sizes), Some(4), "and the padding at the end to the last");
		assert_eq!(icon_at(58.0, &Slots, &Sizes), Some(0));
		assert_eq!(icon_at(64.0, &Slots, &Sizes), Some(1));
		assert_eq!(icon_at(174.5, &Slots, &Sizes), None);
		assert_eq!(icon_at(167.0, &Slots, &Sizes), Some(2));
		assert_eq!(icon_at(183.0, &Slots, &Sizes), Some(3));
		assert_eq!(icon_at(10.0, &[], &[]), None);

	}
}
