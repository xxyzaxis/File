use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum PreviewPos {
	#[default]
	Right,
	Bottom,
}

impl PreviewPos {
	pub fn is_right(&self) -> bool {
		matches!(self, PreviewPos::Right)
	}
	pub fn key(self) -> &'static str {
		match self {
			PreviewPos::Right => "right",
			PreviewPos::Bottom => "bottom",
		}
	}
}

impl From<String> for PreviewPos {
	fn from(S: String) -> Self {
		if S.eq_ignore_ascii_case("bottom") { PreviewPos::Bottom } else { PreviewPos::Right }
	}
}

impl From<PreviewPos> for String {
	fn from(P: PreviewPos) -> Self {
		P.key().to_string()
	}
}

pub const LIST_MIN_W: f32 = 380.;

pub const BOTTOM_MIN_H: f32 = 120.;
pub const BOTTOM_MAX_H: f32 = 520.;
pub const BOTTOM_DEFAULT_H: f32 = 200.;
pub const LIST_MIN_H: f32 = 180.;
pub const BOTTOM_MIN_W: f32 = 560.;

pub fn right_fits(ViewportW: f32, SideW: f32, PaneW: f32) -> bool {
	ViewportW >= PaneW + LIST_MIN_W + SideW
}

pub fn list_min_h(Stacked: bool) -> f32 {
	if Stacked { 2. * LIST_MIN_H } else { LIST_MIN_H }
}

pub fn bottom_max(AreaH: f32, Stacked: bool) -> f32 {
	(AreaH - list_min_h(Stacked)).min(BOTTOM_MAX_H)
}

pub fn bottom_fits(AreaW: f32, AreaH: f32, Stacked: bool) -> bool {
	AreaW >= BOTTOM_MIN_W && bottom_max(AreaH, Stacked) >= BOTTOM_MIN_H
}

pub fn stored_height(H: f32) -> f32 {
	if H.is_finite() { H.clamp(BOTTOM_MIN_H, BOTTOM_MAX_H) } else { BOTTOM_DEFAULT_H }
}

pub fn bottom_height(Want: f32, AreaH: f32, AreaW: f32, Stacked: bool) -> Option<f32> {

	if !bottom_fits(AreaW, AreaH, Stacked) {
		return None;
	}
	Some(stored_height(Want).min(bottom_max(AreaH, Stacked)))

}

pub fn height_from_drag(AreaBottom: f32, PointerY: f32, AreaH: f32, Stacked: bool) -> f32 {

	let Max = bottom_max(AreaH, Stacked).max(BOTTOM_MIN_H);
	stored_height(AreaBottom - PointerY).min(Max)

}

pub const PICTURE_DEFAULT_H: f32 = 232.;
pub const PICTURE_HANDLER_DEFAULT_H: f32 = 420.;
pub const PICTURE_MIN_H: f32 = 120.;
pub const PICTURE_MAX_H: f32 = 2400.;

pub fn stored_picture_height(Stored: Option<f32>, DefaultH: f32) -> f32 {
	match Stored {
		Some(H) if H.is_finite() => H.clamp(PICTURE_MIN_H, PICTURE_MAX_H),
		_ => DefaultH.clamp(PICTURE_MIN_H, PICTURE_MAX_H),
	}
}

pub fn picture_height_from_drag(PointerY: f32, TopY: f32) -> f32 {
	stored_picture_height(Some(PointerY - TopY), PICTURE_DEFAULT_H)
}

pub const SPLITTER: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BottomLayout {
	pub list_h: f32,
	pub pane_h: Option<f32>,
}

pub fn bottom_layout(AreaW: f32, AreaH: f32, Want: f32, Stacked: bool) -> BottomLayout {
	match bottom_height(Want, AreaH, AreaW, Stacked) {
		Some(H) => BottomLayout { list_h: AreaH - H, pane_h: Some(H) },
		None => BottomLayout { list_h: AreaH, pane_h: None },
	}
}

pub const WIDE_PAD: f32 = 12.;
pub const WIDE_GAP: f32 = 16.;
pub const ACTIONS_RIGHT_FROM_W: f32 = 1100.;
pub const ACTIONS_W: f32 = 200.;
pub const ACTIONS_MIN_W: f32 = 96.;
pub const ACTIONS_MAX_W: f32 = 400.;

pub const AUDIO_MIN_W: f32 = 220.;
pub const BLOCK_MIN_W: f32 = 160.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualKind {
	Picture,
	Wide,
	Compact,
	Audio,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inner {
	pub visual_w: f32,
	pub visual_h: f32,
	pub props_w: f32,
	pub props_h: f32,
	pub actions_w: Option<f32>,
}

pub fn inner(W: f32, H: f32, Kind: VisualKind) -> Inner {

	let ContentH = (H - 2. * WIDE_PAD).max(48.);
	let ActionsW = (W >= ACTIONS_RIGHT_FROM_W).then_some(ACTIONS_W);
	let Reserved = 2. * WIDE_PAD + WIDE_GAP + PROP_MIN_COL_W + ActionsW.map_or(0., |A| A + WIDE_GAP);
	let VisualW = match Kind {
		VisualKind::Picture => (ContentH * 4. / 3.).clamp(96.0f32, 280.0f32).min((W * 0.34).max(96.0f32)),
		VisualKind::Wide => (ContentH * 16. / 9.).max(W * 0.4).clamp(96.0f32, 640.0f32).min((W * 0.55).max(96.0f32)),
		VisualKind::Compact => 96.0f32,
		VisualKind::Audio => (ContentH * 4. / 3.).clamp(96.0f32, 280.0f32).max(AUDIO_MIN_W),
	}
	.min((W - Reserved).max(96.0f32));
	let mut PropsW = W - 2. * WIDE_PAD - VisualW - WIDE_GAP;
	if let Some(A) = ActionsW {
		PropsW -= A + WIDE_GAP;
	}
	Inner { visual_w: VisualW, visual_h: ContentH, props_w: PropsW.max(0.), props_h: ContentH, actions_w: ActionsW }

}

pub const SPLIT_MIN: f32 = 0.15;
pub const SPLIT_MAX: f32 = 0.70;

pub fn stored_split(Share: f32) -> Option<f32> {
	Share.is_finite().then(|| Share.clamp(SPLIT_MIN, SPLIT_MAX))
}

pub fn split_from_drag(W: f32, PointerX: f32, ActionsW: Option<f32>) -> f32 {

	let Room = (W - 2. * WIDE_PAD - ActionsW.map_or(0., |A| A + WIDE_GAP)).max(1.);
	stored_split((PointerX - WIDE_PAD) / Room).unwrap_or(SPLIT_MIN)

}

fn visual_from_share(W: f32, Share: f32, ActionsW: Option<f32>, Min: f32) -> f32 {

	let Room = (W - 2. * WIDE_PAD - ActionsW.map_or(0., |A| A + WIDE_GAP)).max(0.);
	let Most = (Room - WIDE_GAP - PROP_MIN_COL_W).max(Min);
	(Room * stored_split(Share).unwrap_or(SPLIT_MIN)).clamp(Min, Most)

}

pub fn inner_split(W: f32, H: f32, Kind: VisualKind, Share: Option<f32>) -> Inner {

	let mut I = inner(W, H, Kind);
	let Some(S) = Share.and_then(stored_split) else { return I };
	let Min = match Kind {
		VisualKind::Audio => AUDIO_MIN_W,
		_ => 96.0f32,
	};
	I.visual_w = visual_from_share(W, S, I.actions_w, Min);
	I.props_w = (W - 2. * WIDE_PAD - I.visual_w - WIDE_GAP - I.actions_w.map_or(0., |A| A + WIDE_GAP)).max(0.);
	I

}

pub fn stored_actions_w(W: f32) -> Option<f32> {
	W.is_finite().then(|| W.clamp(ACTIONS_MIN_W, ACTIONS_MAX_W))
}

pub fn actions_from_drag(W: f32, PointerX: f32, VisualW: f32) -> f32 {

	let Room = (W - 2. * WIDE_PAD - VisualW - WIDE_GAP).max(0.);
	let Most = (Room - WIDE_GAP - PROP_MIN_COL_W).max(ACTIONS_MIN_W).min(ACTIONS_MAX_W);
	((W - WIDE_PAD) - PointerX).clamp(ACTIONS_MIN_W, Most)

}

pub fn inner_split_actions(W: f32, H: f32, Kind: VisualKind, Share: Option<f32>, Actions: Option<f32>) -> Inner {

	let mut I = inner_split(W, H, Kind, Share);
	let (Some(_), Some(Want)) = (I.actions_w, Actions) else { return I };
	let Room = (W - 2. * WIDE_PAD - I.visual_w - WIDE_GAP).max(0.);
	let Most = (Room - WIDE_GAP - PROP_MIN_COL_W).max(ACTIONS_MIN_W).min(ACTIONS_MAX_W);
	let A = stored_actions_w(Want).unwrap_or(ACTIONS_W).clamp(ACTIONS_MIN_W, Most);
	I.actions_w = Some(A);
	I.props_w = (Room - WIDE_GAP - A).max(0.);
	I

}

pub fn info_width(PropsW: f32, HasBlock: bool) -> f32 {

	if !HasBlock {
		return PropsW;
	}
	(PropsW * 0.5).max(PROP_MIN_COL_W).min(PropsW - WIDE_GAP - BLOCK_MIN_W).max(0.)

}

pub const TITLE_H: f32 = 24.;
pub const STACK_GAP: f32 = 6.;
pub const HASH_BTN_H: f32 = 32.;

pub fn props_avail_h(PropsH: f32, HashUnder: bool) -> f32 {

	let Button = if HashUnder { STACK_GAP + HASH_BTN_H } else { 0. };
	(PropsH - TITLE_H - STACK_GAP - Button).max(0.)

}

pub fn name_may_be_cut(Chars: usize, Width: f32) -> bool {
	Chars as f32 * 8. > Width
}

pub const PROP_ROW_H: f32 = 16.;
pub const PROP_GAP: f32 = 6.;
pub const PROP_MIN_COL_W: f32 = 240.;
pub const PROP_COL_GAP: f32 = 20.;
pub const PROP_MAX_COLS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct PropPlan {
	pub columns: Vec<Range<usize>>,
	pub col_w: f32,
	pub overflow: bool,
}

pub fn property_plan(AvailW: f32, AvailH: f32, Count: usize) -> PropPlan {

	if Count == 0 {
		return PropPlan { columns: Vec::new(), col_w: AvailW.max(0.), overflow: false };
	}
	let RowsFit = (((AvailH + PROP_GAP) / (PROP_ROW_H + PROP_GAP)).floor() as usize).max(1);
	let ByWidth = (((AvailW + PROP_COL_GAP) / (PROP_MIN_COL_W + PROP_COL_GAP)).floor() as usize).clamp(1, PROP_MAX_COLS);
	let Needed = Count.div_ceil(RowsFit);
	let Cols = Needed.clamp(1, ByWidth);
	let Per = Count.div_ceil(Cols);
	let Columns: Vec<Range<usize>> = (0..Cols).map(|C| (C * Per).min(Count)..((C + 1) * Per).min(Count)).filter(|R| !R.is_empty()).collect();
	let N = Columns.len().max(1) as f32;
	PropPlan { col_w: ((AvailW - (N - 1.) * PROP_COL_GAP) / N).max(0.), overflow: Per > RowsFit, columns: Columns }

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_position_is_stored_as_a_word_and_unknown_words_mean_right() {

		assert_eq!(serde_json::to_string(&PreviewPos::Bottom).unwrap(), "\"bottom\"");
		assert_eq!(serde_json::to_string(&PreviewPos::Right).unwrap(), "\"right\"");
		assert_eq!(serde_json::from_str::<PreviewPos>("\"bottom\"").unwrap(), PreviewPos::Bottom);
		assert_eq!(serde_json::from_str::<PreviewPos>("\"right\"").unwrap(), PreviewPos::Right);
		assert_eq!(serde_json::from_str::<PreviewPos>("\"left\"").unwrap(), PreviewPos::Right);
		assert_eq!(serde_json::from_str::<PreviewPos>("\"\"").unwrap(), PreviewPos::Right);
		assert_eq!(PreviewPos::default(), PreviewPos::Right);
		assert!(PreviewPos::Right.is_right() && !PreviewPos::Bottom.is_right());

	}

	#[test]
	fn the_right_rule_is_the_one_the_window_always_had() {

		assert_eq!(LIST_MIN_W, 380.);
		assert!(right_fits(1000., 232., 300.));
		assert!(right_fits(912., 232., 300.));
		assert!(!right_fits(911.9, 232., 300.));
		assert!(right_fits(680., 0., 300.));
		assert!(!right_fits(679., 0., 300.));
		assert!(right_fits(1400., 56., 720.));
		assert!(!right_fits(1155., 56., 720.));

	}

	#[test]
	fn the_bottom_pane_leaves_the_list_a_usable_height() {

		assert_eq!(bottom_max(600., false), 420.);
		assert_eq!(bottom_max(1200., false), 520.);
		assert_eq!(bottom_height(200., 600., 1000., false), Some(200.));
		assert_eq!(bottom_height(500., 600., 1000., false), Some(420.));
		assert_eq!(bottom_height(200., 300., 1000., false), Some(120.));
		assert_eq!(bottom_height(200., 299.9, 1000., false), None);
		assert_eq!(bottom_height(200., 800., BOTTOM_MIN_W - 1., false), None);
		assert_eq!(bottom_height(200., 800., BOTTOM_MIN_W, false), Some(200.));
		assert_eq!(bottom_height(10., 800., 1000., false), Some(120.));
		assert_eq!(bottom_height(f32::NAN, 800., 1000., false), Some(BOTTOM_DEFAULT_H));
		assert_eq!(stored_height(f32::INFINITY), BOTTOM_DEFAULT_H);
		assert_eq!(stored_height(9999.), 520.);
		for Stacked in [false, true] {
			for AreaH in (300..1600).step_by(7) {
				for Want in [0., 120., 200., 333., 520., 4000.] {
					if let Some(H) = bottom_height(Want, AreaH as f32, 1200., Stacked) {
						assert!((BOTTOM_MIN_H..=BOTTOM_MAX_H).contains(&H));
						assert!(AreaH as f32 - H >= list_min_h(Stacked), "stacked {Stacked} area {AreaH} want {Want} gave {H}");
					}
				}
			}
		}

	}

	#[test]
	fn two_stacked_lists_each_keep_a_usable_height() {

		assert_eq!(list_min_h(false), 180.);
		assert_eq!(list_min_h(true), 360.);
		assert_eq!(bottom_max(500., true), 140.);
		assert_eq!(bottom_height(300., 500., 1000., true), Some(140.));
		let Area = 500.;
		let H = bottom_height(520., Area, 1000., true).unwrap();
		assert!((Area - H) / 2. >= LIST_MIN_H);
		assert_eq!(bottom_height(200., 479.9, 1000., true), None);
		assert_eq!(bottom_height(200., 480., 1000., true), Some(120.));
		assert_eq!(bottom_height(520., 500., 1000., false), Some(320.));
		assert_eq!(height_from_drag(900., 0., 500., true), 140.);
		assert_eq!(height_from_drag(900., 0., 500., false), 320.);

	}

	#[test]
	fn dragging_the_splitter_up_makes_the_pane_taller() {

		assert_eq!(height_from_drag(900., 700., 700., false), 200.);
		assert_eq!(height_from_drag(900., 600., 700., false), 300.);
		assert_eq!(height_from_drag(900., 0., 700., false), 520.);
		assert_eq!(height_from_drag(900., 0., 500., false), 320.);
		assert_eq!(height_from_drag(900., 2000., 700., false), 120.);
		assert_eq!(height_from_drag(900., 700., 250., false), 120.);
		assert_eq!(height_from_drag(900., 100., 250., false), 120.);

	}

	#[test]
	fn the_bottom_layout_tiles_the_area_and_spans_its_width() {

		for Stacked in [false, true] {
			for H in [150., 200., 333., 520.] {
				let L = bottom_layout(900., 900., H, Stacked);
				let Pane = L.pane_h.unwrap();
				assert_eq!(L.list_h + Pane, 900.);
				assert!(L.list_h >= list_min_h(Stacked));
			}
		}
		let L = bottom_layout(1000., 290., 200., false);
		assert_eq!((L.pane_h, L.list_h), (None, 290.));
		let L = bottom_layout(BOTTOM_MIN_W - 1., 900., 200., false);
		assert_eq!(L.pane_h, None);

	}

	#[test]
	fn inside_a_low_pane_the_picture_is_at_the_left_and_the_actions_fit() {

		let I = inner(1200., 200., VisualKind::Picture);
		assert_eq!(I.visual_h, 176.);
		assert!((I.visual_w - 234.667).abs() < 0.01);
		assert_eq!(I.actions_w, Some(ACTIONS_W));
		assert!((I.props_w - (1200. - 24. - I.visual_w - 16. - 216.)).abs() < 0.01);
		let N = inner(900., 200., VisualKind::Picture);
		assert_eq!(N.actions_w, None);
		assert!((N.props_w - (900. - 24. - N.visual_w - 16.)).abs() < 0.01);
		let S = inner(BOTTOM_MIN_W, 400., VisualKind::Picture);
		assert!(S.visual_w <= BOTTOM_MIN_W * 0.34 + 0.01 || S.visual_w == 96.);
		assert!(inner(800., 120., VisualKind::Picture).visual_w >= 96.);
		for K in [VisualKind::Picture, VisualKind::Wide, VisualKind::Compact, VisualKind::Audio] {
			let T = inner(BOTTOM_MIN_W, 120., K);
			assert!(T.props_w > 0. && T.visual_h > 0., "{K:?}");
		}

	}

	#[test]
	fn a_video_or_document_box_gets_more_width_and_a_text_file_only_an_icon() {

		let Pic = inner(1000., 200., VisualKind::Picture).visual_w;
		let Wide = inner(1000., 200., VisualKind::Wide).visual_w;
		let Compact = inner(1000., 200., VisualKind::Compact).visual_w;
		assert!(Wide > Pic && Pic > Compact);
		assert_eq!(Compact, 96.);
		assert!((Wide - 400.).abs() < 0.01);
		assert!(inner(700., 520., VisualKind::Wide).visual_w <= 700. * 0.55 + 0.01);
		assert_eq!(inner(2400., 520., VisualKind::Wide).visual_w, 640.);
		assert!(inner(600., 200., VisualKind::Wide).props_w > 100.);

	}

	#[test]
	fn at_every_width_the_pane_can_be_shown_at_the_properties_and_blocks_keep_a_readable_column() {

		assert!(BOTTOM_MIN_W >= 2. * WIDE_PAD + 96.0f32 + WIDE_GAP + PROP_MIN_COL_W + WIDE_GAP + BLOCK_MIN_W);
		for Kind in [VisualKind::Picture, VisualKind::Wide, VisualKind::Compact, VisualKind::Audio] {
			for W in (BOTTOM_MIN_W as i32..2600).step_by(11) {
				for H in (BOTTOM_MIN_H as i32..=BOTTOM_MAX_H as i32).step_by(20) {
					let I = inner(W as f32, H as f32, Kind);
					assert!(I.props_w >= PROP_MIN_COL_W, "{Kind:?} {W}x{H}: props {}", I.props_w);
					if Kind == VisualKind::Compact {
						let Info = info_width(I.props_w, true);
						assert!(Info >= PROP_MIN_COL_W - 0.01, "{W}x{H}: info {Info}");
						let Block = I.props_w - Info - WIDE_GAP;
						assert!(Block >= BLOCK_MIN_W - 0.01, "{W}x{H}: block {Block}");
					}
					assert_eq!(info_width(I.props_w, false), I.props_w);
				}
			}
		}
		assert!(inner(420., 200., VisualKind::Wide).props_w >= PROP_MIN_COL_W);
		assert_eq!(info_width(424., true), 240.);

	}

	#[test]
	fn an_audio_box_is_wide_enough_for_the_player_bar() {

		for H in [120., 200., 360., 520.] {
			for W in [BOTTOM_MIN_W, 700., 1000., 1500.] {
				assert!(inner(W, H, VisualKind::Audio).visual_w >= AUDIO_MIN_W, "{W}x{H}");
			}
		}
		assert!(inner(1000., 120., VisualKind::Picture).visual_w < AUDIO_MIN_W);

	}

	#[test]
	fn the_stack_of_name_properties_and_button_is_counted_in_full() {

		assert_eq!(props_avail_h(176., false), 146.);
		assert_eq!(props_avail_h(176., true), 108.);
		assert_eq!(props_avail_h(10., true), 0.);
		let P = property_plan(600., props_avail_h(176., false), 7);
		let Need = |Rows: usize| Rows as f32 * PROP_ROW_H + Rows.saturating_sub(1) as f32 * PROP_GAP;
		for R in &P.columns {
			assert!(TITLE_H + STACK_GAP + Need(R.len()) <= 176., "{:?}", P.columns);
		}
		for Under in [false, true] {
			for Count in 0..30 {
				for H in [120., 176., 300., 496.] {
					let P = property_plan(900., props_avail_h(H - 24., Under), Count);
					if !P.overflow {
						let Tallest = P.columns.iter().map(|R| R.len()).max().unwrap_or(0);
						let Stack = TITLE_H + STACK_GAP + Need(Tallest) + if Under { STACK_GAP + HASH_BTN_H } else { 0. };
						assert!(Stack <= H - 24. + 0.01, "under {Under} count {Count} h {H}");
					}
				}
			}
		}

	}

	#[test]
	fn a_long_name_is_marked_for_a_tooltip() {

		assert!(!name_may_be_cut(10, 300.));
		assert!(name_may_be_cut(60, 300.));
		assert!(name_may_be_cut(1, 0.));

	}

	#[test]
	fn properties_use_as_few_columns_as_the_height_needs() {

		let P = property_plan(600., 176., 7);
		assert_eq!(P.columns, vec![0..7]);
		assert!(!P.overflow);
		let P = property_plan(600., 176., 12);
		assert_eq!(P.columns, vec![0..6, 6..12]);
		assert!(!P.overflow);
		assert_eq!(P.col_w, (600. - 20.) / 2.);
		let P = property_plan(800., 176., 17);
		assert_eq!(P.columns, vec![0..6, 6..12, 12..17]);
		let P = property_plan(250., 176., 12);
		assert_eq!(P.columns, vec![0..12]);
		assert!(P.overflow);
		let P = property_plan(2000., 40., 30);
		assert_eq!(P.columns.len(), 4);
		assert!(P.overflow);
		for Count in 0..40usize {
			for W in [200., 500., 900., 1600.] {
				for H in [20., 60., 176., 400.] {
					let P = property_plan(W, H, Count);
					let Flat: Vec<usize> = P.columns.iter().flat_map(|R| R.clone()).collect();
					assert_eq!(Flat, (0..Count).collect::<Vec<_>>(), "w {W} h {H} count {Count}");
					assert!(P.columns.len() <= PROP_MAX_COLS);
					assert!(P.col_w >= 0.);
				}
			}
		}
		assert!(property_plan(600., 176., 0).columns.is_empty());
		assert_eq!(property_plan(600., 5., 3).columns.len(), 2);

	}

	#[test]
	fn layouts_for_common_window_sizes() {

		println!("area        stacked  right fits  bottom: list h / pane h");
		for &(Aw, Ah) in &[(1280., 640.), (1600., 800.), (1920., 960.), (900., 500.), (700., 320.), (560., 280.), (380., 600.)] {
			for Stacked in [false, true] {
				let L = bottom_layout(Aw, Ah, BOTTOM_DEFAULT_H, Stacked);
				println!("{Aw}x{Ah}  {Stacked:7}  {:10}  {} / {:?}", right_fits(Aw + 232., 232., 300.), L.list_h, L.pane_h);
				assert!(L.list_h + L.pane_h.unwrap_or(0.) <= Ah + 0.001);
				if L.pane_h.is_some() {
					assert!(L.list_h >= list_min_h(Stacked) && Aw >= BOTTOM_MIN_W);
				}
			}
		}

	}

	#[test]
	fn a_stored_split_is_made_safe() {

		assert_eq!(stored_split(f32::NAN), None);
		assert_eq!(stored_split(f32::INFINITY), None);
		assert_eq!(stored_split(0.01), Some(SPLIT_MIN));
		assert_eq!(stored_split(0.99), Some(SPLIT_MAX));
		assert_eq!(stored_split(0.4), Some(0.4));

	}

	#[test]
	fn a_drag_gives_the_share_under_the_pointer() {

		let Mid = split_from_drag(1000., 500., None);
		assert!((Mid - 0.5).abs() < 0.01, "{Mid}");
		assert_eq!(split_from_drag(1000., 0., None), SPLIT_MIN);
		assert_eq!(split_from_drag(1000., 1000., None), SPLIT_MAX);
		assert!(split_from_drag(1400., 700., Some(ACTIONS_W)) > split_from_drag(1400., 700., None));

	}

	#[test]
	fn a_dragged_split_keeps_both_boxes_usable() {

		assert_ne!(inner_split(1400., 240., VisualKind::Picture, Some(0.5)).visual_w, inner(1400., 240., VisualKind::Picture).visual_w);
		let Big = inner_split(1400., 240., VisualKind::Wide, Some(0.99));
		assert!(Big.props_w >= PROP_MIN_COL_W, "{Big:?}");
		assert_eq!(Big.actions_w, Some(ACTIONS_W));
		assert!(inner_split(1400., 240., VisualKind::Picture, Some(0.)).visual_w >= 96.0f32);
		assert!(inner_split(1400., 240., VisualKind::Audio, Some(0.)).visual_w >= AUDIO_MIN_W);
		for Kind in [VisualKind::Picture, VisualKind::Wide, VisualKind::Compact, VisualKind::Audio] {
			for (W, H) in [(560., 120.), (900., 200.), (1400., 300.), (1920., 520.)] {
				assert_eq!(inner_split(W, H, Kind, None), inner(W, H, Kind), "{Kind:?} {W}x{H}");
			}
		}
		for Share in [0., 0.15, 0.35, 0.5, 0.7, 0.95, f32::NAN] {
			let I = inner_split(1200., 300., VisualKind::Picture, Some(Share));
			let Used = 2. * WIDE_PAD + I.visual_w + WIDE_GAP + I.props_w + I.actions_w.map_or(0., |A| A + WIDE_GAP);
			assert!(Used <= 1200. + 0.01, "share {Share}: {I:?}");
		}

	}

	#[test]
	fn the_actions_column_follows_its_own_drag() {

		for Share in [None, Some(0.3), Some(0.7)] {
			assert_eq!(
				inner_split_actions(1400., 240., VisualKind::Wide, Share, None),
				inner_split(1400., 240., VisualKind::Wide, Share)
			);
		}
		let A = inner_split_actions(1400., 240., VisualKind::Wide, Some(0.4), Some(300.));
		let B = inner_split_actions(1400., 240., VisualKind::Wide, Some(0.4), Some(120.));
		assert_eq!(A.visual_w, B.visual_w);
		assert_eq!(A.actions_w, Some(300.));
		assert_eq!(B.actions_w, Some(120.));
		assert!(A.props_w < B.props_w);
		assert!(A.props_w >= PROP_MIN_COL_W && B.props_w >= PROP_MIN_COL_W);
		assert_eq!(
			inner_split_actions(900., 240., VisualKind::Picture, None, Some(300.)),
			inner_split(900., 240., VisualKind::Picture, None)
		);

	}

	#[test]
	fn an_actions_drag_stays_between_its_limits_and_inside_the_pane() {
		for Share in [None, Some(0.2), Some(0.5), Some(0.9)] {
			for Want in [0., 1., 96., 200., 500., 5000., f32::NAN] {
				for W in [BOTTOM_MIN_W, 1100., 1400., 2200.] {
					let I = inner_split_actions(W, 240., VisualKind::Wide, Share, Some(Want));
					if let Some(A) = I.actions_w {
						assert!(A >= ACTIONS_MIN_W - 0.01 && A <= ACTIONS_MAX_W + 0.01, "w {W} want {Want}: {I:?}");
						assert!(I.props_w >= PROP_MIN_COL_W - 0.01, "w {W} want {Want}: {I:?}");
					}
					let Used = 2. * WIDE_PAD + I.visual_w + WIDE_GAP + I.props_w + I.actions_w.map_or(0., |A| A + WIDE_GAP);
					assert!(Used <= W + 0.01, "w {W} want {Want}: {I:?}");
				}
			}
		}
	}

	#[test]
	fn a_drag_gives_the_actions_width_under_the_pointer() {

		assert_eq!(actions_from_drag(1400., 1188., 400.), 200.);
		assert_eq!(actions_from_drag(1400., 1400., 400.), ACTIONS_MIN_W);
		assert_eq!(actions_from_drag(1400., 400., 300.), ACTIONS_MAX_W);
		let A = actions_from_drag(1400., 0., 500.);
		assert!(A <= 1400. - 2. * WIDE_PAD - 500. - 2. * WIDE_GAP - PROP_MIN_COL_W + 0.01, "{A}");

	}

	#[test]
	fn a_stored_actions_width_is_made_safe() {

		assert_eq!(stored_actions_w(f32::NAN), None);
		assert_eq!(stored_actions_w(f32::INFINITY), None);
		assert_eq!(stored_actions_w(0.), Some(ACTIONS_MIN_W));
		assert_eq!(stored_actions_w(f32::MAX), Some(ACTIONS_MAX_W));
		assert_eq!(stored_actions_w(240.), Some(240.));

	}

	#[test]
	fn the_picture_height_is_dragged_inside_its_limits() {

		assert_eq!(stored_picture_height(None, PICTURE_DEFAULT_H), PICTURE_DEFAULT_H);
		assert_eq!(stored_picture_height(None, PICTURE_HANDLER_DEFAULT_H), PICTURE_HANDLER_DEFAULT_H);
		assert_eq!(stored_picture_height(Some(f32::NAN), PICTURE_DEFAULT_H), PICTURE_DEFAULT_H);
		assert_eq!(stored_picture_height(Some(0.), PICTURE_DEFAULT_H), PICTURE_MIN_H);
		assert_eq!(stored_picture_height(Some(f32::MAX), PICTURE_DEFAULT_H), PICTURE_MAX_H);
		assert_eq!(stored_picture_height(Some(500.), PICTURE_DEFAULT_H), 500.);
		assert_eq!(picture_height_from_drag(380., 148.), PICTURE_DEFAULT_H);
		assert_eq!(picture_height_from_drag(600., 148.), 452.);
		assert_eq!(picture_height_from_drag(0., 148.), PICTURE_MIN_H);
		assert_eq!(picture_height_from_drag(9000., 148.), PICTURE_MAX_H);

	}
}
