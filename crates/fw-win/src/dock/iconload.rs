use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW, LoadResource, LockResource, SizeofResource};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, IMAGE_FLAGS, RT_GROUP_ICON, RT_ICON};
use windows::core::{BOOL, PCWSTR};

use super::iconpick::{self, AssetVariant, FrameInfo};
use super::model::IconSource;
use crate::thumbs::Bgra;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Used {
	PackageAsset,
	ProgramFrame,
	IconFile,
	Shell,
	ResourceApi,
	WindowIcon,
}

pub struct Loaded {
	pub levels: Vec<Bgra>,
	pub used: Used,
	pub native_px: u32,
	pub source: usize,
}

pub fn rank(Srcs: &[IconSource]) -> Vec<usize> {

	let Class = |S: &IconSource| match S {
		IconSource::Packaged(_) => 0,
		IconSource::Window(_) => 2,
		_ => 1,
	};
	let mut Order: Vec<usize> = (0..Srcs.len()).collect();
	Order.sort_by_key(|&I| Class(&Srcs[I]));
	Order

}

fn visible(Raw: &Bgra) -> bool {
	Raw.data.chunks_exact(4).any(|Pixel| Pixel[3] != 0)
}

fn is_office_host(path: &Path) -> bool {
	path.file_name().is_some_and(|Name| Name.eq_ignore_ascii_case("soffice.bin"))
}

pub fn load_levels(Srcs: &[IconSource], Sizes: &[u32]) -> anyhow::Result<Loaded> {
	load_levels_with(Srcs, Sizes, fetch)
}

fn load_levels_with(Srcs: &[IconSource], Sizes: &[u32], Get: impl Fn(&IconSource, u32) -> anyhow::Result<(Bgra, Used)>) -> anyhow::Result<Loaded> {

	let Need = Sizes.iter().copied().max().ok_or_else(|| anyhow::anyhow!("no size asked for"))?;
	let mut FirstError = None;
	for I in order(Srcs) {
		match Get(&Srcs[I], Need) {
			Ok((Raw, _)) if !visible(&Raw) => {
				FirstError.get_or_insert_with(|| anyhow::anyhow!("transparent dock icon"));
			}
			Ok((Raw, Used)) => {
				let NativePx = Raw.width.max(Raw.height);
				return Ok(Loaded { levels: super::resample::levels(&Raw, Sizes), used: Used, native_px: NativePx, source: I });
			}
			Err(E) => {
				log::debug!("dock icon: {:?} failed: {E:#}", Srcs[I]);
				FirstError.get_or_insert(E);
			}
		}
	}
	Err(FirstError.unwrap_or_else(|| anyhow::anyhow!("no icon source")))

}

pub fn order(Srcs: &[IconSource]) -> Vec<usize> {

	let mut order = rank(Srcs);
	if Srcs.iter().any(|S| matches!(S, IconSource::File(p) | IconSource::Resource { file: p, .. } if is_office_host(p))) {
		order.sort_by_key(|&I| !matches!(Srcs[I], IconSource::Window(_)));
		return order;
	}
	if let Some(Own) = own_window_icon(Srcs) {
		if let Some(At) = order.iter().position(|&I| I == Own) {
			order.remove(At);
			order.insert(0, Own);
		}
	}
	order

}

fn own_window_icon(Srcs: &[IconSource]) -> Option<usize> {

	let Windows: Vec<usize> = Srcs.iter().enumerate().filter_map(|(I, S)| matches!(S, IconSource::Window(_)).then_some(I)).collect();
	let [Window] = Windows.as_slice() else { return None };
	let Program = match Srcs.first() {
		Some(IconSource::File(P)) if is_program(P) => P,
		_ => return None,
	};
	let H = match &Srcs[*Window] {
		IconSource::Window(H) => *H,
		_ => return None,
	};
	window_icon_differs(Program, H).then_some(*Window)

}

fn window_icon_differs(Program: &Path, Window: isize) -> bool {

	let Some(Own) = super::icons::window_icon(Window, 32u32) else { return false };
	differs_from_program(&Own, |Px| program_frame(Program, 0, Px))

}

fn differs_from_program(Own: &Bgra, Frame: impl Fn(u32) -> Option<Bgra>) -> bool {

	let Some(App) = Frame(32u32) else { return false };
	if !replaced_logo(Own, &App) {
		return false;
	}
	let Need = Own.width.max(Own.height);
	Need <= App.width.max(App.height) || Frame(Need).is_none_or(|Larger| replaced_logo(Own, &Larger))

}

fn replaced_logo(a: &Bgra, B: &Bgra) -> bool {

	let (a, B) = (super::resample::square(a, 32u32), super::resample::square(B, 32u32));
	let Differing = a.data.chunks_exact(4).zip(B.data.chunks_exact(4)).filter(|(P, Q)| P.iter().zip(Q.iter()).any(|(X, Y)| X.abs_diff(*Y) > 24)).count();
	Differing * 10 > 6 * (32u32 * 32u32) as usize

}

#[cfg(test)]
fn same_picture(a: &Bgra, B: &Bgra) -> bool {

	let (a, B) = (super::resample::square(a, 32u32), super::resample::square(B, 32u32));
	let mut Differing = 0usize;
	for (P, Q) in a.data.chunks_exact(4).zip(B.data.chunks_exact(4)) {
		if P.iter().zip(Q).any(|(X, Y)| X.abs_diff(*Y) > 24) {
			Differing += 1;
		}
	}
	Differing * 10 <= (32u32 * 32u32) as usize

}

fn is_program(P: &Path) -> bool {
	matches!(ext_of(P).as_str(), "exe" | "dll" | "scr" | "cpl" | "ocx" | "mui")
}

pub fn load_one(Srcs: &[IconSource], Px: u32) -> anyhow::Result<Bgra> {
	Ok(load_levels(Srcs, &[Px])?.levels.remove(0))
}

fn shell_ask(Need: u32) -> u32 {
	if Need > 48u32 { 256 } else { Need }
}

pub fn fetch(Src: &IconSource, Need: u32) -> anyhow::Result<(Bgra, Used)> {

	if let IconSource::File(path) | IconSource::Resource { file: path, .. } = Src
		&& is_office_host(path) {
		anyhow::ensure!(!crate::folder_custom::icon_on_another_computer(path, None), "remote icon");
		return fetch(&IconSource::File(path.with_file_name("soffice.exe")), Need);
	}
	let Shell = |Used: Used| super::icons::raw_icon(Src, shell_ask(Need)).map(|B| (B, Used));
	match Src {
		IconSource::Packaged(Id) => match package_logo(Id, Need) {
			Some(Logo) => Ok((Logo.bgra, Used::PackageAsset)),
			None => Shell(Used::Shell),
		},
		IconSource::File(P) if Need > 48u32 => match from_file(P, 0, Need) {
			Some(R) => Ok(R),
			None => Shell(Used::Shell),
		},
		IconSource::Resource { file: File, index: Index } if Need > 48u32 => match from_file(File, *Index, Need) {
			Some(R) => Ok(R),
			None => Shell(Used::Shell),
		},
		IconSource::Resource { .. } => Shell(Used::ResourceApi),
		IconSource::Window(_) => Shell(Used::WindowIcon),
		IconSource::File(_) | IconSource::Shell(_) => Shell(Used::Shell),
	}

}

pub fn fetch_without_shell(Src: &IconSource, Need: u32) -> Option<(Used, u32)> {
	match Src {
		IconSource::Packaged(Id) => package_logo(Id, Need).map(|L| (Used::PackageAsset, L.bgra.width)),
		IconSource::File(P) if Need > 48u32 => from_file(P, 0, Need).map(|(B, U)| (U, B.width.max(B.height))),
		IconSource::Resource { file: File, index: Index } if Need > 48u32 => from_file(File, *Index, Need).map(|(B, U)| (U, B.width.max(B.height))),
		IconSource::Window(_) => super::icons::raw_icon(Src, Need).ok().map(|B| (Used::WindowIcon, B.width.max(B.height))),
		_ => None,
	}
}

fn ext_of(P: &Path) -> String {
	P.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn from_file(P: &Path, Index: i32, Need: u32) -> Option<(Bgra, Used)> {
	match ext_of(P).as_str() {
		"ico" => ico_file(P).map(|B| (B, Used::IconFile)),
		"exe" | "dll" | "scr" | "cpl" | "ocx" | "mui" => program_frame(P, Index, Need).map(|B| (B, Used::ProgramFrame)),
		_ => None,
	}
}

fn ico_file(P: &Path) -> Option<Bgra> {

	let Img = image::ImageReader::open(P).ok()?.with_guessed_format().ok()?.decode().ok()?;
	Some(rgba_to_bgra(Img.to_rgba8()))

}

fn rgba_to_bgra(Img: image::RgbaImage) -> Bgra {

	let (Width, Height) = Img.dimensions();
	let mut Data = Img.into_raw();
	Data.as_chunks_mut::<4>().0.iter_mut().for_each(|P| P.swap(0, 2));
	Bgra { width: Width, height: Height, data: Data }

}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ResName {
	Id(u16),
	Text(Vec<u16>),
}

impl ResName {
	fn pcwstr(&self, Text: &mut Vec<u16>) -> PCWSTR {
		match self {
			ResName::Id(Id) => PCWSTR(*Id as usize as *const u16),
			ResName::Text(t) => {
				Text.clear();
				Text.extend_from_slice(t);
				Text.push(0);
				PCWSTR(Text.as_ptr())
			}
		}
	}
}

unsafe extern "system" fn collect_name(_: HMODULE, _: PCWSTR, Name: PCWSTR, Lparam: isize) -> BOOL {

	let Names = unsafe { &mut *(Lparam as *mut Vec<ResName>) };
	let Raw = Name.0 as usize;
	Names.push(if Raw >> 16 == 0 { ResName::Id(Raw as u16) } else { ResName::Text(unsafe { Name.as_wide() }.to_vec()) });
	BOOL(1)

}

fn group_names(Module: HMODULE) -> Vec<ResName> {

	let mut Names: Vec<ResName> = Vec::new();
	unsafe {
		let _ = EnumResourceNamesW(Some(Module), RT_GROUP_ICON, Some(collect_name), &mut Names as *mut Vec<ResName> as isize);
	}
	Names

}

fn resource_bytes(Module: HMODULE, Name: &ResName, Kind: PCWSTR) -> Option<Vec<u8>> {

	let mut Text = Vec::new();
	unsafe {
		let Res = FindResourceW(Some(Module), Name.pcwstr(&mut Text), Kind);
		if Res.is_invalid() {
			return None;
		}
		let Size = SizeofResource(Some(Module), Res) as usize;
		let Global = LoadResource(Some(Module), Res).ok()?;
		let Ptr = LockResource(Global) as *const u8;
		(!Ptr.is_null() && Size > 0 && Size < 64 << 20).then(|| std::slice::from_raw_parts(Ptr, Size).to_vec())
	}

}

struct GroupEntry {
	info: FrameInfo,
	id: u16,
}

fn parse_group(Bytes: &[u8]) -> Vec<GroupEntry> {

	if Bytes.len() < 6 || u16::from_le_bytes([Bytes[2], Bytes[3]]) != 1 {
		return Vec::new();
	}
	let Count = u16::from_le_bytes([Bytes[4], Bytes[5]]) as usize;
	(0..Count)
		.filter_map(|I| {
			let E = Bytes.get(6 + I * 14..6 + I * 14 + 14)?;
			Some(GroupEntry {
				info: FrameInfo { width: E[0] as u32, height: E[1] as u32, bpp: u16::from_le_bytes([E[6], E[7]]) },
				id: u16::from_le_bytes([E[12], E[13]]),
			})
		})
		.collect()

}

fn pick_group(Names: &[ResName], Index: i32) -> Option<ResName> {
	if Index >= 0 {
		Names.get(Index as usize).cloned()
	} else {
		let Id = Index.unsigned_abs();
		u16::try_from(Id).ok().map(ResName::Id).filter(|N| Names.contains(N))
	}
}

pub fn program_frames(P: &Path, Index: i32) -> Option<Vec<FrameInfo>> {
	with_module(P, |Module| {
		let Group = pick_group(&group_names(Module), Index)?;
		Some(parse_group(&resource_bytes(Module, &Group, RT_GROUP_ICON)?).into_iter().map(|E| E.info).collect())
	})
}

pub fn has_own_icon(P: &Path) -> bool {

	if is_picture_file(P) {
		return P.is_file();
	}
	program_frames(P, 0).is_some_and(|F| !F.is_empty())

}

pub fn is_picture_file(P: &Path) -> bool {
	P.extension().is_some_and(|E| ["ico", "png", "bmp", "jpg", "jpeg", "gif", "webp"].iter().any(|X| E.eq_ignore_ascii_case(X)))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct OwnIconKey {
	path: PathBuf,
	modified: Option<SystemTime>,
}

fn own_icon_cache() -> &'static Mutex<HashMap<OwnIconKey, bool>> {

	static CACHE: OnceLock<Mutex<HashMap<OwnIconKey, bool>>> = OnceLock::new();
	CACHE.get_or_init(|| Mutex::new(HashMap::new()))

}

fn remembered_own_icon(P: &Path, Probe: impl FnOnce(&Path) -> bool) -> bool {

	let Key = OwnIconKey {
		path: P.to_path_buf(),
		modified: std::fs::metadata(P).and_then(|M| M.modified()).ok(),
	};
	let Cache = own_icon_cache();
	if let Some(Answer) = Cache.lock().unwrap_or_else(|E| E.into_inner()).get(&Key) {
		return *Answer;
	}
	let Answer = Probe(P);
	let mut Cache = Cache.lock().unwrap_or_else(|E| E.into_inner());
	if Cache.len() >= 256 {
		Cache.clear();
	}
	Cache.insert(Key, Answer);
	Answer

}

pub fn has_own_icon_cached(P: &Path) -> bool {
	remembered_own_icon(P, has_own_icon)
}

fn with_module<T>(P: &Path, F: impl FnOnce(HMODULE) -> Option<T>) -> Option<T> {

	let W = crate::wide::wide(P);
	let Module = unsafe { LoadLibraryExW(PCWSTR(W.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE) }.ok()?;
	let R = F(Module);
	unsafe {
		let _ = FreeLibrary(Module);
	}
	R

}

fn program_frame(P: &Path, Index: i32, Need: u32) -> Option<Bgra> {
	with_module(P, |Module| {
		let Group = pick_group(&group_names(Module), Index)?;
		let Entries = parse_group(&resource_bytes(Module, &Group, RT_GROUP_ICON)?);
		let Infos: Vec<FrameInfo> = Entries.iter().map(|E| E.info).collect();
		let Chosen = &Entries[iconpick::choose_frame(&Infos, Need)?];
		let Bytes = resource_bytes(Module, &ResName::Id(Chosen.id), RT_ICON)?;
		decode_frame(&Bytes, Chosen.info.side())
	})
}

fn decode_frame(Bytes: &[u8], Side: u32) -> Option<Bgra> {

	if Bytes.starts_with(b"\x89PNG") {
		let Img = image::load_from_memory_with_format(Bytes, image::ImageFormat::Png).ok()?;
		return Some(rgba_to_bgra(Img.to_rgba8()));
	}
	unsafe {
		let Icon = CreateIconFromResourceEx(Bytes, true, 0x0003_0000, Side as i32, Side as i32, IMAGE_FLAGS(0)).ok()?;
		let R = super::icons::hicon_to_bgra(Icon);
		let _ = DestroyIcon(Icon);
		R
	}

}

unsafe extern "system" {
	fn GetPackagesByPackageFamily(family: *const u16, count: *mut u32, full_names: *mut *mut u16, buffer_len: *mut u32, buffer: *mut u16) -> u32;
	fn GetPackagePathByFullName(full_name: *const u16, len: *mut u32, path: *mut u16) -> u32;
}

fn wide_nul(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn package_dir(Family: &str) -> Option<PathBuf> {

	let Full = package_full_names(Family);
	package_path(&Full[iconpick::newest_package(&Full)?])

}

pub fn package_full_names(Family: &str) -> Vec<String> {

	let Family = wide_nul(Family);
	let (mut Count, mut BufLen) = (0u32, 0u32);
	let R = unsafe { GetPackagesByPackageFamily(Family.as_ptr(), &mut Count, std::ptr::null_mut(), &mut BufLen, std::ptr::null_mut()) };
	if R != 122u32 || Count == 0 || BufLen == 0 || Count > 64 || BufLen > 1 << 16 {
		return Vec::new();
	}
	let mut Names: Vec<*mut u16> = vec![std::ptr::null_mut(); Count as usize];
	let mut Buffer = vec![0u16; BufLen as usize];
	let R = unsafe { GetPackagesByPackageFamily(Family.as_ptr(), &mut Count, Names.as_mut_ptr(), &mut BufLen, Buffer.as_mut_ptr()) };
	if R != 0 {
		return Vec::new();
	}
	Names
		.iter()
		.take(Count as usize)
		.filter(|P| !P.is_null())
		.map(|&P| {
			let S = PCWSTR(P);
			String::from_utf16_lossy(unsafe { S.as_wide() })
		})
		.collect()

}

pub fn package_path(Full: &str) -> Option<PathBuf> {

	let Wide = wide_nul(Full);
	let mut Len = 0u32;
	let R = unsafe { GetPackagePathByFullName(Wide.as_ptr(), &mut Len, std::ptr::null_mut()) };
	if R != 122u32 || Len == 0 || Len > 1 << 15 {
		return None;
	}
	let mut path = vec![0u16; Len as usize];
	let R = unsafe { GetPackagePathByFullName(Wide.as_ptr(), &mut Len, path.as_mut_ptr()) };
	(R == 0 && Len > 1).then(|| PathBuf::from(String::from_utf16_lossy(&path[..(Len - 1) as usize])))

}

pub struct PackageAssets {
	pub dir: PathBuf,
	pub assets: PathBuf,
	pub files: Vec<(PathBuf, AssetVariant)>,
}

pub fn package_assets(Aumid: &str) -> Option<PackageAssets> {

	let (Family, AppId) = Aumid.split_once('!')?;
	let Dir = package_dir(Family)?;
	let Xml = std::fs::read_to_string(Dir.join("AppxManifest.xml")).ok()?;
	let Logo = iconpick::manifest_logo(&Xml, AppId)?;
	let (Folder, Stem, Ext) = iconpick::split_logo_path(&Logo.relative)?;
	let Assets = if Folder.is_empty() { Dir.clone() } else { Dir.join(Folder.replace('/', "\\")) };
	let mut Files = Vec::new();
	for Entry in std::fs::read_dir(&Assets).ok()?.flatten() {
		let Name = Entry.file_name().to_string_lossy().into_owned();
		if let Some(V) = iconpick::parse_asset(&Name, &Stem, &Ext, Logo.base_px) {
			Files.push((Entry.path(), V));
		}
	}
	(!Files.is_empty()).then_some(PackageAssets { dir: Dir, assets: Assets, files: Files })

}

pub struct PackageLogo {
	pub bgra: Bgra,
	pub variant: AssetVariant,
}

pub fn package_logo(Aumid: &str, Need: u32) -> Option<PackageLogo> {

	let Found = package_assets(Aumid)?;
	let Variants: Vec<AssetVariant> = Found.files.iter().map(|(_, V)| V.clone()).collect();
	let mut Left: Vec<usize> = (0..Variants.len()).collect();
	while !Left.is_empty() {
		let Pool: Vec<AssetVariant> = Left.iter().map(|&I| Variants[I].clone()).collect();
		let Pick = Left[iconpick::choose_asset(&Pool, Need)?];
		let (path, Variant) = &Found.files[Pick];
		if let Some(Img) = std::fs::read(path).ok().and_then(|B| image::load_from_memory_with_format(&B, image::ImageFormat::Png).ok()) {
			return Some(PackageLogo { bgra: rgba_to_bgra(Img.to_rgba8()), variant: Variant.clone() });
		}
		Left.retain(|&I| I != Pick);
	}
	None

}

pub fn package_unplated_file(Family: &str, Relative: &str, Px: u32) -> Option<Bgra> {

	let Dir = package_dir(Family)?;
	let (Folder, Stem, Ext) = iconpick::split_logo_path(Relative)?;
	let Assets = if Folder.is_empty() { Dir } else { Dir.join(Folder.replace('/', "\\")) };
	let Files: Vec<(PathBuf, AssetVariant)> = std::fs::read_dir(&Assets)
		.ok()?
		.flatten()
		.filter_map(|E| {
			let V = iconpick::parse_asset(&E.file_name().to_string_lossy(), &Stem, &Ext, 44)?;
			V.unplated.then(|| (E.path(), V))
		})
		.collect();
	let Variants: Vec<AssetVariant> = Files.iter().map(|(_, V)| V.clone()).collect();
	let (path, _) = &Files[iconpick::choose_asset(&Variants, Px)?];
	let Img = image::load_from_memory_with_format(&std::fs::read(path).ok()?, image::ImageFormat::Png).ok()?;
	Some(super::resample::square(&rgba_to_bgra(Img.to_rgba8()), Px))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_chain_is_tried_with_the_package_first_and_the_windows_last() {

		let Srcs = [IconSource::File("a.exe".into()), IconSource::Window(1), IconSource::Window(2), IconSource::Packaged("p_x!a".into()), IconSource::Shell("s".into())];
		assert_eq!(rank(&Srcs), vec![3, 0, 4, 1, 2], "stable inside each class");
		assert_eq!(rank(&[]), Vec::<usize>::new());
		assert_eq!(rank(&[IconSource::File("a.exe".into())]), vec![0]);

	}

	fn group_bytes(Entries: &[(u8, u8, u16, u16)]) -> Vec<u8> {

		let mut B = vec![0, 0, 1, 0];
		B.extend((Entries.len() as u16).to_le_bytes());
		for &(W, H, Bpp, Id) in Entries {
			B.extend([W, H, 0, 0, 1, 0]);
			B.extend(Bpp.to_le_bytes());
			B.extend(1234u32.to_le_bytes());
			B.extend(Id.to_le_bytes());
		}
		B

	}

	#[test]
	fn a_group_directory_is_read_as_the_system_writes_it() {

		let G = parse_group(&group_bytes(&[(16, 16, 32, 1), (48, 48, 32, 2), (0, 0, 32, 3)]));
		assert_eq!(G.len(), 3);
		assert_eq!((G[1].info.side(), G[1].id), (48, 2));
		assert_eq!((G[2].info.side(), G[2].id, G[2].info.bpp), (256, 3, 32));
		let Infos: Vec<FrameInfo> = G.iter().map(|E| E.info).collect();
		assert_eq!(iconpick::choose_frame(&Infos, 69), Some(2));
		assert!(parse_group(&[0, 0, 2, 0, 1, 0]).is_empty());
		assert_eq!(parse_group(&group_bytes(&[(16, 16, 32, 1)])[..10]).len(), 0);
		assert!(parse_group(&[]).is_empty());

	}

	#[test]
	fn an_icon_index_is_a_position_or_minus_a_resource_id() {

		let Names = [ResName::Id(1), ResName::Id(100), ResName::Text(vec![65])];
		assert_eq!(pick_group(&Names, 0), Some(ResName::Id(1)));
		assert_eq!(pick_group(&Names, 2), Some(ResName::Text(vec![65])));
		assert_eq!(pick_group(&Names, 3), None);
		assert_eq!(pick_group(&Names, -100), Some(ResName::Id(100)));
		assert_eq!(pick_group(&Names, -7), None, "no such resource");
		assert_eq!(pick_group(&[], 0), None);

	}

	#[test]
	fn nothing_to_ask_for_is_an_error() {

		assert!(load_levels(&[IconSource::File("x".into())], &[]).is_err());
		assert!(load_levels(&[], &[44]).is_err());

	}

	#[test]
	fn the_same_logo_from_two_sources_is_the_same_picture() {

		let a = Bgra { width: 32, height: 32, data: vec![200; 32 * 32 * 4] };
		let B = Bgra { width: 48, height: 48, data: vec![200; 48 * 48 * 4] };
		assert!(same_picture(&a, &B), "the same plain picture at two sizes");
		let mut Colour = a.clone();
		Colour.data.chunks_exact_mut(4).for_each(|P| P[0] = 10);
		assert!(!same_picture(&a, &Colour), "another colour is another picture");
		let mut Edges = a.clone();
		Edges.data.chunks_exact_mut(4).take(100).for_each(|P| P[1] = 0);
		assert!(same_picture(&a, &Edges), "10 % of the pixels may differ: 3 % did");
		let mut Other = a.clone();
		Other.data.chunks_exact_mut(4).take(400).for_each(|P| P[1] = 0);
		assert!(!same_picture(&a, &Other), "more than 10 % is a different picture");

	}

	#[test]
	fn a_window_can_match_the_larger_drawing_of_the_program_icon() {

		let Solid = |Side: u32, Value: u8| Bgra { width: Side, height: Side, data: [Value, 0, 0, 255].repeat((Side * Side) as usize) };
		let Window = Solid(40, 200);
		let Program = |Need| match Need {
			32 => Some(Solid(32, 10)),
			40 => Some(Solid(48, 200)),
			_ => panic!("unexpected frame request: {Need}"),
		};
		assert!(!differs_from_program(&Window, Program));
		assert!(differs_from_program(&Solid(40, 100), Program), "a different logo still leads");
		assert!(!differs_from_program(&Window, |Need| {
			assert_eq!(Need, 32, "a match needs only one read");
			Some(Solid(32, 200))
		}));

	}

	#[test]
	fn only_another_apps_logo_on_a_window_leads_not_a_badged_variant() {

		let N = (32u32 * 32u32) as usize;
		let Plain = Bgra { width: 32u32, height: 32u32, data: [40u8, 80, 160, 255].repeat(N) };
		let With = |Share: usize| {
			let mut B = Plain.clone();
			for Px in B.data.chunks_exact_mut(4).take(N * Share / 100) {
				Px.copy_from_slice(&[240, 240, 20, 255]);
			}
			B
		};
		assert!(!replaced_logo(&Plain, &With(36)), "a browser's profile badge (36 % measured on Chrome) keeps the program's sharp frames");
		assert!(replaced_logo(&Plain, &With(95)), "a mini program's logo in its runtime's window (95 %) leads");
		assert!(!replaced_logo(&Plain, &Plain));

	}

	#[test]
	fn only_a_program_s_own_file_is_compared_with_a_window_s_icon() {

		assert!(is_program(Path::new(r"C:\x\a.exe")) && is_program(Path::new(r"C:\x\a.dll")));
		assert!(!is_program(Path::new(r"C:\x\a.ico")) && !is_program(Path::new(r"C:\x\a.png")));
		let Picture = [IconSource::Resource { file: r"C:\x\a.ico".into(), index: 0 }, IconSource::Window(1)];
		assert_eq!(order(&Picture), vec![0, 1]);
		let Package = [IconSource::Packaged("p_x!a".into()), IconSource::Window(1)];
		assert_eq!(order(&Package), vec![0, 1]);

	}

	#[test]
	fn a_group_of_several_windows_keeps_the_app_s_icon() {

		let Srcs = [IconSource::File(r"C:\Windows\explorer.exe".into()), IconSource::Window(1), IconSource::Window(2)];
		assert_eq!(order(&Srcs), vec![0, 1, 2], "the program first: no window of a group lends its icon to the whole");

	}

	#[test]
	fn a_window_that_sets_its_own_icon_leads_the_chain() {

		use windows::Win32::Foundation::{LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DestroyWindow, ICON_BIG, IDI_APPLICATION, LoadIconW, SendMessageW, ShowWindow, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WM_SETICON,
			WS_OVERLAPPEDWINDOW,
		};
		let Class = crate::wide::wide("STATIC");
		let Title = crate::wide::wide("rf icon test");
		unsafe {
			let H = CreateWindowExW(
				WINDOW_EX_STYLE(0),
				windows::core::PCWSTR(Class.as_ptr()),
				windows::core::PCWSTR(Title.as_ptr()),
				WS_OVERLAPPEDWINDOW,
				-4000,
				-4000,
				200,
				100,
				None,
				None,
				None,
				None,
			)
			.unwrap();
			let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			let Own = LoadIconW(None, IDI_APPLICATION).unwrap();
			SendMessageW(H, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(Own.0 as isize)));
			let Srcs = [IconSource::File(r"C:\Windows\explorer.exe".into()), IconSource::Window(H.0 as isize)];
			assert_eq!(order(&Srcs), vec![1, 0]);
			let _ = DestroyWindow(H);
		}

	}

	#[test]
	fn a_program_gives_its_biggest_frame_above_48_px_and_every_level_has_its_size() {

		let Src = IconSource::File(r"C:\Windows\explorer.exe".into());
		let Sizes = [44, 55, 69];
		let Got = load_levels(&[Src], &Sizes).expect("explorer has an icon");
		assert_eq!(Got.levels.iter().map(|b| (b.width, b.height)).collect::<Vec<_>>(), vec![(44, 44), (55, 55), (69, 69)]);
		assert_eq!(Got.used, Used::ProgramFrame, "above 48 px the frame is chosen by us");
		assert!(Got.native_px >= 69, "a frame with enough pixels of its own: {}", Got.native_px);
		assert!(Got.levels[2].data.as_chunks::<4>().0.iter().any(|p| p[3] == 255));

	}

	#[test]
	fn the_frames_of_a_program_are_listed_and_a_missing_file_has_none() {

		let Frames = program_frames(Path::new(r"C:\Windows\explorer.exe"), 0).expect("explorer's icon group");
		assert!(!Frames.is_empty() && Frames.iter().all(|f| f.side() >= 16));
		assert!(program_frames(Path::new(r"C:\no\such\file.exe"), 0).is_none());
		assert!(program_frames(Path::new(r"C:\Windows\explorer.exe"), 9999).is_none());

	}

	#[test]
	fn a_program_without_an_icon_group_is_known_without_the_shell() {

		assert!(has_own_icon(Path::new(r"C:\Windows\explorer.exe")));
		assert!(!has_own_icon(Path::new(r"C:\no\such\launcher.exe")));

	}

	#[test]
	fn an_icon_answer_is_remembered_until_the_file_changes() {

		use std::cell::Cell;
		let P = std::env::temp_dir().join(format!("foldwick-own-icon-{}.exe", std::process::id()));
		let _ = std::fs::remove_file(&P);
		let Calls = Cell::new(0);
		let Probe = |_: &Path| {
			Calls.set(Calls.get() + 1);
			false
		};
		assert!(!remembered_own_icon(&P, Probe));
		assert!(!remembered_own_icon(&P, Probe));
		assert_eq!(Calls.get(), 1, "the same file is loaded only once");

		std::fs::write(&P, b"an updated launcher").unwrap();
		assert!(!remembered_own_icon(&P, Probe));
		assert_eq!(Calls.get(), 2, "an updated file is probed again");
		let _ = std::fs::remove_file(&P);

	}

	#[test]
	fn up_to_48_px_a_program_keeps_the_shells_answer() {

		let Src = IconSource::File(r"C:\Windows\explorer.exe".into());
		let Got = load_levels(&[Src], &[44]).unwrap();
		assert_eq!(Got.used, Used::Shell);
		assert_eq!((Got.levels[0].width, Got.levels[0].height), (44, 44));

	}

	#[test]
	fn office_uses_the_module_window_unless_its_picture_is_blank() {

		let Chain = [IconSource::File("SOFFICE.BIN".into()), IconSource::Window(42)];
		assert_eq!(order(&Chain), vec![1, 0]);
		let Loaded = load_levels_with(&Chain, &[32], |Src, _| match Src {
			IconSource::Window(_) => Ok((Bgra { width: 1, height: 1, data: vec![0; 4] }, Used::WindowIcon)),
			_ => Ok((bitmap(32), Used::ProgramFrame)),
		}).unwrap();
		assert_eq!(Loaded.source, 0);

	}

	fn bitmap(Side: u32) -> Bgra {
		Bgra { width: Side, height: Side, data: vec![255; (Side * Side * 4) as usize] }
	}

	#[test]
	fn a_window_icon_is_the_last_resort_not_the_first() {

		use std::cell::RefCell;
		let Srcs = [IconSource::Window(7), IconSource::File("a.exe".into())];
		let Asked = RefCell::new(Vec::new());
		let Got = load_levels_with(&Srcs, &[44, 69], |Src, Need| {
			Asked.borrow_mut().push((Src.clone(), Need));
			Ok(match Src {
				IconSource::Window(_) => (bitmap(32), Used::WindowIcon),
				_ => (bitmap(256), Used::ProgramFrame),
			})
		})
		.unwrap();
		assert_eq!(Got.source, 1, "the file, not the window");
		assert_eq!((Got.used, Got.native_px), (Used::ProgramFrame, 256));
		assert_eq!(Asked.borrow().len(), 1, "the window is not even asked while a better source gives a picture");
		assert_eq!(Asked.borrow()[0].1, 69, "the biggest size is what the source is asked for");
		let Got = load_levels_with(&Srcs, &[44], |Src, _| match Src {
			IconSource::Window(_) => Ok((bitmap(32), Used::WindowIcon)),
			_ => Err(anyhow::anyhow!("unreadable")),
		})
		.unwrap();
		assert_eq!((Got.source, Got.used, Got.native_px), (0, Used::WindowIcon, 32));
		assert_eq!(Got.levels[0].width, 44, "enlarged to the size by us");
		let Failure = load_levels_with(&Srcs, &[44], |Src, _| Err(anyhow::anyhow!("{Src:?} failed"))).err().unwrap();
		assert!(Failure.to_string().contains("File"), "{Failure}");

	}

	#[test]
	fn the_shell_is_asked_for_its_biggest_picture_above_48_px_and_for_the_size_up_to_it() {

		assert_eq!(shell_ask(44), 44);
		assert_eq!(shell_ask(48), 48);
		assert_eq!(shell_ask(49), 256);
		assert_eq!(shell_ask(69), 256);
		assert_eq!(shell_ask(137), 256);

	}

	#[test]
	fn a_package_that_is_not_installed_has_no_logo() {

		assert!(package_dir("No.Such.Package_0000000000000").is_none());
		assert!(package_logo("No.Such.Package_0000000000000!App", 69).is_none());
		assert!(package_assets("not a package id").is_none());

	}
}
