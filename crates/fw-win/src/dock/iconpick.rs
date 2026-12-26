use super::layout::ICON_REST;

pub const MIN_PX: u32 = 16;
pub const MAX_PX: u32 = 512;

pub const MAX_STEP: f32 = 1.3;

fn sane(V: f32) -> f32 {
	if V.is_finite() && V > 0.0 { V } else { 1.0 }
}

pub fn rest_px(Unit: f32) -> u32 {
	((ICON_REST * sane(Unit)).round() as u32).clamp(MIN_PX, MAX_PX)
}

pub fn peak_px(Unit: f32, Peak: f32) -> u32 {

	let Peak = if Peak.is_finite() { Peak.max(1.0) } else { 1.0 };
	((ICON_REST * Peak * sane(Unit)).ceil() as u32).clamp(rest_px(Unit), MAX_PX)

}

pub fn level_sizes(Rest: u32, Peak: u32) -> Vec<u32> {

	let Rest = Rest.clamp(MIN_PX, MAX_PX);
	let Peak = Peak.clamp(Rest, MAX_PX);
	if Peak == Rest {
		return vec![Rest];
	}
	let Ratio = Peak as f32 / Rest as f32;
	let Steps = ((Ratio.ln() / MAX_STEP.ln()).ceil().max(1.0) as u32).min(5);
	let mut Sizes: Vec<u32> = (0..=Steps).map(|I| (Rest as f32 * Ratio.powf(I as f32 / Steps as f32)).round() as u32).collect();
	Sizes[0] = Rest;
	Sizes[Steps as usize] = Peak;
	Sizes.dedup();
	Sizes

}

pub fn pick_level(Sizes: &[u32], Drawn: f32) -> usize {
	Sizes.iter().position(|&S| S as f32 + 0.75 >= Drawn).unwrap_or(Sizes.len().saturating_sub(1))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetVariant {
	pub px: u32,
	pub unplated: bool,
}

pub fn parse_asset(FileName: &str, Stem: &str, Ext: &str, BasePx: u32) -> Option<AssetVariant> {

	let Lower = FileName.to_ascii_lowercase();
	let Stem = Stem.to_ascii_lowercase();
	let Ext = format!(".{}", Ext.to_ascii_lowercase());
	let Middle = Lower.strip_prefix(Stem.as_str())?.strip_suffix(Ext.as_str())?;
	if Middle.is_empty() {
		return Some(AssetVariant { px: BasePx, unplated: false });
	}
	let (mut Scale, mut Target, mut Unplated) = (None, None, false);
	for Q in Middle.strip_prefix('.')?.split('_') {
		let (Key, Value) = Q.split_once('-')?;
		match (Key, Value) {
			("scale", V) => Scale = Some(V.parse::<u32>().ok().filter(|S| (1..=1000).contains(S))?),
			("targetsize", V) => Target = Some(V.parse::<u32>().ok().filter(|S| (1..=1024).contains(S))?),
			("altform", "unplated") => Unplated = true,
			("contrast", "standard") => {}
			_ => return None,
		}
	}
	let Px = match (Target, Scale) {
		(Some(T), _) => T,
		(None, Some(S)) => (BasePx * S).div_ceil(100),
		(None, None) => BasePx,
	};
	Some(AssetVariant { px: Px, unplated: Unplated })

}

pub const UNPLATED_ENOUGH_PX: u32 = 128;

pub fn choose_asset(V: &[AssetVariant], Need: u32) -> Option<usize> {

	let BestOf = |Pool: &[usize]| -> Option<usize> {
		let Enough = Pool.iter().copied().filter(|&I| V[I].px >= Need).min_by_key(|&I| V[I].px);
		Enough.or_else(|| Pool.iter().copied().max_by_key(|&I| V[I].px))
	};
	let All: Vec<usize> = (0..V.len()).collect();
	let Unplated: Vec<usize> = All.iter().copied().filter(|&I| V[I].unplated).collect();
	let Top = |Pool: &[usize]| Pool.iter().map(|&I| V[I].px).max().unwrap_or(0);
	if !Unplated.is_empty() && (Top(&Unplated) >= UNPLATED_ENOUGH_PX || Top(&Unplated) >= Top(&All)) {
		return BestOf(&Unplated);
	}
	let Plated: Vec<usize> = All.into_iter().filter(|&I| !V[I].unplated).collect();
	BestOf(&Plated)

}

pub fn newest_package(FullNames: &[String]) -> Option<usize> {

	let Version = |N: &str| -> Option<[u32; 4]> {
		let V = N.split('_').nth(1)?;
		let mut Parts = V.split('.').map(|P| P.parse::<u32>().ok());
		Some([Parts.next()??, Parts.next()??, Parts.next()??, Parts.next()??])
	};
	(0..FullNames.len()).max_by_key(|&I| Version(&FullNames[I]))

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestLogo {
	pub relative: String,
	pub base_px: u32,
}

pub fn manifest_logo(Xml: &str, AppId: &str) -> Option<ManifestLogo> {

	let Doc = roxmltree::Document::parse_with_options(Xml, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).ok()?;
	let Apps: Vec<_> = Doc.descendants().filter(|N| N.is_element() && N.tag_name().name() == "Application").collect();
	let App = Apps.iter().find(|a| a.attribute("Id").is_some_and(|Id| Id.eq_ignore_ascii_case(AppId))).or(Apps.first())?;
	let Visual = App.descendants().find(|N| N.is_element() && N.tag_name().name() == "VisualElements")?;
	[("Square44x44Logo", 44), ("Square30x30Logo", 30), ("Square150x150Logo", 150)]
		.into_iter()
		.find_map(|(Attr, BasePx)| Visual.attribute(Attr).filter(|V| !V.trim().is_empty()).map(|V| ManifestLogo { relative: V.trim().to_string(), base_px: BasePx }))

}

pub fn split_logo_path(Relative: &str) -> Option<(String, String, String)> {

	let (Dir, File) = Relative.rsplit_once(['\\', '/']).unwrap_or(("", Relative));
	let (Stem, Ext) = File.rsplit_once('.')?;
	(!Stem.is_empty() && !Ext.is_empty()).then(|| (Dir.to_string(), Stem.to_string(), Ext.to_string()))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
	pub width: u32,
	pub height: u32,
	pub bpp: u16,
}

impl FrameInfo {
	pub fn side(self) -> u32 {

		let S = self.width.max(self.height);
		if S == 0 { 256 } else { S }

	}
}

pub fn choose_frame(Frames: &[FrameInfo], Need: u32) -> Option<usize> {

	let Key = |I: usize| (Frames[I].side(), Frames[I].bpp);
	let Enough = (0..Frames.len()).filter(|&I| Frames[I].side() >= Need).min_by_key(|&I| (Frames[I].side(), std::cmp::Reverse(Frames[I].bpp)));
	Enough.or_else(|| (0..Frames.len()).max_by_key(|&I| Key(I)))

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::magnify::{MAX_PEAK, Strength};

	#[test]
	fn the_size_needed_is_rest_times_peak_times_the_unit() {

		assert_eq!(peak_px(1.0, MAX_PEAK), 69);
		assert_eq!(peak_px(1.25, MAX_PEAK), 86);
		assert_eq!(peak_px(1.5, MAX_PEAK), 103);
		assert_eq!(peak_px(2.0, MAX_PEAK), 137);
		assert_eq!(peak_px(0.85, MAX_PEAK), 58);
		assert_eq!(peak_px(1.2, MAX_PEAK), 82);
		assert_eq!(peak_px(1.4 * 1.5, MAX_PEAK), 144);
		assert_eq!(peak_px(1.0, Strength::Subtle.peak()), 55);
		assert_eq!(peak_px(1.0, Strength::Off.peak()), 44);
		assert_eq!(peak_px(0.0, MAX_PEAK), 69);
		assert_eq!(peak_px(f32::NAN, f32::NAN), 44);
		assert_eq!(peak_px(100.0, MAX_PEAK), MAX_PX);
		assert_eq!(rest_px(1.0), 44);
		assert_eq!(rest_px(1.25), 55);
		assert_eq!(rest_px(0.01), MIN_PX);

	}

	#[test]
	fn the_peak_is_never_smaller_than_the_rest_size() {
		for Unit in [0.5f32, 0.85, 1.0, 1.1, 1.25, 1.4, 1.5, 1.75, 2.0, 2.5, 3.0, 4.2] {
			for Peak in [0.5f32, 1.0, 1.25, 1.55] {
				assert!(peak_px(Unit, Peak) >= rest_px(Unit), "unit {Unit} peak {Peak}");
				assert!(peak_px(Unit, Peak) as f32 + 1.0 >= ICON_REST * Peak.max(1.0) * Unit || peak_px(Unit, Peak) == MAX_PX);
			}
		}
	}

	#[test]
	fn the_kept_sizes_step_down_by_no_more_than_the_limit() {

		assert_eq!(level_sizes(44, 44), vec![44]);
		assert_eq!(level_sizes(44, 69), vec![44, 55, 69]);
		assert_eq!(level_sizes(44, 55), vec![44, 55]);
		assert_eq!(level_sizes(88, 137), vec![88, 110, 137]);
		for Unit in [0.85f32, 1.0, 1.25, 1.5, 2.0, 2.8, 3.0] {
			for Peak in [1.0f32, 1.25, 1.55] {
				let Sizes = level_sizes(rest_px(Unit), peak_px(Unit, Peak));
				assert_eq!(Sizes[0], rest_px(Unit));
				assert_eq!(*Sizes.last().unwrap(), peak_px(Unit, Peak));
				for Pair in Sizes.windows(2) {
					assert!(Pair[1] > Pair[0], "ascending, no duplicates: {Sizes:?}");
					assert!(Pair[1] as f32 / Pair[0] as f32 <= MAX_STEP + 0.03, "{Sizes:?} at {Unit} x {Peak}");
				}
			}
		}
		assert_eq!(level_sizes(500, 20), vec![500]);
		assert!(level_sizes(1, 100000).len() <= 6, "a absurd range stays a short list");

	}

	#[test]
	fn a_drawn_size_takes_the_smallest_kept_picture_that_is_not_smaller() {

		let Sizes = [44, 55, 69];
		assert_eq!(pick_level(&Sizes, 44.0), 0);
		assert_eq!(pick_level(&Sizes, 30.0), 0, "the smallest, reduced");
		assert_eq!(pick_level(&Sizes, 44.6), 0, "less than a pixel of enlarging is not worth swapping for");
		assert_eq!(pick_level(&Sizes, 46.0), 1);
		assert_eq!(pick_level(&Sizes, 55.0), 1);
		assert_eq!(pick_level(&Sizes, 60.0), 2);
		assert_eq!(pick_level(&Sizes, 68.2), 2);
		assert_eq!(pick_level(&Sizes, 500.0), 2, "bigger than all: the biggest");
		assert_eq!(pick_level(&[44], 68.0), 0);
		assert_eq!(pick_level(&[], 68.0), 0);

	}

	#[test]
	fn logo_file_names_say_their_size_and_whether_they_are_unplated() {

		let P = |N: &str| parse_asset(N, "Square44x44Logo", "png", 44);
		let V = |Px, Unplated| Some(AssetVariant { px: Px, unplated: Unplated });
		assert_eq!(P("Square44x44Logo.png"), V(44, false));
		assert_eq!(P("Square44x44Logo.scale-100.png"), V(44, false));
		assert_eq!(P("Square44x44Logo.scale-200.png"), V(88, false));
		assert_eq!(P("Square44x44Logo.scale-400.png"), V(176, false));
		assert_eq!(P("Square44x44Logo.scale-125.png"), V(55, false));
		assert_eq!(P("Square44x44Logo.targetsize-256.png"), V(256, false));
		assert_eq!(P("Square44x44Logo.targetsize-48_altform-unplated.png"), V(48, true));
		assert_eq!(P("Square44x44Logo.altform-unplated_targetsize-256.png"), V(256, true));
		assert_eq!(P("SQUARE44X44LOGO.TARGETSIZE-24_ALTFORM-UNPLATED.PNG"), V(24, true), "a file system does not care about the case");
		assert_eq!(P("Square44x44Logo.scale-200_contrast-standard.png"), V(88, false));
		assert_eq!(P("Square44x44Logo.targetsize-48_altform-lightunplated.png"), None);
		assert_eq!(P("Square44x44Logo.scale-200_contrast-white.png"), None);
		assert_eq!(P("Square44x44Logo.scale-200_theme-light.png"), None);
		assert_eq!(P("Square44x44Logo.scale-200_language-en-us.png"), None);
		assert_eq!(P("Square150x150Logo.scale-200.png"), None);
		assert_eq!(P("Square44x44Logo.scale-200.jpg"), None);
		assert_eq!(P("Square44x44Logo.scale-abc.png"), None);
		assert_eq!(P("Square44x44Logo.scale-0.png"), None);
		assert_eq!(P("Square44x44Logo2.png"), None);
		assert_eq!(P("Square44x44Logo..png"), None);
		assert_eq!(parse_asset("Square150x150Logo.scale-200.png", "Square150x150Logo", "png", 150), V(300, false));

	}

	fn av(Px: u32, Unplated: bool) -> AssetVariant {
		AssetVariant { px: Px, unplated: Unplated }
	}

	#[test]
	fn the_logo_file_is_the_smallest_that_is_big_enough_and_unplated_when_there_is_one() {

		let V = [av(44, false), av(55, false), av(66, false), av(88, false), av(176, false), av(16, true), av(24, true), av(32, true), av(48, true), av(256, true)];
		assert_eq!(choose_asset(&V, 69), Some(9), "unplated 256 is the only unplated one with 69 px: reduced from it");
		assert_eq!(choose_asset(&V, 40), Some(8), "unplated 48");
		assert_eq!(choose_asset(&V, 500), Some(9), "nothing is big enough: the biggest");
		let Plated = [av(44, false), av(55, false), av(88, false), av(176, false)];
		assert_eq!(choose_asset(&Plated, 69), Some(2));
		assert_eq!(choose_asset(&Plated, 44), Some(0));
		assert_eq!(choose_asset(&Plated, 200), Some(3));
		let Short = [av(16, true), av(32, true), av(44, false), av(176, false)];
		assert_eq!(choose_asset(&Short, 103), Some(3));
		assert_eq!(choose_asset(&Short, 20), Some(2));
		let AllSmall = [av(32, true), av(48, true), av(44, false)];
		assert_eq!(choose_asset(&AllSmall, 103), Some(1));
		assert_eq!(choose_asset(&[], 44), None);
		assert_eq!(choose_asset(&[av(48, false), av(48, false)], 44), Some(0));

	}

	#[test]
	fn the_form_of_the_logo_does_not_change_with_the_size_needed() {

		let Upto48 = [av(16, true), av(24, true), av(48, true), av(44, false), av(88, false), av(176, false)];
		let Typical = [av(44, false), av(88, false), av(176, false), av(24, true), av(48, true), av(256, true)];
		let Plain = [av(44, false), av(88, false)];
		let Only = [av(32, true), av(48, true)];
		for (Name, V) in [("upto48", &Upto48[..]), ("typical", &Typical[..]), ("plain", &Plain[..]), ("only", &Only[..])] {
			let Forms: std::collections::HashSet<bool> = (16..=512).map(|Need| V[choose_asset(V, Need).unwrap()].unplated).collect();
			assert_eq!(Forms.len(), 1, "{Name}: one form for every size needed, got {Forms:?}");
		}
		assert!(!Upto48[choose_asset(&Upto48, 40).unwrap()].unplated, "plated files that are bigger win over unplated ones that stop at 48");
		assert!(Typical[choose_asset(&Typical, 40).unwrap()].unplated);

	}

	#[test]
	fn the_manifest_names_the_logo_of_the_application_asked_for() {

		let M = |Id: &str| manifest_logo(r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Identity Name="Vendor.Thing" Publisher="CN=Vendor" Version="1.2.3.4" />
  <Properties><Logo>Assets\StoreLogo.png</Logo></Properties>
  <Applications>
    <Application Id="Other" Executable="other.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Other" Square150x150Logo="Assets\Other150.png" Square44x44Logo="Assets\Other44.png" BackgroundColor="transparent" />
    </Application>
    <Application Id="App" Executable="thing.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Thing" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png" BackgroundColor="transparent">
        <uap:DefaultTile Wide310x150Logo="Assets\Wide.png" />
      </uap:VisualElements>
    </Application>
  </Applications>
</Package>"#, Id);
		let Logo = |P: &str, B| Some(ManifestLogo { relative: P.into(), base_px: B });
		assert_eq!(M("App"), Logo(r"Assets\Square44x44Logo.png", 44));
		assert_eq!(M("app"), Logo(r"Assets\Square44x44Logo.png", 44), "an id the dock keeps in lower case");
		assert_eq!(M("Other"), Logo(r"Assets\Other44.png", 44));
		assert_eq!(M("Missing"), Logo(r"Assets\Other44.png", 44), "an id the manifest does not list: the first application");
		let Old = r#"<Package><Applications><Application Id="X"><VisualElements Square150x150Logo="a\t150.png" Square30x30Logo="a\s30.png"/></Application></Applications></Package>"#;
		assert_eq!(manifest_logo(Old, "x"), Logo(r"a\s30.png", 30));
		let Tile = r#"<Package><Applications><Application Id="X"><VisualElements Square150x150Logo="a\t150.png"/></Application></Applications></Package>"#;
		assert_eq!(manifest_logo(Tile, "x"), Logo(r"a\t150.png", 150));
		assert_eq!(manifest_logo("<Package/>", "x"), None);
		assert_eq!(manifest_logo("not xml at all <", "x"), None);
		assert_eq!(manifest_logo(r#"<Package><Applications><Application Id="X"><VisualElements Square44x44Logo=" "/></Application></Applications></Package>"#, "x"), None);

	}

	#[test]
	fn a_logo_path_splits_into_folder_name_and_extension() {

		assert_eq!(split_logo_path(r"Assets\Square44x44Logo.png"), Some(("Assets".into(), "Square44x44Logo".into(), "png".into())));
		assert_eq!(split_logo_path("Assets/Sub/Logo.png"), Some(("Assets/Sub".into(), "Logo".into(), "png".into())));
		assert_eq!(split_logo_path("Logo.png"), Some((String::new(), "Logo".into(), "png".into())));
		assert_eq!(split_logo_path("Logo"), None);
		assert_eq!(split_logo_path(r"Assets\.png"), None);

	}

	#[test]
	fn the_newest_installed_version_of_a_package_is_taken() {

		let N = |S: &[&str]| newest_package(&S.iter().map(|S| S.to_string()).collect::<Vec<_>>());
		assert_eq!(N(&["A_1.0.0.0_x64__p", "A_1.10.0.0_x64__p", "A_1.9.0.0_x64__p"]), Some(1), "10 is more than 9");
		assert_eq!(N(&["A_2.0.0.0_x64__p"]), Some(0));
		assert_eq!(N(&["broken", "A_1.0.0.0_x64__p"]), Some(1));
		assert_eq!(N(&[]), None);

	}

	fn fr(W: u32, Bpp: u16) -> FrameInfo {
		FrameInfo { width: W, height: W, bpp: Bpp }
	}

	#[test]
	fn the_frame_is_the_smallest_that_is_big_enough_else_the_biggest() {

		let Frames = [fr(16, 32), fr(32, 32), fr(48, 32), fr(0, 32)];
		assert_eq!(Frames[3].side(), 256);
		assert_eq!(choose_frame(&Frames, 69), Some(3));
		assert_eq!(choose_frame(&Frames, 44), Some(2));
		assert_eq!(choose_frame(&Frames, 48), Some(2));
		assert_eq!(choose_frame(&Frames, 49), Some(3));
		assert_eq!(choose_frame(&Frames, 16), Some(0));
		let Old = [fr(16, 32), fr(32, 32)];
		assert_eq!(choose_frame(&Old, 103), Some(1));
		let Depth = [fr(32, 4), fr(32, 32), fr(32, 8)];
		assert_eq!(choose_frame(&Depth, 32), Some(1));
		assert_eq!(choose_frame(&Depth, 100), Some(1));
		assert_eq!(choose_frame(&[], 44), None);

	}
}
