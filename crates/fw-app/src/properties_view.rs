use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fw_ui::{Icon, IconName as L, tokens::{caption, icon, space, typography}};
use fw_ui::input::InputState;
use gpui::*;
use fw_core::{Entry, EntryKind, format};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::compat::Compat;
use fw_win::fileinfo::{ARCHIVE, COMPRESSED, ENCRYPTED, Info, NOT_INDEXED};

use crate::image_cache::ImageCache;
use crate::preview::group;
use crate::select_box::{Choice, select_box};
use crate::t;
use crate::theme::{self, Palette};

const READONLY: u32 = 0x1;
const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
	Open,
	#[cfg(any(windows, test))]
	Shared,
	#[cfg(any(windows, test))]
	ReadOnly,
}

impl Lock {
	fn allows(self, CompatChanged: bool, FileChanged: bool) -> bool {

		#[cfg(not(any(windows, test)))]
		let _ = (CompatChanged, FileChanged);
		match self {
			Lock::Open => true,
			#[cfg(any(windows, test))]
			Lock::Shared => CompatChanged && !FileChanged,
			#[cfg(any(windows, test))]
			Lock::ReadOnly => false,
		}

	}
}

thread_local! {
	static OPEN: std::cell::RefCell<Vec<(Vec<String>, Lock, AnyWindowHandle)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn no_windows_properties(InArchive: bool) -> bool {
	InArchive || cfg!(target_os = "linux")
}

fn same_items(Paths: &[PathBuf]) -> Vec<String> {

	let mut Key: Vec<String> = Paths.iter().map(|P| P.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
	Key.sort();
	Key.dedup();
	Key

}

fn open_window_for(Key: &[String], Locked: Lock, Cx: &mut App) -> Option<AnyWindowHandle> {

	let All: Vec<(Vec<String>, Lock, AnyWindowHandle)> = OPEN.with(|O| std::mem::take(&mut *O.borrow_mut()));
	let Alive: Vec<_> = All.into_iter().filter(|(_, _, h)| h.update(Cx, |_, _, _| ()).is_ok()).collect();
	let Found = Alive.iter().find(|(K, L, _)| K.as_slice() == Key && *L == Locked).map(|(_, _, h)| *h);
	OPEN.with(|O| *O.borrow_mut() = Alive);
	Found

}

#[cfg(target_os = "linux")]
pub(crate) fn window_open(Cx: &App) -> bool {

	let Open = Cx.windows();
	OPEN.with(|O| O.borrow().iter().any(|(_, _, h)| Open.iter().any(|W| W.window_id() == h.window_id())))

}

pub fn open(Paths: Vec<PathBuf>, Images: Entity<ImageCache>, Cx: &mut App) {
	open_with(Paths, Images, Lock::Open, Cx);
}

pub fn open_with(Paths: Vec<PathBuf>, Images: Entity<ImageCache>, Locked: Lock, Cx: &mut App) {
	open_on(Paths, Images, Locked, Page::General, Cx)
}

fn open_on(Paths: Vec<PathBuf>, Images: Entity<ImageCache>, Locked: Lock, Start: Page, Cx: &mut App) {
	open_on_display(Paths, Images, Locked, Start, true, Cx)
}

fn open_on_display(Paths: Vec<PathBuf>, Images: Entity<ImageCache>, Locked: Lock, Start: Page, MayWait: bool, Cx: &mut App) {

	if Paths.is_empty() {
		return;
	}
	if Paths.iter().any(|P| fw_win::sftp::is_sftp(P)) {
		crate::status_center::start(Cx, t!("Özellikler").to_string(), |_| {
			Err(anyhow::anyhow!(t!("Properties are not shown for items on an SFTP server yet.")))
		});
		return;
	}
	let Key = same_items(&Paths);
	if let Some(Open) = open_window_for(&Key, Locked, Cx) {
		if Open.update(Cx, |_, Window, _| Window.activate_window()).is_ok() {
			return;
		}
	}
	let Display = match Cx.active_window().map(|W| W.update(Cx, |_, W, Cx| W.display(Cx).map(|D| D.id()))) {
		Some(Ok(D)) => D,
		Some(Err(_)) if MayWait => {
			Cx.defer(move |Cx| open_on_display(Paths, Images, Locked, Start, false, Cx));
			return;
		}
		_ => None,
	};
	let Screen = Display.and_then(|Id| Cx.find_display(Id)).or_else(|| Cx.primary_display()).map(|D| D.bounds().size);
	let Wanted = Cx.global::<crate::settings::Settings>().props_size.unwrap_or(DEFAULT_SIZE);
	let [W, h] = fit_size(Wanted, Screen.map(|s| [f32::from(s.width), f32::from(s.height)]));
	let Options = gpui::WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::centered(Display, size(px(W), px(h)), Cx))),
		display_id: Display,
		window_min_size: Some(size(px(MIN_SIZE[0]), px(MIN_SIZE[1]))),
		window_background: crate::theme::properties_material(),
		..fw_ui::title_bar::window_options()
	};
	match fw_ui::root::open(Options, Cx, move |Window, Cx| {
		crate::glass::keep_out_of_capture(crate::look::window::hwnd_of(Window));
		Cx.new(|Cx| {
			let mut V = PropsView::new(Paths, Images, Window, Cx);
			V.locked = Locked;
			let Eff = default_start_page(&V.paths, Start);
			if Eff == Page::Hashes && V.paths.len() == 1 && V.paths[0].is_file() {
				let path = V.paths[0].clone();
				V.hash = Some(Cx.new(|Cx| crate::hash_panel::HashPanel::new(path, Cx)));
				V.start_page = Some(Page::Hashes);
			} else if Eff != Page::General {
				V.start_page = Some(Eff);
			}
			V
		})
	}) {
		Ok((Handle, _)) => OPEN.with(|O| O.borrow_mut().push((Key, Locked, Handle))),
		Err(E) => log::error!("properties window: {E:#}"),
	}

}

pub fn open_hashes(path: PathBuf, Images: Entity<ImageCache>, Cx: &mut App) {
	open_on(vec![path], Images, Lock::Open, Page::Hashes, Cx);
}

fn items_changed(Window: AnyWindowHandle, Paths: &[PathBuf]) {
	OPEN.with(|O| {
		if let Some(entry) = O.borrow_mut().iter_mut().find(|(_, _, h)| *h == Window) {
			entry.0 = same_items(Paths);
		}
	});
}

pub const DEFAULT_SIZE: [f32; 2] = [520., 640.];
const MIN_SIZE: [f32; 2] = [460., 460.];

fn default_start_page(Paths: &[PathBuf], Start: Page) -> Page {

	if Start != Page::General || Paths.len() != 1 {
		return Start;
	}
	match ext_of(&Paths[0]).as_str() {
		"lnk" => Page::Shortcut,
		"url" | "website" => Page::WebShortcut,
		_ => Page::General,
	}

}

fn fit_size(Wanted: [f32; 2], Screen: Option<[f32; 2]>) -> [f32; 2] {

	let mut Out = [Wanted[0].max(MIN_SIZE[0]), Wanted[1].max(MIN_SIZE[1])];
	if let Some(s) = Screen {
		for I in 0..2 {
			Out[I] = Out[I].min((s[I] * 0.9).max(MIN_SIZE[I]));
		}
	}
	Out

}

#[cfg(test)]
mod size_tests {
	use super::{DEFAULT_SIZE, fit_size};

	#[test]
	fn a_window_is_found_again_by_its_items_in_any_order_and_letter_case() {

		use super::same_items;
		use std::path::PathBuf;
		let A = same_items(&[PathBuf::from(r"C:\Docs\a.txt"), PathBuf::from(r"C:\Docs\B.txt")]);
		let B = same_items(&[PathBuf::from(r"c:\docs\b.txt"), PathBuf::from(r"C:\Docs\a.txt")]);
		assert_eq!(A, B);
		assert_ne!(A, same_items(&[PathBuf::from(r"C:\Docs\a.txt")]));
		assert_eq!(same_items(&[PathBuf::from(r"C:\Docs\")]), same_items(&[PathBuf::from(r"C:\Docs")]));

	}

	#[test]
	fn the_window_keeps_the_size_it_was_left_at_within_the_display() {

		assert_eq!(fit_size(DEFAULT_SIZE, Some([1920., 1080.])), DEFAULT_SIZE);
		assert_eq!(fit_size([700., 900.], Some([1920., 1080.])), [700., 900.]);
		assert_eq!(fit_size([500., 680.], Some([910., 512.])), [500., 460.8]);
		assert_eq!(fit_size([100., 100.], None), [460., 460.]);

	}

	#[test]
	fn shortcuts_open_on_shortcut_tab_by_default() {

		use super::{Page, default_start_page};
		use std::path::PathBuf;
		assert_eq!(default_start_page(&[PathBuf::from(r"C:\App\a.lnk")], Page::General), Page::Shortcut);
		assert_eq!(default_start_page(&[PathBuf::from(r"C:\App\a.URL")], Page::General), Page::WebShortcut);
		assert_eq!(default_start_page(&[PathBuf::from(r"C:\App\a.txt")], Page::General), Page::General);
		assert_eq!(
			default_start_page(&[PathBuf::from(r"C:\App\a.lnk"), PathBuf::from(r"C:\App\b.lnk")], Page::General),
			Page::General
		);
		assert_eq!(default_start_page(&[PathBuf::from(r"C:\App\a.lnk")], Page::Hashes), Page::Hashes);

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
	General,
	Shortcut,
	WebShortcut,
	Compat,
	Security,
	Details,
	Signatures,
	Sharing,
	Customize,
	Hashes,
}

#[derive(Default, Clone)]
struct Totals {
	files: u64,
	dirs: u64,
	bytes: u64,
	on_disk: u64,
	sel_dirs: u64,
	same_ext: Option<Option<String>>,
	done: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Flag {
	now: Option<bool>,
	was: Option<bool>,
}

impl Flag {
	fn load(V: Option<bool>) -> Self {
		Flag { now: V, was: V }
	}
	fn changed(&self) -> bool {
		self.now != self.was
	}
	fn toggle(&mut self) {
		self.now = Some(!self.now.unwrap_or(false));
	}
	fn commit(&mut self) {
		self.was = self.now;
	}
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Attrs {
	readonly: Flag,
	hidden: Flag,
	archive: Flag,
	indexed: Flag,
	compressed: Flag,
	encrypted: Flag,
	system: Flag,
}

impl Attrs {
	fn all(&mut self) -> [&mut Flag; 7] {
		[&mut self.readonly, &mut self.hidden, &mut self.archive, &mut self.indexed, &mut self.compressed, &mut self.encrypted, &mut self.system]
	}
	fn changed(&self) -> bool {

		let mut c = *self;
		c.all().iter().any(|F| F.changed())

	}
	fn commit(&mut self) {
		for F in self.all() {
			F.commit();
		}
	}
}

fn merge_attrs(Acc: &mut [Option<bool>; 7], Attrs: u32, First: bool) {

	let Bits = [
		Attrs & READONLY != 0,
		Attrs & HIDDEN != 0,
		Attrs & ARCHIVE != 0,
		Attrs & NOT_INDEXED == 0,
		Attrs & COMPRESSED != 0,
		Attrs & ENCRYPTED != 0,
		Attrs & SYSTEM != 0,
	];
	for (A, B) in Acc.iter_mut().zip(Bits) {
		*A = if First || *A == Some(B) { Some(B) } else { None };
	}

}

fn attrs_from(V: [Option<bool>; 7]) -> Attrs {
	Attrs {
		readonly: Flag::load(V[0]),
		hidden: Flag::load(V[1]),
		archive: Flag::load(V[2]),
		indexed: Flag::load(V[3]),
		compressed: Flag::load(V[4]),
		encrypted: Flag::load(V[5]),
		system: Flag::load(V[6]),
	}
}

fn admin_box(Link: bool, compat: bool, AllUsers: bool) -> Option<bool> {
	if Link || compat {
		Some(true)
	} else if AllUsers {
		None
	} else {
		Some(false)
	}
}

fn admin_click(Link: bool, compat: bool) -> (bool, bool) {
	if Link || compat { (false, false) } else { (true, false) }
}

#[derive(Default)]
struct Loaded {
	info: Option<Result<Info, String>>,
	blocked: bool,
	streams: Vec<(String, u64)>,
	caps: (bool, bool),
	drive: Option<fw_win::drives::Drive>,
	share: Option<String>,
	pe: Option<fw_win::pe::PeInfo>,
	signatures: Option<fw_win::signature::Signatures>,
	link: Option<fw_win::shortcut::Details>,
	web_shortcut: Option<Result<fw_win::internet_shortcut::InternetShortcut, String>>,
	compat_exe: Option<PathBuf>,
	compat: Compat,
	compat_all_users: Compat,
	folder_icon: Option<(String, i32)>,
	folder_tags: Vec<String>,
	desc: Option<fw_win::props::Editable>,
}

struct LinkInputs {
	target: Entity<InputState>,
	args: Entity<InputState>,
	dir: Entity<InputState>,
	comment: Entity<InputState>,
}

#[derive(Clone, Copy)]
enum IconTarget {
	Folder,
	Link,
	WebLink,
}

pub struct PropsView {
	size_save: Option<Task<()>>,
	paths: Vec<PathBuf>,
	images: Entity<ImageCache>,
	page: Page,
	info: Option<Result<Info, String>>,
	folder: Option<Option<fw_win::foldersize::FolderSize>>,
	totals: Option<Totals>,
	media: Vec<(&'static str, String)>,
	name: Option<Entity<InputState>>,
	attrs: Attrs,
	caps: (bool, bool),
	advanced_open: bool,
	recurse: bool,
	blocked: bool,
	streams: Vec<(String, u64)>,
	unblock: bool,
	drive: Option<fw_win::drives::Drive>,
	share: Option<String>,
	pe: Option<fw_win::pe::PeInfo>,
	signatures: Option<fw_win::signature::Signatures>,
	sig_sel: usize,
	security: Option<Result<fw_win::security::Security, String>>,
	sec_sel: usize,
	link: Option<fw_win::shortcut::Details>,
	link_loaded: Option<fw_win::shortcut::Details>,
	link_inputs: Option<LinkInputs>,
	web_shortcut: Option<Result<fw_win::internet_shortcut::InternetShortcut, String>>,
	url_input: Option<Entity<InputState>>,
	web_icon: Option<(String, i32)>,
	web_icon_loaded: Option<(String, i32)>,
	hotkey: crate::hotkey_field::HotkeyState,
	desc_loaded: Option<fw_win::props::Editable>,
	desc_inputs: Option<[Entity<InputState>; 5]>,
	label_loaded: String,
	label_input: Option<Entity<InputState>>,
	compat_exe: Option<PathBuf>,
	compat: Compat,
	compat_loaded: Compat,
	compat_all_users: Compat,
	folder_icon: Option<(String, i32)>,
	folder_icon_loaded: Option<(String, i32)>,
	folder_tags_input: Option<Entity<InputState>>,
	folder_tags_loaded: String,
	hash: Option<Entity<crate::hash_panel::HashPanel>>,
	error: Option<SharedString>,
	busy: bool,
	locked: Lock,
	start_page: Option<Page>,
	frame_dark: Option<bool>,
	acrylic_seen: bool,
	glass: crate::glass_watch::WindowGlass,
	cancel: Arc<AtomicBool>,
	focus: FocusHandle,
}

impl Drop for PropsView {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

fn file_name(P: &Path) -> String {
	P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| P.to_string_lossy().into_owned())
}

fn ext_of(P: &Path) -> String {
	P.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn is_pe(P: &Path) -> bool {
	matches!(ext_of(P).as_str(), "exe" | "dll" | "sys" | "ocx" | "cpl" | "scr" | "drv" | "efi" | "mui" | "ax" | "com")
}

fn signable(P: &Path) -> bool {
	is_pe(P) || matches!(ext_of(P).as_str(), "msi" | "msp" | "cab" | "cat" | "ps1" | "psm1" | "psd1" | "vbs" | "js" | "appx" | "msix" | "appxbundle" | "msixbundle")
}

fn is_root(P: &Path) -> bool {
	P.parent().is_none() && P.to_string_lossy().contains(':')
}

fn breakable(s: &str) -> String {
	s.replace('\\', "\\\u{200B}")
}

fn unbreakable(s: &str) -> String {
	s.replace("\\\u{200B}", "\\")
}

impl PropsView {
	fn new(Paths: Vec<PathBuf>, Images: Entity<ImageCache>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		Cx.observe_window_bounds(Window, |This, Window, Cx| {
			if Window.is_maximized() || Window.is_fullscreen() {
				return;
			}
			let s = Window.bounds().size;
			let Now = [f32::from(s.width).round(), f32::from(s.height).round()];
			if Cx.global::<crate::settings::Settings>().props_size == Some(Now) {
				return;
			}
			This.size_save = Some(Cx.spawn(async move |_, Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
				Cx.update(|Cx| crate::settings::update(Cx, |s| s.props_size = Some(Now)));
			}));
		})
		.detach();
		let Single = Paths.len() == 1 && !is_root(&Paths[0]);
		let Name = Single.then(|| {
			let N = file_name(&Paths[0]);
			Cx.new(|Cx| {
				let mut s = InputState::new(Window, Cx);
				s.set_value(N, Window, Cx);
				s
			})
		});
		let mut V = Self {
			size_save: None,
			paths: Paths,
			images: Images,
			page: Page::General,
			info: None,
			folder: None,
			totals: None,
			media: Vec::new(),
			name: Name,
			attrs: Attrs::default(),
			caps: (false, false),
			advanced_open: false,
			recurse: false,
			blocked: false,
			streams: Vec::new(),
			unblock: false,
			drive: None,
			share: None,
			pe: None,
			signatures: None,
			sig_sel: 0,
			security: None,
			sec_sel: 0,
			link: None,
			link_loaded: None,
			link_inputs: None,
			web_shortcut: None,
			url_input: None,
			web_icon: None,
			web_icon_loaded: None,
			hotkey: crate::hotkey_field::HotkeyState::new(Window, Cx),
			desc_loaded: None,
			desc_inputs: None,
			label_loaded: String::new(),
			label_input: None,
			compat_exe: None,
			compat: Compat::default(),
			compat_loaded: Compat::default(),
			compat_all_users: Compat::default(),
			folder_icon: None,
			folder_icon_loaded: None,
			folder_tags_input: None,
			folder_tags_loaded: String::new(),
			hash: None,
			error: None,
			busy: false,
			frame_dark: None,
			acrylic_seen: crate::theme::properties_acrylic(),
			glass: Default::default(),
			cancel: Default::default(),
			focus: Cx.focus_handle(),
			locked: Lock::Open,
			start_page: None,
		};
		V.load(Window, Cx);
		Window.focus(&V.focus, Cx);
		Window.activate_window();
		V

	}

	fn single(&self) -> Option<&Path> {
		(self.paths.len() == 1).then(|| self.paths[0].as_path())
	}

	fn load(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Cancel = self.cancel.clone();
		if let Some(path) = self.single().map(Path::to_path_buf) {
			let P = path.clone();
			let Task = Cx.background_spawn(async move { fw_win::fileinfo::keeping_access_time(&P, || load_one(&P)) });
			Cx.spawn_in(Window, async move |This, Cx| {
				let L = Task.await;
				let _ = This.update_in(Cx, |V, Window, Cx| {
					V.blocked = L.blocked;
					V.streams = L.streams;
					V.caps = L.caps;
					V.drive = L.drive;
					V.share = L.share;
					V.pe = L.pe;
					V.signatures = L.signatures;
					V.compat_exe = L.compat_exe;
					V.compat = L.compat.clone();
					V.compat_loaded = L.compat;
					V.compat_all_users = L.compat_all_users;
					V.folder_icon = L.folder_icon.clone();
					V.folder_icon_loaded = L.folder_icon;
					let MkInput = |s: &str, Window: &mut Window, Cx: &mut Context<Self>| {
						let s = s.to_string();
						Cx.new(|Cx| {
							let mut I = InputState::new(Window, Cx);
							I.set_value(s, Window, Cx);
							I
						})
					};
					if L.info.as_ref().is_some_and(|r| r.as_ref().is_ok_and(|I| I.is_dir)) && V.drive.is_none() {
						let Joined = L.folder_tags.join("; ");
						V.folder_tags_loaded = Joined.clone();
						V.folder_tags_input = Some(Cx.new(|Cx| {
							let mut I = InputState::new(Window, Cx).placeholder(t!("Etiket1; Etiket2"));
							I.set_value(Joined, Window, Cx);
							I
						}));
					}
					if let Some(D) = L.desc {
						V.desc_inputs = Some([&D.title, &D.subject, &D.tags, &D.comment, &D.authors].map(|s| MkInput(s, Window, Cx)));
						V.desc_loaded = Some(D);
					}
					if let Some(D) = &V.drive {
						V.label_loaded = D.label.clone();
						let Label = D.label.clone();
						V.label_input = Some(Cx.new(|Cx| {
							let mut I = InputState::new(Window, Cx).placeholder(t!("Etiket yok"));
							I.set_value(Label, Window, Cx);
							I
						}));
					}
					if let Some(Result) = L.web_shortcut {
						if let Ok(Shortcut) = &Result {
							let Input = MkInput(&Shortcut.url, Window, Cx);
							Cx.observe(&Input, |_, _, Cx| Cx.notify()).detach();
							V.url_input = Some(Input);
							V.web_icon = Shortcut.icon.clone();
							V.web_icon_loaded = Shortcut.icon.clone();
						}
						V.web_shortcut = Some(Result);
					}
					if let Some(D) = L.link {
						let Mk = |s: &str, Window: &mut Window, Cx: &mut Context<Self>| {
							let s = s.to_string();
							Cx.new(|Cx| {
								let mut I = InputState::new(Window, Cx);
								I.set_value(s, Window, Cx);
								I
							})
						};
						V.link_inputs = Some(LinkInputs {
							target: Mk(&D.target, Window, Cx),
							args: Mk(&D.args, Window, Cx),
							dir: Mk(&D.working_dir, Window, Cx),
							comment: Mk(&D.comment, Window, Cx),
						});
						V.link_loaded = Some(D.clone());
						V.link = Some(D);
					}
					if let Some(Ok(I)) = &L.info {
						let mut Acc = [None; 7];
						merge_attrs(&mut Acc, I.attrs, true);
						V.attrs = attrs_from(Acc);
						if V.drive.is_none() {
							V.start_details(I.is_dir, Cx);
						}
					}
					V.info = L.info;
					Cx.notify();
				});
			})
			.detach();
		} else {
			self.totals = Some(Totals::default());
			let Paths = self.paths.clone();
			if let Some(First) = Paths.first().cloned() {
				let Task = Cx.background_spawn(async move { fw_win::fileinfo::volume_caps(&First) });
				Cx.spawn(async move |This, Cx| {
					let Caps = Task.await;
					let _ = This.update(Cx, |V, Cx| {
						V.caps = Caps;
						Cx.notify();
					});
				})
				.detach();
			}
			let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<(Totals, [Option<bool>; 7], bool)>();
			std::thread::Builder::new()
				.name("fw-props".into())
				.spawn(move || {
					let Cache = crate::preview::size_cache();
					let mut T = Totals::default();
					let mut Acc = [None; 7];
					let mut FirstFile = true;
					let mut Blocked = false;
					for (I, P) in Paths.iter().enumerate() {
						if Cancel.load(Ordering::Relaxed) {
							return;
						}
						let Ok(info) = fw_win::fileinfo::info_for_totals(P) else { continue };
						merge_attrs(&mut Acc, info.attrs, I == 0);
						if info.is_dir {
							T.sel_dirs += 1;
							T.dirs += 1;
							if let Ok(Fs) = Cache.get_or_compute(P, &|| Cancel.load(Ordering::Relaxed), &mut |_| {}) {
								T.bytes += Fs.bytes;
								T.on_disk += Fs.allocated.unwrap_or(Fs.bytes);
								T.files += Fs.files;
								T.dirs += Fs.dirs;
							}
						} else {
							T.files += 1;
							T.bytes += info.size;
							T.on_disk += info.size_on_disk.unwrap_or(info.size);
							let E = ext_of(P);
							T.same_ext = match &T.same_ext {
								_ if FirstFile => Some(Some(E)),
								Some(Some(X)) if *X == E => Some(Some(E)),
								_ => Some(None),
							};
							FirstFile = false;
							if !Blocked && fw_win::fileinfo::zone_blocked(P) {
								Blocked = true;
							}
						}
						let _ = Tx.unbounded_send((T.clone(), Acc, Blocked));
					}
					T.done = true;
					let _ = Tx.unbounded_send((T, Acc, Blocked));
				})
				.ok();
			Cx.spawn(async move |This, Cx| {
				use futures::StreamExt;
				let mut First = true;
				while let Some((T, Acc, Blocked)) = Rx.next().await {
					let Done = T.done;
					let IsOk = This
						.update(Cx, |V, Cx| {
							V.totals = Some(T);
							V.blocked = Blocked;
							if First || Done {
								V.attrs = attrs_from(Acc);
							}
							Cx.notify();
						})
						.is_ok();
					First = false;
					if !IsOk {
						break;
					}
				}
			})
			.detach();
		}

	}

	fn start_details(&mut self, IsDir: bool, Cx: &mut Context<Self>) {

		let Some(path) = self.single().map(Path::to_path_buf) else { return };
		let Cancel = self.cancel.clone();
		if IsDir {
			self.folder = Some(None);
			let Task = Cx.background_spawn(async move {
				let Cancelled = || Cancel.load(Ordering::Relaxed);
				if let Some((Archive, Inner)) = crate::archive_view::split_inside(&path) {
					crate::archive_view::folder_size(&Archive, &Inner, &Cancelled)
				} else {
					crate::preview::size_cache().get_or_compute(&path, &Cancelled, &mut |_| {}).ok()
				}
			});
			Cx.spawn(async move |This, Cx| {
				let r = Task.await;
				let _ = This.update(Cx, |V, Cx| {
					V.folder = Some(r);
					Cx.notify();
				});
			})
			.detach();
		} else {
			let Task = Cx.background_spawn(async move { fw_win::fileinfo::keeping_access_time(&path, || fw_win::props::media_props(&path)) });
			Cx.spawn(async move |This, Cx| {
				let r = Task.await;
				let _ = This.update(Cx, |V, Cx| {
					V.media = r;
					Cx.notify();
				});
			})
			.detach();
		}

	}

	fn load_security(&mut self, Cx: &mut Context<Self>) {

		if self.security.is_some() {
			return;
		}
		let P = self.paths[0].clone();
		let Task = Cx.background_spawn(async move { fw_win::security::read(&P).map_err(|E| format!("{E:#}")) });
		Cx.spawn(async move |This, Cx| {
			let r = Task.await;
			let _ = This.update(Cx, |V, Cx| {
				V.security = Some(r);
				Cx.notify();
			});
		})
		.detach();
		self.security = None;

	}

	fn hotkey_decided(&mut self, D: fw_core::hotkey::Decision, Cx: &mut Context<Self>) {

		use fw_core::hotkey::Decision;
		if let Some(L) = &mut self.link {
			match D {
				Decision::Clear => {
					L.hotkey = 0;
					self.hotkey.message = None;
				}
				Decision::Set(W) => {
					L.hotkey = W;
					self.hotkey.message = None;
				}
				Decision::Refused(r) => self.hotkey.message = Some(crate::recycle_text::refusal_text(r)),
			}
		}
		Cx.notify();

	}

	fn link_now(&self, Cx: &App) -> Option<fw_win::shortcut::Details> {

		let mut D = self.link.clone()?;
		if let Some(I) = &self.link_inputs {
			D.target = I.target.read(Cx).value().trim().to_string();
			D.args = I.args.read(Cx).value().to_string();
			D.working_dir = I.dir.read(Cx).value().trim().to_string();
			D.comment = I.comment.read(Cx).value().to_string();
		}
		Some(D)

	}

	fn url_now(&self, Cx: &App) -> Option<String> {

		let Some(Ok(Shortcut)) = &self.web_shortcut else { return None };
		let Url = self.url_input.as_ref()?.read(Cx).value().to_string();
		(Url != Shortcut.url).then_some(Url)

	}

	fn desc_now(&self, Cx: &App) -> Option<fw_win::props::Editable> {

		let I = self.desc_inputs.as_ref()?;
		let Get = |N: usize| I[N].read(Cx).value().trim().to_string();
		Some(fw_win::props::Editable { title: Get(0), subject: Get(1), tags: Get(2), comment: Get(3), authors: Get(4) })

	}

	fn folder_tags_now(&self, Cx: &App) -> Option<String> {

		let V = self.folder_tags_input.as_ref()?.read(Cx).value().trim().to_string();
		(V != self.folder_tags_loaded).then_some(V)

	}

	fn label_now(&self, Cx: &App) -> Option<String> {

		let V = self.label_input.as_ref()?.read(Cx).value().trim().to_string();
		(V != self.label_loaded).then_some(V)

	}

	fn renamed_to(&self, Cx: &App) -> Option<String> {
		match (&self.name, self.single()) {
			(Some(N), Some(P)) => {
				let V = N.read(Cx).value().trim().to_string();
				(V != file_name(P)).then_some(V)
			}
			_ => None,
		}
	}

	fn file_dirty(&self, Cx: &App) -> bool {
		self.renamed_to(Cx).is_some()
			|| self.attrs.changed()
			|| (self.blocked && self.unblock)
			|| self.link_now(Cx) != self.link_loaded
			|| self.url_now(Cx).is_some()
			|| self.web_icon != self.web_icon_loaded
			|| self.folder_icon != self.folder_icon_loaded
			|| self.folder_tags_now(Cx).is_some()
			|| self.desc_now(Cx) != self.desc_loaded
			|| self.label_now(Cx).is_some()
	}

	fn dirty(&self, Cx: &App) -> bool {
		self.file_dirty(Cx) || self.compat != self.compat_loaded
	}

	fn apply(&mut self, Close: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.busy {
			return;
		}
		if !self.dirty(Cx) {
			if Close {
				Window.remove_window();
			}
			return;
		}
		if !self.locked.allows(self.compat != self.compat_loaded, self.file_dirty(Cx)) {
			self.error = Some(t!("Bu pencere kilitli: değişiklikler uygulanmaz").into());
			Cx.notify();
			return;
		}
		let NewName = self.renamed_to(Cx);
		if let Some(N) = &NewName {
			if let Err(E) = fw_core::rename::validate(N) {
				self.error = Some(crate::i18n::td(&E.to_string()).into());
				Cx.notify();
				return;
			}
		}
		let A = self.attrs;
		let (mut Set, mut Clear) = (0u32, 0u32);
		for (Flag, Bit, Inverted) in [(A.readonly, READONLY, false), (A.hidden, HIDDEN, false), (A.system, SYSTEM, false), (A.archive, ARCHIVE, false), (A.indexed, NOT_INDEXED, true)] {
			if let (true, Some(On)) = (Flag.changed(), Flag.now) {
				if On != Inverted {
					Set |= Bit;
				} else {
					Clear |= Bit;
				}
			}
		}
		let Compress = A.compressed.changed().then_some(A.compressed.now).flatten();
		let Encrypt = A.encrypted.changed().then_some(A.encrypted.now).flatten();
		let Recurse = self.recurse;
		let Paths = self.paths.clone();
		let Unblock = self.blocked && self.unblock;
		let Link = self.link_now(Cx).filter(|D| Some(D) != self.link_loaded.as_ref());
		let WebIconChanged = self.web_icon != self.web_icon_loaded;
		let WebShortcut = match (&self.web_shortcut, self.url_now(Cx), WebIconChanged) {
			(Some(Ok(Shortcut)), Some(Url), _) => Some((Shortcut.clone(), Url, self.web_icon.clone())),
			(Some(Ok(Shortcut)), None, true) => Some((Shortcut.clone(), Shortcut.url.clone(), self.web_icon.clone())),
			_ => None,
		};
		let compat = (self.compat != self.compat_loaded).then(|| (self.compat_exe.clone(), self.compat.clone()));
		let icon = (self.folder_icon != self.folder_icon_loaded).then(|| self.folder_icon.clone());
		let FolderTagsEdit = self.folder_tags_now(Cx).map(|Raw| {
			let Parsed: Vec<String> = Raw.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
			(Raw, Parsed)
		});
		let IconChanged = icon.is_some() || WebIconChanged;
		let Desc = match (self.desc_loaded.clone(), self.desc_now(Cx)) {
			(Some(Was), Some(Now)) if Was != Now => Some((Was, Now)),
			_ => None,
		};
		let Label = self.label_now(Cx);
		let NetworkShare =
			self.drive.as_ref().filter(|D| D.kind == fw_win::drives::DriveKind::Network).and_then(|D| fw_win::drives::share_of(D.letter));
		let Cancel = self.cancel.clone();
		self.busy = true;
		self.error = None;
		let Task = Cx.background_spawn(async move {
			let mut Paths = Paths;
			let Named = |P: &Path, E: &dyn std::fmt::Display| format!("{}: {E}", file_name(P));
			if WebShortcut.is_some() {
				if let Some(N) = &NewName {
					let To = Paths[0].with_file_name(N);
					if To.exists() && !N.eq_ignore_ascii_case(&file_name(&Paths[0])) {
						return Err(t!("Bu adla bir öğe zaten var").to_string());
					}
				}
			}
			if Unblock {
				for P in &Paths {
					if !P.is_dir() {
						fw_win::fileinfo::unblock(P).map_err(|E| Named(P, &E))?;
					}
				}
			}
			for P in &Paths {
				let Tree = Recurse && P.is_dir();
				if Set != 0 || Clear != 0 {
					if Tree {
						fw_win::fileinfo::set_attrs_tree(P, Set, Clear, &|| Cancel.load(Ordering::Relaxed)).map_err(|E| Named(P, &E))?;
					} else {
						fw_win::fileinfo::set_attrs(P, Set, Clear).map_err(|E| Named(P, &E))?;
					}
				}
				let Switches: Vec<(bool, bool)> = match (Compress, Encrypt) {
					(Some(c), Some(E)) if c => vec![(false, E), (true, c)],
					(Some(c), Some(E)) => vec![(true, c), (false, E)],
					(Some(c), None) => vec![(true, c)],
					(None, Some(E)) => vec![(false, E)],
					(None, None) => vec![],
				};
				for (IsCompress, On) in Switches {
					let Items = if Tree { walk(P, &Cancel) } else { vec![P.clone()] };
					for It in &Items {
						let r = if IsCompress { fw_win::fileinfo::set_compressed(It, On) } else { fw_win::fileinfo::set_encrypted(It, On) };
						r.map_err(|E| Named(It, &E))?;
					}
				}
			}
			let mut SavedWeb = None;
			if let Some((Shortcut, Url, WebIcon)) = &WebShortcut {
				SavedWeb = Some(
					fw_win::internet_shortcut::save(&Paths[0], Shortcut, Url, WebIcon.as_ref().map(|(F, I)| (F.as_str(), *I)))
						.map_err(|E| Named(&Paths[0], &E))?,
				);
			}
			if let Some(D) = &Link {
				if let Err(E) = fw_win::shortcut::save(&Paths[0], D) {
					if fw_win::shortcut::is_access_denied(&E) {
						crate::admin_helper::save_shortcut(&Paths[0], D)?;
					} else {
						return Err(Named(&Paths[0], &format!("{E:#}")));
					}
				}
			}
			if let Some((Was, Now)) = &Desc {
				fw_win::props::set_editable(&Paths[0], Was, Now).map_err(|E| Named(&Paths[0], &format!("{E:#}")))?;
			}
			if let Some(L) = &Label
				&& let Some(Share) = &NetworkShare
			{
				fw_win::drives::set_mapped_label(Share, L).map_err(|E| Named(&Paths[0], &E))?;
				fw_win::shell::notify_updated(&Paths[0]);
			} else if let Some(L) = &Label {
				fw_win::volume::set_label(&Paths[0], L).map_err(|E| match E.kind() {
					std::io::ErrorKind::PermissionDenied => t!("Bu sürücünün etiketini değiştirmek yönetici izni ister").to_string(),
					_ => Named(&Paths[0], &E),
				})?;
			}
			if let Some((Some(Exe), c)) = &compat {
				fw_win::compat::write(Exe, c).map_err(|E| Named(Exe, &format!("{E:#}")))?;
			}
			if let Some(icon) = &icon {
				fw_win::folder_custom::set_folder_icon(&Paths[0], icon.as_ref().map(|(F, I)| (F.as_str(), *I))).map_err(|E| Named(&Paths[0], &format!("{E:#}")))?;
				crate::image_cache::folder_icon_changed(&Paths[0]);
			}
			let TagsChanged = FolderTagsEdit.is_some();
			if let Some((_, Tags)) = &FolderTagsEdit {
				fw_win::folder_custom::set_folder_tags(&Paths[0], Tags).map_err(|E| Named(&Paths[0], &format!("{E:#}")))?;
			}
			let mut Renamed = None;
			if let Some(N) = NewName {
				let From = Paths[0].clone();
				let To = From.with_file_name(&N);
				if To.exists() && !N.eq_ignore_ascii_case(&file_name(&From)) {
					return Err(t!("Bu adla bir öğe zaten var").to_string());
				}
				std::fs::rename(&From, &To).map_err(|E| E.to_string())?;
				Renamed = Some((From, To.clone()));
				Paths[0] = To;
			}
			Ok::<_, String>((Paths, Renamed, SavedWeb, TagsChanged))
		});
		Cx.spawn_in(Window, async move |This, Cx| {
			let r = Task.await;
			let _ = This.update_in(Cx, |V, Window, Cx| {
				V.busy = false;
				match r {
					Ok((Paths, Renamed, SavedWeb, TagsChanged)) => {
						if let Some(Shortcut) = SavedWeb {
							V.web_icon = Shortcut.icon.clone();
							V.web_icon_loaded = Shortcut.icon.clone();
							V.web_shortcut = Some(Ok(Shortcut));
						}
						if let Some((From, To)) = Renamed {
							crate::undo::push(crate::undo::UndoOp::Renamed { from: From, to: To });
						}
						items_changed(Window.window_handle(), &Paths);
						if IconChanged {
							Cx.refresh_windows();
						}
						V.paths = Paths;
						V.attrs.commit();
						V.recurse = false;
						if V.unblock {
							(V.blocked, V.unblock) = (false, false);
						}
						V.link_loaded = V.link_now(Cx);
						V.link = V.link_loaded.clone();
						V.compat_loaded = V.compat.clone();
						V.folder_icon_loaded = V.folder_icon.clone();
						if let Some(Raw) = V.folder_tags_now(Cx) {
							V.folder_tags_loaded = Raw;
						}
						if TagsChanged {
							Cx.refresh_windows();
						}
						if V.desc_inputs.is_some() {
							V.desc_loaded = V.desc_now(Cx);
						}
						if let Some(L) = V.label_now(Cx) {
							V.label_loaded = L.clone();
							if let Some(D) = &mut V.drive {
								D.label = L;
							}
							crate::workspace::refresh_places_everywhere(Cx);
						}
						if Close {
							Window.remove_window();
						}
					}
					Err(E) => V.error = Some(E.into()),
				}
				Cx.notify();
			});
		})
		.detach();

	}

	fn in_archive(&self) -> bool {
		self.paths.iter().any(|P| crate::archive_view::split_inside(P).is_some())
	}

	fn windows_properties(&self) {

		let Paths = self.paths.clone();
		fw_win::sta::run(move |Hwnd| {
			if Paths.len() > 1 {
				match fw_win::ctxmenu::invoke_verb(Hwnd, &fw_win::ctxmenu::ShellTarget::Items(Paths.clone()), "properties", (0, 0)) {
					Ok(()) => return,
					Err(E) => log::warn!("Windows properties of {} items: {E:#}; the first one's instead", Paths.len()),
				}
			}
			let _ = fw_win::shell::properties(&Paths[0]);
		});

	}

	fn hwnd(Window: &Window) -> isize {

		use raw_window_handle::{HasWindowHandle, RawWindowHandle};
		match HasWindowHandle::window_handle(Window).map(|h| h.as_raw()) {
			Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
			_ => 0,
		}

	}

	fn change_app(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(P) = self.single().map(Path::to_path_buf) else { return };
		let Owner = Self::hwnd(Window);
		let (Tx, Rx) = futures::channel::oneshot::channel();
		fw_win::sta::run(move |_| {
			#[cfg(windows)]
			let _ = fw_win::shell::open_with_dialog(windows::Win32::Foundation::HWND(Owner as *mut _), &P);
			#[cfg(not(windows))]
			let _ = fw_win::shell::open_with_dialog(Owner, &P);
			let _ = Tx.send(fw_win::fileinfo::opens_with(&P));
		});
		Cx.spawn(async move |This, Cx| {
			if let Ok(App) = Rx.await {
				let _ = This.update(Cx, |V, Cx| {
					if let Some(Ok(I)) = &mut V.info {
						I.opens_with = App;
					}
					Cx.notify();
				});
			}
		})
		.detach();

	}

	fn pick_icon(&mut self, Start: (String, i32), Target: IconTarget, Window: &mut Window, Cx: &mut Context<Self>) {

		let Owner = Self::hwnd(Window);
		let (Tx, Rx) = futures::channel::oneshot::channel();
		fw_win::sta::run(move |_| {
			#[cfg(windows)]
			let Res = fw_win::folder_custom::pick_icon(windows::Win32::Foundation::HWND(Owner as *mut _), &Start.0, Start.1);
			#[cfg(not(windows))]
			let Res = fw_win::folder_custom::pick_icon(Owner, &Start.0, Start.1);
			let _ = Tx.send(Res);
		});
		Cx.spawn(async move |This, Cx| {
			if let Ok(Some((File, Index))) = Rx.await {
				let _ = This.update(Cx, |V, Cx| {
					match Target {
						IconTarget::Link => {
							if let Some(D) = &mut V.link {
								D.icon = File;
								D.icon_index = Index;
							}
						}
						IconTarget::WebLink => V.web_icon = Some((File, Index)),
						IconTarget::Folder => V.folder_icon = Some((File, Index)),
					}
					Cx.notify();
				});
			}
		})
		.detach();

	}

	fn entry(&self) -> Option<Entry> {

		let P = self.single()?;
		let Some(Ok(I)) = &self.info else { return None };
		let Kind = if I.is_dir { EntryKind::Dir } else { EntryKind::File };
		Some(Entry::new(&file_name(P), Kind, I.size, I.modified_ms, I.created_ms, I.attrs))

	}

	fn is_dir(&self) -> bool {
		matches!(&self.info, Some(Ok(i)) if i.is_dir)
	}

	fn pages(&self) -> Vec<(Page, &'static str)> {

		let mut Pages = vec![(Page::General, t!("Genel"))];
		if self.in_archive() {
			return Pages;
		}
		let Some(path) = self.single() else { return Pages };
		let Some(Ok(info)) = &self.info else { return Pages };
		if self.link.is_some() {
			Pages.push((Page::Shortcut, t!("Kısayol")));
		}
		if self.web_shortcut.is_some() {
			Pages.push((Page::WebShortcut, t!("Kısayol")));
		}
		if self.compat_exe.is_some() {
			Pages.push((Page::Compat, t!("Uyumluluk")));
		}
		Pages.push((Page::Security, t!("Güvenlik")));
		if !info.is_dir {
			Pages.push((Page::Details, t!("Ayrıntılar")));
		}
		if self.signatures.is_some() {
			Pages.push((Page::Signatures, t!("Dijital imzalar")));
		}
		if info.is_dir {
			Pages.push((Page::Sharing, t!("Paylaşım")));
			if self.drive.is_none() && !is_root(path) {
				Pages.push((Page::Customize, t!("Özelleştir")));
			}
		} else {
			Pages.push((Page::Hashes, t!("Karmalar")));
		}
		Pages

	}

	fn render_general(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		if let Some(D) = &self.drive {
			return self.render_drive(D, P, Cx);
		}
		let mut Out = Vec::new();
		let mut Card1 = Vec::new();
		if let Some(path) = self.single() {
			match &self.info {
				None => Card1.push(row(P, t!("Durum"), t!("Yükleniyor…").into())),
				Some(Err(E)) => Card1.push(row(P, t!("Hata"), E.clone())),
				Some(Ok(I)) => {
					if let Some(E) = self.entry() {
						let Ext = ext_of(path);
						let Label = I.type_name.clone().filter(|N| !N.trim().is_empty()).unwrap_or_else(|| crate::icons::type_label(&E).to_string());
						let Label = if I.is_dir || Ext.is_empty() { Label } else { format!("{Label} (.{Ext})") };
						Card1.push(row(P, t!("Tür"), Label));
					}
					let Runs = matches!(ext_of(path).as_str(), "exe" | "com" | "scr" | "lnk" | "bat" | "cmd" | "msi" | "url");
					if let Some(D) = self.pe.as_ref().and_then(|Pe| Pe.description.clone()).filter(|_| Runs) {
						Card1.push(row(P, t!("Açıklama"), D));
					}
					if !I.is_dir && !Runs && !self.in_archive() {
						let App = I.opens_with.clone().unwrap_or_else(|| t!("Seçilmedi").to_string());
						Card1.push(row_with(
							P,
							t!("Birlikte açılır"),
							App,
							link_button(P, "change-app", L::AppWindow, t!("Değiştir…")).on_click(Cx.listener(|V, _, Window, Cx| V.change_app(Window, Cx))).into_any_element(),
						));
					}
					let Loc = path.parent().map(|D| breakable(&D.to_string_lossy())).unwrap_or_default();
					Card1.push(row(P, t!("Konum"), Loc));
					if I.is_dir {
						let (Size, Contents) = match &self.folder {
							Some(Some(Fs)) => (
								crate::preview::size_and_bytes(Fs.bytes),
								format!("{} {}, {} {}", group(Fs.files), t!("dosya"), group(Fs.dirs), t!("klasör")),
							),
							Some(None) if self.folder.is_some() => (t!("Hesaplanıyor…").into(), t!("Hesaplanıyor…").into()),
							_ => ("—".into(), "—".into()),
						};
						Card1.push(row(P, t!("Boyut"), Size));
						if let Some(D) = self.folder.as_ref().and_then(|F| F.as_ref()).and_then(|Fs| Fs.allocated) {
							Card1.push(row(P, t!("Disk üzerindeki boyut"), crate::preview::size_and_bytes(D)));
						}
						Card1.push(row(P, t!("İçerik"), Contents));
					} else {
						Card1.push(row(P, t!("Boyut"), crate::preview::size_and_bytes(I.size)));
						if let Some(D) = I.size_on_disk {
							Card1.push(row(P, t!("Disk üzerindeki boyut"), crate::preview::size_and_bytes(D)));
						}
					}
				}
			}
		} else if let Some(T) = &self.totals {
			let Dir = self.paths[0].parent().map(|D| breakable(&D.to_string_lossy())).unwrap_or_default();
			let SelFiles = (self.paths.len() as u64).saturating_sub(T.sel_dirs);
			Card1.push(row(P, t!("Seçim"), format!("{} {}, {} {}", group(SelFiles), t!("dosya"), group(T.sel_dirs), t!("klasör"))));
			let Kind = match (&T.same_ext, T.sel_dirs) {
				(Some(Some(E)), 0) if !E.is_empty() => format!("{} .{E}", t!("Tümü şu türde:")),
				(_, D) if D as usize == self.paths.len() => t!("Tümü klasör").to_string(),
				_ => t!("Birden çok tür").to_string(),
			};
			Card1.push(row(P, t!("Tür"), Kind));
			Card1.push(row(P, t!("Konum"), format!("{} {Dir}", t!("Tümü şurada:"))));
			let Suffix = if T.done { String::new() } else { format!(" — {}", t!("hesaplanıyor…")) };
			Card1.push(row(P, t!("Boyut"), format!("{}{Suffix}", crate::preview::size_and_bytes(T.bytes))));
			Card1.push(row(P, t!("Disk üzerindeki boyut"), format!("{}{Suffix}", crate::preview::size_and_bytes(T.on_disk))));
			Card1.push(row(P, t!("İçerik"), format!("{} {}, {} {}", group(T.files), t!("dosya"), group(T.dirs), t!("klasör"))));
		}
		Out.push(card(P, Card1));

		if let Some(Ok(I)) = &self.info {
			let Times: Vec<AnyElement> = [(t!("Oluşturulma"), I.created_ms), (t!("Değiştirilme"), I.modified_ms), (t!("Erişim"), I.accessed_ms)]
				.into_iter()
				.filter(|(_, Ms)| *Ms != 0)
				.map(|(Label, Ms)| row(P, Label, format::datetime_full(Ms)))
				.collect();
			if !Times.is_empty() {
				Out.push(card(P, Times));
			}
		}

		if !self.in_archive() {
			Out.push(self.render_attrs(P, Cx));
		}

		if self.blocked {
			let On = self.unblock;
			Out.push(card(
				P,
				vec![
					section(P, t!("Güvenlik")),
					note(P, t!("Bu dosya başka bir bilgisayardan geldi. Windows, bilgisayarınızı korumak için onu engelleyebilir.")),
					check_row(P, "unblock", t!("Engellemeyi kaldır"), Some(On), Cx.listener(move |V, _, _, Cx| {
						V.unblock = !On;
						Cx.notify();
					})),
				],
			));
		}
		Out.push(
			link_button(P, "win-props", L::ExternalLink, t!("Windows özellikleri (önceki sürümler ve diğerleri)…"))
				.when(no_windows_properties(self.in_archive()), |D| D.hidden()).on_click(Cx.listener(|V, _, _, _| V.windows_properties()))
				.into_any_element(),
		);
		Out

	}

	fn render_attrs(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let A = self.attrs;
		let Dir = self.is_dir() || self.totals.as_ref().is_some_and(|T| T.sel_dirs > 0);
		let Flag = |Id: &'static str, Label: &'static str, F: Flag, Pick: fn(&mut Attrs) -> &mut Flag, Cx: &mut Context<Self>| {
			check_row(P, Id, Label, F.now, Cx.listener(move |V, _, _, Cx| {
				Pick(&mut V.attrs).toggle();
				if Id == "comp" && V.attrs.compressed.now == Some(true) {
					V.attrs.encrypted.now = Some(false);
				}
				if Id == "enc" && V.attrs.encrypted.now == Some(true) {
					V.attrs.compressed.now = Some(false);
				}
				Cx.notify();
			}))
		};
		let mut Rows = vec![
			section(P, t!("Öznitelikler")),
			Flag("ro", if Dir { t!("Salt okunur (yalnızca klasördeki dosyalar için geçerlidir)") } else { t!("Salt okunur") }, A.readonly, |A| &mut A.readonly, Cx),
			Flag("hid", t!("Gizli"), A.hidden, |A| &mut A.hidden, Cx),
			Flag("sys", t!("Sistem özniteliği"), A.system, |A| &mut A.system, Cx),
		];
		let Open = self.advanced_open;
		Rows.push(
			h_flex()
				.id("adv")
				.gap_1p5()
				.py(px(6.))
				.items_center()
				.text_sm()
				.text_color(P.accent)
				.cursor_pointer()
				.hover(|s| s.opacity(0.8))
				.child(Icon::new(if Open { L::ChevronDown } else { L::ChevronRight }).size(icon::SM))
				.child(t!("Gelişmiş öznitelikler"))
				.on_click(Cx.listener(move |V, _, _, Cx| {
					V.advanced_open = !Open;
					Cx.notify();
				}))
				.into_any_element(),
		);
		if Open {
			Rows.push(Flag("arch", if Dir { t!("Klasör arşivlenmeye hazır") } else { t!("Dosya arşivlenmeye hazır") }, A.archive, |A| &mut A.archive, Cx));
			Rows.push(Flag(
				"idx",
				if Dir { t!("Bu klasördeki dosyaların içeriğinin dizinlenmesine izin ver") } else { t!("Bu dosyanın içeriğinin dizinlenmesine izin ver") },
				A.indexed,
				|A| &mut A.indexed,
				Cx,
			));
			if self.caps.0 {
				Rows.push(Flag("comp", t!("Disk alanından tasarruf etmek için içeriği sıkıştır"), A.compressed, |A| &mut A.compressed, Cx));
			}
			if self.caps.1 {
				Rows.push(Flag("enc", t!("Verileri korumak için içeriği şifrele"), A.encrypted, |A| &mut A.encrypted, Cx));
			}
		}
		if Dir && self.attrs.changed() {
			let On = self.recurse;
			Rows.push(check_row(P, "recurse", t!("Değişiklikleri alt klasörlere ve dosyalara da uygula"), Some(On), Cx.listener(move |V, _, _, Cx| {
				V.recurse = !On;
				Cx.notify();
			})));
		}
		card(P, Rows)

	}

	fn render_drive(&self, D: &fw_win::drives::Drive, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		use fw_win::drives::DriveKind;
		let Kind = match D.kind {
			DriveKind::Removable => t!("Çıkarılabilir disk"),
			DriveKind::Network => t!("Ağ sürücüsü"),
			DriveKind::Optical => t!("CD/DVD sürücüsü"),
			_ => t!("Yerel Disk"),
		};
		let CloudMount = crate::places::is_google_drive_mount(D);
		let Used = D.total.saturating_sub(D.free);
		let Frac = D.used_fraction().clamp(0.0, 1.0);
		let Bytes = |N: u64| crate::preview::size_and_bytes(N);
		let Swatch = |c: Hsla| div().size(px(12.)).rounded(px(3.)).bg(c).flex_shrink_0();
		let Full = Frac > 0.9;
		let UsedColor = if Full { P.danger } else { P.accent };
		let mut Out = vec![card(
			P,
			vec![
				row(P, t!("Tür"), Kind.to_string()),
				row(P, t!("Dosya sistemi"), if D.fs.is_empty() { "—".into() } else { D.fs.clone() }),
				match &self.label_input {
					Some(input) => h_flex()
						.w_full()
						.gap_3()
						.items_center()
						.py(px(4.))
						.text_sm()
						.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child(t!("Birim etiketi")))
						.child(text_field(P, input))
						.into_any_element(),
					None => row(P, t!("Birim etiketi"), if D.label.is_empty() { "—".into() } else { D.label.clone() }),
				},
			],
		)];
		Out.push(if CloudMount {
			card(P, vec![div().py(px(7.)).text_sm().text_color(P.text_secondary).child(t!("Bulut kotası için Google One’a bakın")).into_any_element()])
		} else { card(
			P,
			vec![
				h_flex().gap_3().py(px(7.)).text_sm().items_center().child(Swatch(UsedColor)).child(div().w(px(120.)).text_color(P.text_secondary).child(t!("Kullanılan alan"))).child(Bytes(Used)).into_any_element(),
				h_flex().gap_3().py(px(7.)).text_sm().items_center().child(Swatch(P.hover).border_1().border_color(P.border)).child(div().w(px(120.)).text_color(P.text_secondary).child(t!("Boş alan"))).child(Bytes(D.free)).into_any_element(),
				h_flex().gap_3().py(px(7.)).text_sm().items_center().child(div().size(px(12.))).child(div().w(px(120.)).text_color(P.text_secondary).child(t!("Kapasite"))).child(Bytes(D.total)).into_any_element(),
				v_flex()
					.child(
						div()
							.mt_2()
							.mb_1()
							.h(px(14.))
							.w_full()
							.rounded(px(7.))
							.bg(P.hover)
							.border_1()
							.border_color(P.border)
							.child(div().h_full().rounded(px(7.)).bg(UsedColor).w(relative(Frac))),
					)
					.child(div().pb_1().text_xs().text_color(P.text_secondary).child(format!("{} {}", t!("Dolu:"), crate::i18n::pct(Frac * 100.0))))
					.into_any_element(),
			],
		) });
		if !CloudMount && D.kind != DriveKind::Network && D.kind != DriveKind::Optical {
			let Letter = D.letter;
			Out.push(
				link_button(P, "cleanup", L::Eraser, t!("Disk Temizleme…"))
					.on_click(move |_, _, _| {
						let _ = std::process::Command::new("cleanmgr.exe").arg(format!("/d{Letter}")).spawn();
					})
					.into_any_element(),
			);
		}
		Out.push(
			link_button(P, "win-props", L::ExternalLink, t!("Windows özellikleri (araçlar, donanım, kota)…"))
				.when(no_windows_properties(self.in_archive()), |D| D.hidden()).on_click(Cx.listener(|V, _, _, _| V.windows_properties()))
				.into_any_element(),
		);
		Out

	}

	fn render_web_shortcut(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {
		match (&self.web_shortcut, &self.url_input) {
			(Some(Ok(_)), Some(Input)) => {
				let Current = match &self.web_icon {
					Some((F, I)) => format!("{}, {I}", file_name(Path::new(F))),
					None => t!("Varsayılan").to_string(),
				};
				let Start = self.web_icon.clone().unwrap_or_else(|| (r"%SystemRoot%\System32\shell32.dll".to_string(), 13));
				let Custom = self.web_icon.is_some();
				vec![
					card(P, vec![
						h_flex().w_full().gap_3().items_center().py(px(4.)).text_sm()
							.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child("URL"))
							.child(text_field(P, Input)).into_any_element()
					]),
					card(P, vec![
						row(P, t!("Simge"), Current),
						h_flex()
							.gap_4()
							.py_1()
							.child(link_button(P, "url-icon", L::Palette, t!("Simge değiştir…")).on_click(Cx.listener(move |v, _, window, Cx| v.pick_icon(Start.clone(), IconTarget::WebLink, window, Cx))))
							.when(Custom, |d| {
								d.child(link_button(P, "url-icon-reset", L::RotateCcw, t!("Varsayılana geri yükle")).on_click(Cx.listener(|v, _, _, Cx| {
									v.web_icon = None;
									Cx.notify();
								})))
							})
							.into_any_element(),
					]),
				]
			}
			(Some(Err(E)), _) => vec![card(P, vec![row(P, t!("Hata"), E.clone())])],
			_ => vec![],
		}
	}

	fn render_shortcut(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let (Some(D), Some(Inp)) = (&self.link, &self.link_inputs) else { return vec![] };
		let Target = PathBuf::from(fw_win::localized::expand_env(&D.target));
		let TargetType = if D.target.is_empty() {
			t!("Kabuk öğesi").to_string()
		} else if Target.is_dir() {
			t!("Dosya klasörü").to_string()
		} else {
			match ext_of(&Target).as_str() {
				"exe" | "com" | "bat" | "cmd" => t!("Uygulama").to_string(),
				"" => t!("Dosya").to_string(),
				E => format!("{} (.{E})", t!("Dosya")),
			}
		};
		let TargetDir = Target.parent().and_then(|D| D.file_name()).map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let Field = |Label: &'static str, Input: &Entity<InputState>| {
			h_flex()
				.w_full()
				.gap_3()
				.items_center()
				.py(px(4.))
				.text_sm()
				.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child(Label))
				.child(text_field(P, Input))
				.into_any_element()
		};
		let Show = D.show;
		const RUN: [(i32, &str); 3] = [(1, "Normal pencere"), (7, "Simge durumunda"), (3, "Ekranı kaplamış")];
		let Current = RUN.iter().find(|(V, _)| *V == Show).map_or(RUN[0].1, |(_, L)| L);
		let Me = Cx.entity().downgrade();
		let RunBox = select_box("lnk-run", P, crate::i18n::t(Current), move |_| {
			RUN.iter()
				.map(|&(Value, Label)| {
					let Me = Me.clone();
					Choice::new(crate::i18n::t(Label), Value == Show || (Value == 1 && !matches!(Show, 3 | 7)), move |_, Cx| {
						let _ = Me.update(Cx, |V, Cx| {
							if let Some(D) = &mut V.link {
								D.show = Value;
							}
							Cx.notify();
						});
					})
				})
				.collect()
		});
		let LinkAdmin = D.run_as_admin;
		let CompatAdmin = self.compat.run_as_admin;
		let AdminOn = admin_box(LinkAdmin, CompatAdmin, self.compat_all_users.run_as_admin);
		let IconStart = if D.icon.is_empty() { (D.target.clone(), 0) } else { (D.icon.clone(), D.icon_index) };
		let IconText = if D.icon.is_empty() { t!("Hedefin simgesi").to_string() } else { format!("{}, {}", file_name(Path::new(&D.icon)), D.icon_index) };
		let HotkeyRow = {
			let Me = Cx.entity().downgrade();
			let Focus = self.hotkey.focus.clone();
			crate::hotkey_field::row(P, &self.hotkey, t!("Kısayol tuşu"), D.hotkey, move |Window, Cx| {
				let Me = Me.clone();
				crate::hotkey_field::arm(&Focus, std::rc::Rc::new(move |Dec, _, Cx| { let _ = Me.update(Cx, |V, Cx| V.hotkey_decided(Dec, Cx)); }), Window, Cx);
			})
		};
		let mut LinkCard: Vec<AnyElement> = vec![
			Field(t!("Hedef"), &Inp.target),
			Field(t!("Bağımsız değişkenler"), &Inp.args),
			Field(t!("Başlangıç yeri"), &Inp.dir),
			Field(t!("Yorum"), &Inp.comment),
			HotkeyRow,
			h_flex()
				.w_full()
				.gap_3()
				.items_center()
				.py(px(6.))
				.text_sm()
				.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child(t!("Çalıştır")))
				.child(div().flex_1().min_w_0().child(RunBox))
				.into_any_element(),
			check_row(P, "lnk-admin", t!("Yönetici olarak çalıştır"), AdminOn, Cx.listener(move |V, _, _, Cx| {
				if AdminOn.is_some() {
					let (link, compat) = admin_click(LinkAdmin, CompatAdmin);
					if let Some(D) = &mut V.link {
						D.run_as_admin = link;
					}
					V.compat.run_as_admin = compat;
					Cx.notify();
				}
			})),
		];
		if AdminOn.is_none() {
			LinkCard.push(note(P, t!("Bu program tüm kullanıcılar için yönetici olarak çalıştırılıyor; Windows özelliklerinden kapatabilirsiniz.")));
		}
		let T2 = Target.clone();
		vec![
			card(
				P,
				vec![
					row(P, t!("Hedef türü"), TargetType),
					row(P, t!("Hedef konumu"), if TargetDir.is_empty() { "—".into() } else { TargetDir }),
				],
			),
			card(P, LinkCard),
			card(
				P,
				vec![
					row(P, t!("Simge"), IconText),
					h_flex()
						.gap_4()
						.py_1()
						.child(link_button(P, "lnk-icon", L::Palette, t!("Simge değiştir…")).on_click(Cx.listener(move |V, _, Window, Cx| V.pick_icon(IconStart.clone(), IconTarget::Link, Window, Cx))))
						.child(link_button(P, "lnk-open", L::FolderOpen, t!("Dosya konumunu aç")).on_click(move |_, _, Cx| {
							let dir = T2.parent().map(Path::to_path_buf).unwrap_or_else(|| T2.clone());
							crate::workspace::route_ipc(dir.to_string_lossy().into_owned(), Cx);
						}))
						.into_any_element(),
				],
			),
		]

	}

	fn render_compat(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		use fw_win::compat::{Color, Dpi, Mode};
		let Some(Exe) = &self.compat_exe else { return vec![] };
		let c = &self.compat;
		let Me = Cx.entity().downgrade();
		let set = move |F: Box<dyn Fn(&mut Compat)>| {
			let Me = Me.clone();
			move |_: &mut Window, Cx: &mut App| {
				let _ = Me.update(Cx, |V, Cx| {
					F(&mut V.compat);
					Cx.notify();
				});
			}
		};
		let Toggle = |Id: &'static str, Label: &'static str, On: bool, F: fn(&mut Compat), Cx: &mut Context<Self>| {
			check_row(P, Id, Label, Some(On), Cx.listener(move |V, _, _, Cx| {
				F(&mut V.compat);
				Cx.notify();
			}))
		};
		let Mode = c.mode;
		let ModeBox = {
			let set = set.clone();
			select_box("compat-mode", P, Mode.unwrap_or(Mode::Win8).label(), move |_| {
				Mode::ALL.iter().map(|M| {
					let M = *M;
					Choice::new(M.label(), Mode == Some(M), set(Box::new(move |c| c.mode = Some(M))))
				}).collect()
			})
		};
		let color = c.color;
		let ColorBox = {
			let set = set.clone();
			let Label = |c: Color| match c {
				Color::C256 => t!("8 bit (256) renk"),
				Color::C16Bit => t!("16 bit (65536) renk"),
			};
			select_box("compat-color", P, Label(color.unwrap_or(Color::C256)), move |_| {
				[Color::C256, Color::C16Bit].iter().map(|K| {
					let K = *K;
					Choice::new(Label(K), color == Some(K), set(Box::new(move |c| c.color = Some(K))))
				}).collect()
			})
		};
		let Dpi = c.dpi;
		let DpiBox = {
			let set = set.clone();
			let Label = |D: Dpi| match D {
				Dpi::Application => t!("Uygulama"),
				Dpi::System => t!("Sistem"),
				Dpi::SystemEnhanced => t!("Sistem (Gelişmiş)"),
			};
			select_box("compat-dpi", P, Label(Dpi.unwrap_or(Dpi::Application)), move |_| {
				[Dpi::Application, Dpi::System, Dpi::SystemEnhanced].iter().map(|K| {
					let K = *K;
					Choice::new(Label(K), Dpi == Some(K), set(Box::new(move |c| c.dpi = Some(K))))
				}).collect()
			})
		};
		let Indent = |E: AnyElement, On: bool| div().pl(px(30.)).pb_1().when(!On, |D| D.opacity(0.5)).child(E).into_any_element();
		let mut Out = Vec::new();
		if self.link.is_some() {
			Out.push(note(P, &format!("{} {}", t!("Bu ayarlar kısayolun hedefi için geçerlidir:"), breakable(&Exe.to_string_lossy()))));
		}
		Out.push(card(
			P,
			vec![
				section(P, t!("Uyumluluk modu")),
				Toggle("c-mode", t!("Bu programı şunun için uyumluluk modunda çalıştır:"), Mode.is_some(), |c| c.mode = if c.mode.is_some() { None } else { Some(Mode::Win8) }, Cx),
				Indent(ModeBox, Mode.is_some()),
			],
		));
		Out.push(card(
			P,
			vec![
				section(P, t!("Ayarlar")),
				Toggle("c-color", t!("Azaltılmış renk modu"), color.is_some(), |c| c.color = if c.color.is_some() { None } else { Some(Color::C256) }, Cx),
				Indent(ColorBox, color.is_some()),
				Toggle("c-640", t!("640 × 480 ekran çözünürlüğünde çalıştır"), c.res_640, |c| c.res_640 = !c.res_640, Cx),
				Toggle("c-fso", t!("Tam ekran iyileştirmelerini devre dışı bırak"), c.disable_fso, |c| c.disable_fso = !c.disable_fso, Cx),
				Toggle("c-admin", t!("Bu programı yönetici olarak çalıştır"), c.run_as_admin, |c| c.run_as_admin = !c.run_as_admin, Cx),
				Toggle("c-restart", t!("Bu programı yeniden başlatma için kaydet"), c.register_restart, |c| c.register_restart = !c.register_restart, Cx),
				Toggle("c-icc", t!("Eski görüntü ICC renk yönetimini kullan"), c.legacy_icc, |c| c.legacy_icc = !c.legacy_icc, Cx),
			],
		));
		Out.push(card(
			P,
			vec![
				section(P, t!("Yüksek DPI")),
				Toggle("c-dpi", t!("Yüksek DPI ölçeklendirme davranışını geçersiz kıl. Ölçeklendirmeyi yapan:"), Dpi.is_some(), |c| c.dpi = if c.dpi.is_some() { None } else { Some(Dpi::Application) }, Cx),
				Indent(DpiBox, Dpi.is_some()),
			],
		));
		Out.push(note(
			P,
			if self.compat_all_users != Compat::default() {
				t!("Ayarlar yalnızca sizin hesabınız için kaydedilir. Bu program için tüm kullanıcılara ait ayarlar da var; onları Windows özelliklerinden değiştirebilirsiniz.")
			} else {
				t!("Ayarlar yalnızca sizin hesabınız için kaydedilir.")
			},
		));
		Out

	}

	fn render_security(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		use fw_win::security::{RIGHTS, Right};
		let s = match &self.security {
			None => return vec![note(P, t!("Yükleniyor…"))],
			Some(Err(E)) => return vec![card(P, vec![row(P, t!("Hata"), E.clone())]), self.win_props_link(P, Cx)],
			Some(Ok(s)) => s,
		};
		if cfg!(target_os = "linux") {
			return posix_security(P, &self.paths[0], s);
		}
		let IsDir = self.is_dir();
		let mut Out = vec![card(
			P,
			vec![
				row(P, t!("Nesne adı"), breakable(&self.paths[0].to_string_lossy())),
				row(P, t!("Sahip"), s.owner.clone().unwrap_or_else(|| "—".into())),
			],
		)];
		if s.null_dacl {
			Out.push(note(P, t!("Bu öğenin izin listesi yok: herkes her şeyi yapabilir.")));
			Out.push(self.win_props_link(P, Cx));
			return Out;
		}
		let Sel = self.sec_sel.min(s.entries.len().saturating_sub(1));
		let mut List = vec![section(P, t!("Grup veya kullanıcı adları"))];
		for (K, E) in s.entries.iter().enumerate() {
			let On = K == Sel;
			let Group = E.sid.starts_with("S-1-5-32-") || E.sid == "S-1-1-0" || E.sid == "S-1-5-11" || E.sid.starts_with("S-1-15-");
			List.push(
				h_flex()
					.id(("ace", K))
					.gap_2()
					.px_2()
					.py(px(5.))
					.rounded(px(4.))
					.items_center()
					.text_sm()
					.cursor_pointer()
					.when(On, |D| D.bg(P.hover))
					.hover(|D| D.bg(P.hover))
					.child(Icon::new(if Group { L::Users } else { L::User }).size(icon::SM).text_color(P.text_secondary))
					.child(div().flex_1().min_w_0().truncate().child(E.name.clone()))
					.on_click(Cx.listener(move |V, _, _, Cx| {
						V.sec_sel = K;
						Cx.notify();
					}))
					.into_any_element(),
			);
		}
		Out.push(card(P, List));
		if let Some(E) = s.entries.get(Sel) {
			let Allow = fw_win::security::ticks(E.allow, IsDir);
			let Deny = fw_win::security::ticks(E.deny, IsDir);
			let Mark = |On: bool| {
				div()
					.w(px(70.))
					.flex()
					.justify_center()
					.children(On.then(|| Icon::new(L::Check).size(icon::SM).text_color(P.accent)))
			};
			let mut Rows = vec![
				h_flex()
					.py(px(5.))
					.text_xs()
					.text_color(P.text_secondary)
					.child(div().flex_1().min_w_0().truncate().child(format!("{} {}", E.name, t!("için izinler"))))
					.child(div().w(px(70.)).flex().justify_center().child(t!("İzin ver")))
					.child(div().w(px(70.)).flex().justify_center().child(t!("Reddet")))
					.into_any_element(),
			];
			for r in RIGHTS {
				if r == Right::List && !IsDir {
					continue;
				}
				let Label = match r {
					Right::Full => t!("Tam denetim"),
					Right::Modify => t!("Değiştirme"),
					Right::ReadExecute => t!("Okuma ve yürütme"),
					Right::List => t!("Klasör içeriğini listeleme"),
					Right::Read => t!("Okuma"),
					Right::Write => t!("Yazma"),
					Right::Special => t!("Özel izinler"),
				};
				Rows.push(
					h_flex()
						.py(px(5.))
						.text_sm()
						.items_center()
						.child(div().flex_1().child(Label))
						.child(Mark(Allow.contains(&r)))
						.child(Mark(Deny.contains(&r)))
						.into_any_element(),
				);
			}
			Out.push(card(P, Rows));
		}
		if s.protected {
			Out.push(note(P, t!("Bu öğe izinlerini üst klasörden devralmıyor.")));
		}
		Out.push(note(P, t!("İzinleri değiştirmek için Windows'un Güvenlik penceresini kullanın (yönetici izni isteyebilir).")));
		Out.push(self.win_props_link(P, Cx));
		Out

	}

	fn win_props_link(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {
		link_button(P, "win-props2", L::ExternalLink, t!("Windows özellikleri…")).when(no_windows_properties(self.in_archive()), |D| D.hidden()).on_click(Cx.listener(|V, _, _, _| V.windows_properties())).into_any_element()
	}

	fn render_details(&self, P: &Palette) -> Vec<AnyElement> {

		let mut Out = Vec::new();
		if let Some(Inputs) = &self.desc_inputs {
			let Field = |Label: &'static str, Input: &Entity<InputState>| {
				h_flex()
					.w_full()
					.gap_3()
					.items_center()
					.py(px(4.))
					.text_sm()
					.child(div().w(px(150.)).flex_shrink_0().text_color(P.text_secondary).child(Label))
					.child(text_field(P, Input))
					.into_any_element()
			};
			Out.push(card(
				P,
				vec![
					section(P, t!("Açıklama")),
					Field(t!("Başlık"), &Inputs[0]),
					Field(t!("Konu"), &Inputs[1]),
					Field(t!("Etiketler"), &Inputs[2]),
					Field(t!("Yorumlar"), &Inputs[3]),
					Field(t!("Yazarlar"), &Inputs[4]),
					note(P, t!("Dosyanın içine yazılır; birden çok etiket ya da yazar noktalı virgülle ayrılır.")),
				],
			));
		}
		if let Some(Pe) = &self.pe {
			let mut Rows = vec![section(P, t!("Program"))];
			let mut Add = |K: &'static str, V: &Option<String>| {
				if let Some(V) = V.as_ref().filter(|V| !V.trim().is_empty()) {
					Rows.push(row(P, K, V.clone()));
				}
			};
			Add(t!("Dosya açıklaması"), &Pe.description);
			Add(t!("Dosya sürümü"), &Pe.version);
			Add(t!("Ürün adı"), &Pe.product);
			Add(t!("Ürün sürümü"), &Pe.product_version);
			Add(t!("Şirket"), &Pe.company);
			Add(t!("Telif hakkı"), &Pe.copyright);
			Add(t!("Ticari markalar"), &Pe.trademarks);
			Add(t!("Dil"), &Pe.language);
			Add(t!("Özgün dosya adı"), &Pe.original_filename);
			Add(t!("İç ad"), &Pe.internal_name);
			Rows.push(row(P, t!("Mimari"), Pe.arch.to_string()));
			Out.push(card(P, Rows));
		}
		if !self.media.is_empty() {
			let mut Rows = vec![section(P, t!("İçerik"))];
			Rows.extend(self.media.iter().map(|(K, V)| row(P, crate::i18n::t(K), V.clone())));
			Out.push(card(P, Rows));
		}
		if let (Some(path), Some(Ok(I))) = (self.single(), &self.info) {
			let mut Letters = String::new();
			for (Bit, c) in [(READONLY, 'R'), (HIDDEN, 'H'), (0x4, 'S'), (ARCHIVE, 'A'), (COMPRESSED, 'C'), (ENCRYPTED, 'E'), (0x400, 'L'), (0x1000, 'O')] {
				if I.attrs & Bit != 0 {
					Letters.push(c);
				}
			}
			let mut Rows = vec![
				section(P, t!("Dosya")),
				row(P, t!("Ad"), file_name(path)),
				row(P, t!("Klasör yolu"), path.parent().map(|d| breakable(&d.to_string_lossy())).unwrap_or_default()),
			];
			if I.created_ms != 0 {
				Rows.push(row(P, t!("Oluşturulma"), format::datetime_full(I.created_ms)));
			}
			Rows.extend([
				row(P, t!("Değiştirilme"), format::datetime_full(I.modified_ms)),
				row(P, t!("Boyut"), format::size(I.size)),
				row(P, t!("Öznitelikler"), if Letters.is_empty() { "—".into() } else { Letters }),
			]);
			if let Some(Ok(s)) = &self.security {
				if let Some(O) = &s.owner {
					Rows.push(row(P, t!("Sahip"), O.clone()));
				}
			}
			if let Ok(Pc) = std::env::var("COMPUTERNAME") {
				Rows.push(row(P, t!("Bilgisayar"), format!("{Pc} ({})", t!("bu bilgisayar"))));
			}
			Out.push(card(P, Rows));
		}
		if !self.streams.is_empty() {
			let mut Rows = vec![section(P, t!("Veri akışları"))];
			Rows.extend(self.streams.iter().map(|(Name, Size)| row_dyn(P, Name.clone(), format::size(*Size))));
			Rows.push(note(P, t!("Dosyanın içeriğinin yanında tutulan adlandırılmış akışlar (NTFS). İndirilen dosyalardaki Zone.Identifier bunlardan biridir.")));
			Out.push(card(P, Rows));
		}
		Out

	}

	fn render_signatures(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Some(s) = &self.signatures else { return vec![] };
		let mut Out = Vec::new();
		let (OkIcon, color, Text) = match &s.verdict {
			Ok(()) => (L::ShieldCheck, hsla(140. / 360., 0.6, 0.45, 1.), t!("Bu dijital imza geçerli.").to_string()),
			Err(E) => (L::ShieldAlert, P.danger, format!("{} ({})", t!("Bu dijital imza geçerli değil."), verdict_reason(E))),
		};
		Out.push(
			h_flex()
				.gap_2()
				.px_4()
				.py_3()
				.rounded(theme::RADIUS)
				.bg(P.card_bg)
				.border_1()
				.border_color(P.border)
				.items_center()
				.text_sm()
				.child(Icon::new(OkIcon).size(icon::XL).text_color(color))
				.child(div().flex_1().child(Text))
				.into_any_element(),
		);
		let Sel = self.sig_sel.min(s.list.len().saturating_sub(1));
		let mut List = vec![
			h_flex()
				.py(px(5.))
				.text_xs()
				.text_color(P.text_secondary)
				.child(div().flex_1().child(t!("İmzalayan")))
				.child(div().w(px(70.)).child(t!("Özet")))
				.child(div().w(px(130.)).child(t!("Zaman damgası")))
				.into_any_element(),
		];
		for (K, G) in s.list.iter().enumerate() {
			let On = K == Sel;
			List.push(
				h_flex()
					.id(("sig", K))
					.px_1()
					.py(px(5.))
					.rounded(px(4.))
					.text_sm()
					.cursor_pointer()
					.when(On, |D| D.bg(P.hover))
					.hover(|D| D.bg(P.hover))
					.child(div().flex_1().min_w_0().truncate().child(G.signer.clone()))
					.child(div().w(px(70.)).child(G.digest.clone()))
					.child(div().w(px(130.)).child(G.timestamp_ms.map(format::datetime_full).unwrap_or_else(|| t!("Yok").to_string())))
					.on_click(Cx.listener(move |V, _, _, Cx| {
						V.sig_sel = K;
						Cx.notify();
					}))
					.into_any_element(),
			);
		}
		Out.push(card(P, List));
		if let Some(G) = s.list.get(Sel) {
			Out.push(card(
				P,
				vec![
					section(P, t!("İmza ayrıntıları")),
					row(P, t!("İmzalayan"), G.signer.clone()),
					row(P, t!("Veren"), G.issuer.clone()),
					row(P, t!("Özet algoritması"), G.digest.clone()),
					row(P, t!("İmzalanma zamanı"), G.timestamp_ms.map(format::datetime_full).unwrap_or_else(|| t!("Zaman damgası yok").to_string())),
				],
			));
		}
		Out

	}

	fn render_sharing(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let mut Rows = vec![section(P, t!("Ağ dosya ve klasör paylaşımı"))];
		match &self.share {
			Some(s) => {
				Rows.push(row(P, t!("Durum"), t!("Paylaşılıyor").to_string()));
				Rows.push(row(P, t!("Ağ yolu"), s.clone()));
			}
			None => Rows.push(row(P, t!("Durum"), t!("Paylaşılmıyor").to_string())),
		}
		vec![
			card(P, Rows),
			note(P, t!("Paylaşımı açmak ya da değiştirmek yönetici izni gerektirir; Windows'un Paylaşım penceresinden yapılır.")),
			self.win_props_link(P, Cx),
		]

	}

	fn render_customize(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Current = match &self.folder_icon {
			Some((F, I)) => format!("{}, {I}", file_name(Path::new(F))),
			None => t!("Varsayılan").to_string(),
		};
		let Start = self.folder_icon.clone().unwrap_or_else(|| (r"%SystemRoot%\System32\shell32.dll".to_string(), 3));
		let Custom = self.folder_icon.is_some();
		let mut Cards = vec![
			card(
				P,
				vec![
					section(P, t!("Klasör simgesi")),
					row(P, t!("Simge"), Current),
					h_flex()
						.gap_4()
						.py_1()
						.child(link_button(P, "dir-icon", L::Palette, t!("Simge değiştir…")).on_click(Cx.listener(move |v, _, window, Cx| v.pick_icon(Start.clone(), IconTarget::Folder, window, Cx))))
						.when(Custom, |d| {
							d.child(link_button(P, "dir-icon-reset", L::RotateCcw, t!("Varsayılana geri yükle")).on_click(Cx.listener(|v, _, _, Cx| {
								v.folder_icon = None;
								Cx.notify();
							})))
						})
						.into_any_element(),
				],
			),
			note(P, t!("Simge, klasöre bir desktop.ini dosyası yazılarak ayarlanır; Dosya Gezgini de aynı simgeyi gösterir.")),
		];
		if let Some(TagsInput) = &self.folder_tags_input {
			Cards.push(card(
				P,
				vec![
					section(P, t!("Etiketler")),
					h_flex()
						.gap_3()
						.py_1()
						.items_center()
						.text_sm()
						.child(div().w(px(150.)).flex_shrink_0().text_color(P.text_secondary).child(t!("Etiketler")))
						.child(text_field(P, TagsInput))
						.into_any_element(),
				],
			));
			Cards.push(note(P, t!("Etiketler, noktalı virgülle ayrılarak desktop.ini dosyasına yazılır; Dosya Gezgini de aynı etiketleri gösterir.")));
		}
		Cards

	}
}

fn load_one(P: &Path) -> Loaded {

	let mut L = Loaded::default();
	if let Some((Archive, Inner)) = crate::archive_view::split_inside(P) {
		L.info = Some(archive_item_info(&Archive, &Inner));
		return L;
	}
	let info = fw_win::fileinfo::info(P).map_err(|E| E.to_string());
	let IsDir = info.as_ref().is_ok_and(|I| I.is_dir);
	let IsFile = info.as_ref().is_ok_and(|I| !I.is_dir);
	L.blocked = IsFile && fw_win::fileinfo::zone_blocked(P);
	L.streams = fw_win::fileinfo::streams(P);
	if IsFile {
		L.desc = fw_win::props::editable(P);
	}
	L.caps = fw_win::fileinfo::volume_caps(P);
	if IsDir && is_root(P) {
		let Letter = P.to_string_lossy().chars().next().unwrap_or('C').to_ascii_uppercase();
		L.drive = fw_win::drives::list_drives().into_iter().find(|D| D.letter.to_ascii_uppercase() == Letter);
	}
	if IsDir {
		L.share = fw_win::fileinfo::share_of(P);
		if L.drive.is_none() {
			L.folder_icon = fw_win::folder_custom::folder_icon(P);
			L.folder_tags = fw_win::folder_custom::folder_tags(P);
		}
	}
	if IsFile {
		if is_pe(P) {
			L.pe = fw_win::pe::info(P);
		}
		if signable(P) {
			L.signatures = fw_win::signature::read(P);
		}
		if ext_of(P) == "url" {
			L.web_shortcut = Some(fw_win::internet_shortcut::read(P));
		}
		if ext_of(P) == "lnk" {
			L.link = fw_win::shortcut::details(P).ok();
		}
		let Exe = match &L.link {
			Some(D) => Some(PathBuf::from(fw_win::localized::expand_env(&D.target))),
			None => Some(P.to_path_buf()),
		};
		L.compat_exe = Exe.filter(|E| ext_of(E) == "exe");
		if let Some(E) = &L.compat_exe {
			L.compat = fw_win::compat::read(E);
			L.compat_all_users = fw_win::compat::read_all_users(E);
		}
	}
	L.info = Some(info);
	L

}

fn archive_item_info(Archive: &Path, Inner: &Path) -> Result<Info, String> {

	let Parent = Inner.parent().unwrap_or(Path::new(""));
	let Name = Inner.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let Entries = crate::archive_view::list_inside(Archive, Parent).map_err(|E| E.to_string())?;
	let E = Entries.into_iter().find(|E| *E.name == *Name).ok_or_else(|| t!("Arşivde bulunamadı").to_string())?;
	Ok(Info {
		is_dir: E.is_dir(),
		size: E.size,
		size_on_disk: None,
		created_ms: E.created_ms,
		modified_ms: E.modified_ms,
		accessed_ms: 0,
		attrs: 0,
		opens_with: None,
		type_name: None,
	})

}

fn verdict_reason(E: &str) -> String {

	let L = E.to_ascii_lowercase();
	let K = if L.contains("does not match") {
		t!("imza dosyayla uyuşmuyor")
	} else if L.contains("distrust") {
		t!("sertifika açıkça engellenmiş")
	} else if L.contains("not trusted") {
		t!("sertifikaya güvenilmiyor")
	} else if L.contains("expired") {
		t!("sertifikanın süresi dolmuş")
	} else if L.contains("chain") {
		t!("sertifika zinciri kurulamadı")
	} else if L.contains("no signature") {
		t!("imza yok")
	} else if L.contains("revoked") {
		t!("sertifika iptal edilmiş")
	} else if L.contains("code signing") {
		t!("sertifika kod imzalamak için geçerli değil")
	} else {
		return E.to_string();
	};
	K.to_string()

}

fn walk(Dir: &Path, Cancel: &AtomicBool) -> Vec<PathBuf> {

	let mut Out = vec![Dir.to_path_buf()];
	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(D) = Stack.pop() {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Ok(Rd) = std::fs::read_dir(&D) else { continue };
		for E in Rd.flatten() {
			let Ok(Ft) = E.file_type() else { continue };
			if Ft.is_symlink() {
				continue;
			}
			let P = E.path();
			if Ft.is_dir() {
				#[cfg(windows)]
				{
					use std::os::windows::fs::MetadataExt;
					if E.metadata().is_ok_and(|M| M.file_attributes() & 0x400 != 0) {
						continue;
					}
				}
				Stack.push(P.clone());
			}
			Out.push(P);
		}
	}
	Out

}

#[cfg(target_os = "linux")]
fn posix_security(P: &Palette, path: &std::path::Path, s: &fw_win::security::Security) -> Vec<AnyElement> {
	vec![card(
		P,
		vec![
			row(P, t!("Nesne adı"), breakable(&path.to_string_lossy())),
			row(P, t!("Sahip"), s.owner.clone().unwrap_or_else(|| "—".into())),
			row(P, t!("Grup"), s.group.clone().unwrap_or_else(|| "—".into())),
			row(P, t!("İzinler"), fw_win::security::format_mode(s.mode)),
		],
	)]
}

#[cfg(not(target_os = "linux"))]
fn posix_security(_p: &Palette, _path: &std::path::Path, _s: &fw_win::security::Security) -> Vec<AnyElement> {
	Vec::new()
}

fn row(P: &Palette, K: &'static str, V: String) -> AnyElement {

	let Group = SharedString::from(format!("prop-row-{K}-{V}"));
	h_flex()
		.group(Group.clone())
		.w_full()
		.gap_3()
		.items_start()
		.py(px(7.))
		.text_sm()
		.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child(K))
		.child(value_cell(P, Group, V))
		.into_any_element()

}

fn value_cell(P: &Palette, Group: SharedString, V: String) -> AnyElement {

	let Copy = V.clone();
	let Id = ElementId::Name(SharedString::from(format!("{Group}-copy")));
	h_flex()
		.flex_1()
		.min_w_0()
		.gap_2()
		.items_start()
		.child(div().flex_1().min_w_0().child(V))
		.when(!Copy.trim().is_empty(), |D| {
			D.child(
				div()
					.id(Id)
					.flex_shrink_0()
					.p(px(3.))
					.rounded(theme::RADIUS_SM)
					.cursor_pointer()
					.text_color(P.text_secondary)
					.invisible()
					.group_hover(Group, |s| s.visible())
					.hover(|s| s.bg(P.hover))
					.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Kopyala"), Cx))
					.on_click(move |_, _, Cx| Cx.write_to_clipboard(ClipboardItem::new_string(unbreakable(&Copy))))
					.child(Icon::new(L::Copy).size(px(13.))),
			)
		})
		.into_any_element()

}

fn row_dyn(P: &Palette, K: String, V: String) -> AnyElement {

	let Group = SharedString::from(format!("prop-row-{K}-{V}"));
	h_flex()
		.group(Group.clone())
		.w_full()
		.gap_3()
		.items_start()
		.py(px(7.))
		.text_sm()
		.child(div().w(px(130.)).flex_shrink_0().overflow_hidden().text_ellipsis().text_color(P.text_secondary).child(K))
		.child(value_cell(P, Group, V))
		.into_any_element()

}

fn row_with(P: &Palette, K: &'static str, V: String, Action: AnyElement) -> AnyElement {
	h_flex()
		.w_full()
		.gap_3()
		.items_center()
		.py(px(5.))
		.text_sm()
		.child(div().w(px(130.)).flex_shrink_0().text_color(P.text_secondary).child(K))
		.child(div().flex_1().min_w_0().child(V))
		.child(Action)
		.into_any_element()
}

fn section(P: &Palette, Title: &'static str) -> AnyElement {
	div().pt_1().pb(px(2.)).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(P.text_secondary).child(Title).into_any_element()
}

fn title_bar_content_width(ViewportW: Pixels, Rem: Pixels) -> Pixels {

	let Controls = if cfg!(target_os = "macos") {
		caption::TRAFFIC_LIGHTS + space::XS.to_pixels(Rem)
	} else {
		caption::START + caption::BUTTON * 3.
	};
	(ViewportW - Controls - space::LG.to_pixels(Rem)).max(caption::MIN_TITLE)

}

fn note(P: &Palette, Text: &str) -> AnyElement {
	div().text_xs().text_color(P.text_secondary).child(Text.to_string()).into_any_element()
}

fn link_button(P: &Palette, Id: &'static str, icon: L, Label: &'static str) -> Stateful<Div> {
	h_flex()
		.id(Id)
		.gap_1p5()
		.items_center()
		.flex_shrink_0()
		.text_sm()
		.text_color(P.accent)
		.cursor_pointer()
		.hover(|s| s.opacity(0.8))
		.child(Icon::new(icon).size(icon::SM))
		.child(Label)
}

fn text_field(_p: &Palette, Input: &Entity<InputState>) -> AnyElement {
	div().flex_1().min_w_0().child(crate::text_menu::input(Input)).into_any_element()
}

fn card(P: &Palette, Rows: Vec<AnyElement>) -> AnyElement {

	let mut Children = Vec::with_capacity(Rows.len() * 2);
	for (I, r) in Rows.into_iter().enumerate() {
		if I > 0 {
			Children.push(div().w_full().h(px(1.)).bg(P.divider).into_any_element());
		}
		Children.push(r);
	}
	v_flex()
		.w_full()
		.px_4()
		.py_1()
		.rounded(theme::RADIUS)
		.bg(P.card_bg)
		.border_1()
		.border_color(P.border)
		.children(Children)
		.into_any_element()

}

fn check_row(
	P: &Palette,
	Id: &'static str,
	Label: &'static str,
	On: Option<bool>,
	Click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {

	let (Fill, Mark) = match On {
		Some(true) => (Some(P.accent), Some(L::Check)),
		None => (Some(P.accent), Some(L::Minus)),
		Some(false) => (None, None),
	};
	h_flex()
		.id(Id)
		.gap_3()
		.py(px(7.))
		.items_center()
		.text_sm()
		.cursor_pointer()
		.child(
			div()
				.size(px(18.))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.when_some(Fill, |D, c| D.bg(c))
				.when(Fill.is_none(), |D| D.border_1().border_color(P.text_secondary))
				.children(Mark.map(|M| Icon::new(M).size(icon::XS).text_color(P.accent_text))),
		)
		.child(div().flex_1().min_w_0().child(Label))
		.on_click(Click)
		.into_any_element()

}

impl Render for PropsView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let mut P = Palette::for_window(Window);
		if crate::glass::shown(Self::hwnd(Window)) {
			P.card_bg = P.hover;
		}
		self.hotkey.sync(Window);
		if self.frame_dark != Some(P.dark) {
			self.frame_dark = Some(P.dark);
			let h = Self::hwnd(Window);
			if h != 0 {
				fw_win::window::set_dark_mode(h, P.dark);
			}
		}
		let Acrylic = crate::theme::properties_acrylic();
		if self.acrylic_seen != Acrylic {
			self.acrylic_seen = Acrylic;
			Window.set_background_appearance(crate::theme::properties_material());
		}
		self.glass.sync(crate::theme::window_glass(), P.dark, crate::theme::properties_material(), Window, Cx, |V: &mut PropsView| &mut V.glass);
		let Title = match (self.single(), &self.drive) {
			(_, Some(D)) => format!("{} — {}", crate::places::drive_name(D), t!("Özellikler")),
			(Some(path), None) => format!("{} — {}", file_name(path), t!("Özellikler")),
			(None, None) => format!("{} — {}", crate::i18n::items(self.paths.len()), t!("Özellikler")),
		};
		Window.set_window_title(&Title);

		let icon: AnyElement = match (self.entry(), &self.drive) {
			(_, Some(_)) => Icon::new(L::HardDrive).size(px(40.)).text_color(P.text_secondary).into_any_element(),
			(Some(E), None) => {
				let Dir = self.paths[0].parent().map(Path::to_path_buf).unwrap_or_default();
				let Pic = if E.is_dir() {
					self.images.update(Cx, |c, Cx| c.icon_sized(&Dir, &E, 96, Cx))
				} else {
					self.images.update(Cx, |c, Cx| c.thumbnail(&Dir, &E, 96, Cx))
				};
				match Pic {
					Some(Im) => img(Im).size(px(48.)).object_fit(ObjectFit::Contain).into_any_element(),
					None => {
						let Cat = crate::icons::category(&E);
						Icon::new(crate::icons::icon_for(Cat)).size(px(40.)).text_color(theme::kind_color(Cat, P.dark)).into_any_element()
					}
				}
			}
			(None, None) => Icon::new(if self.paths.len() > 1 { L::Files } else { L::File }).size(px(40.)).text_color(P.text_secondary).into_any_element(),
		};
		let Name: AnyElement = match (&self.name, &self.drive) {
			(_, Some(D)) => div().flex_1().min_w_0().text_base().font_weight(FontWeight::SEMIBOLD).child(crate::places::drive_name(D)).into_any_element(),
			(Some(N), None) => text_field(&P, N),
			(None, None) => div().flex_1().min_w_0().text_base().font_weight(FontWeight::SEMIBOLD).child(crate::i18n::items(self.paths.len())).into_any_element(),
		};

		let Pages = self.pages();
		if let Some(Start) = self.start_page.filter(|s| Pages.iter().any(|(Pg, _)| Pg == s)) {
			self.page = Start;
			self.start_page = None;
		}
		if !Pages.iter().any(|(Pg, _)| *Pg == self.page) {
			self.page = Page::General;
		}
		let ShowTabs = Pages.len() > 1;
		let TabBtn = |Pg: Page, Label: &'static str| {
			let On = Pg == self.page;
			div()
				.id(Label)
				.flex_1()
				.h(px(32.))
				.px_2()
				.whitespace_nowrap()
				.flex()
				.items_center()
				.justify_center()
				.text_sm()
				.border_b_2()
				.when(On, |D| D.border_color(P.accent).text_color(P.text).font_weight(FontWeight::SEMIBOLD))
				.when(!On, |D| D.border_color(gpui::transparent_black()).text_color(P.text_secondary).hover(|s| s.text_color(P.text)))
				.child(Label)
				.on_click(Cx.listener(move |V, _, _, Cx| {
					V.page = Pg;
					match Pg {
						Page::Hashes if V.hash.is_none() => {
							let path = V.paths[0].clone();
							V.hash = Some(Cx.new(|Cx| crate::hash_panel::HashPanel::new(path, Cx)));
						}
						Page::Security | Page::Details => V.load_security(Cx),
						_ => {}
					}
					Cx.notify();
				}))
		};
		let SplitRows = Pages.len() > 5 && f32::from(Window.viewport_size().width) < 600.;
		let Tabs = if SplitRows {
			let Mid = Pages.len().div_ceil(2);
			let (Top, Bottom) = Pages.split_at(Mid);
			v_flex()
				.w_full()
				.child(h_flex().w_full().gap_1().border_b_1().border_color(P.divider).children(Top.iter().map(|&(Pg, L)| TabBtn(Pg, L))))
				.child(h_flex().w_full().gap_1().border_b_1().border_color(P.divider).children(Bottom.iter().map(|&(Pg, L)| TabBtn(Pg, L))))
				.into_any_element()
		} else {
			h_flex()
				.w_full()
				.gap_1()
				.border_b_1()
				.border_color(P.divider)
				.children(Pages.iter().map(|&(Pg, L)| TabBtn(Pg, L)))
				.into_any_element()
		};

		let Body: Vec<AnyElement> = match self.page {
			Page::General => self.render_general(&P, Cx),
			Page::Shortcut => self.render_shortcut(&P, Cx),
			Page::WebShortcut => self.render_web_shortcut(&P, Cx),
			Page::Compat => self.render_compat(&P, Cx),
			Page::Security => self.render_security(&P, Cx),
			Page::Details => self.render_details(&P),
			Page::Signatures => self.render_signatures(&P, Cx),
			Page::Sharing => self.render_sharing(&P, Cx),
			Page::Customize => self.render_customize(&P, Cx),
			Page::Hashes => self.hash.clone().map(|h| vec![card(&P, vec![div().py_2().child(h).into_any_element()])]).unwrap_or_default(),
		};

		let Button = |Id: &'static str, Label: &'static str, Primary: bool| {
			div()
				.id(Id)
				.min_w(px(88.))
				.h(px(32.))
				.px_4()
				.flex()
				.items_center()
				.justify_center()
				.rounded(theme::RADIUS_SM)
				.text_sm()
				.cursor_pointer()
				.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).border_2().border_color(transparent_black()))
				.when(!Primary, |D| D.bg(P.hover).border_1().border_color(P.border))
				.when(Primary, |D| D.hover(|s| P.dialog_primary_hover(s)).active(|s| s.bg(P.dialog_colored_button(P.accent, true))))
				.when(!Primary, |D| D.hover(|s| s.bg(P.dialog_button_hover())).active(|s| s.bg(P.dialog_button_pressed())))
				.child(Label)
		};
		let Dirty = self.dirty(Cx);
		let BarW = title_bar_content_width(Window.viewport_size().width, Window.rem_size());

		v_flex()
			.size_full()
			.bg(P.window_bg)
			.text_color(P.text)
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|V, Ev: &KeyDownEvent, Window, Cx| match Ev.keystroke.key.as_str() {
				"escape" => Window.remove_window(),
				"enter" => V.apply(true, Window, Cx),
				_ => {}
			}))
			.child(
				P.title_bar(theme::TITLEBAR_H, typography::CAPTION.apply(
					h_flex()
						.w(BarW)
						.min_w_0()
						.overflow_hidden()
						.gap(space::SM)
						.child(Icon::new(L::Info).size(icon::SM))
						.child(div().flex_1().min_w_0().truncate().child(Title.clone())),
				)),
			)
			.child(
				v_flex()
					.flex_shrink_0()
					.px_5()
					.pt_2()
					.pb_3()
					.gap_3()
					.child(h_flex().gap_3().items_center().child(div().size(px(48.)).flex_shrink_0().flex().items_center().justify_center().child(icon)).child(Name))
					.when(ShowTabs, |D| D.child(Tabs)),
			)
			.child(
				v_flex()
					.id("props-body")
					.flex_1()
					.min_h_0()
					.overflow_y_scroll()
					.px_5()
					.pb_4()
					.gap_4()
					.children(Body),
			)
			.child(
				h_flex()
					.px_5()
					.py_3()
					.gap_2()
					.items_center()
					.border_t_1()
					.border_color(P.divider)
					.child(div().flex_1().min_w_0().text_xs().text_color(P.danger).children(self.error.clone()))
					.child(Button("ok", t!("Tamam"), true).on_click(Cx.listener(|V, _, Window, Cx| V.apply(true, Window, Cx))))
					.child(Button("cancel", t!("İptal"), false).on_click(|_, Window, _| Window.remove_window()))
					.child(
						Button("apply", t!("Uygula"), false)
							.when(!Dirty, |D| D.opacity(0.5))
							.on_click(Cx.listener(|V, _, Window, Cx| V.apply(false, Window, Cx))),
					),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{
		ARCHIVE, AtomicBool, Lock, NOT_INDEXED, Path, READONLY, admin_box, admin_click, attrs_from, breakable, is_pe, is_root, merge_attrs, signable,
		title_bar_content_width, unbreakable, walk,
	};

	#[test]
	fn a_copied_location_keeps_the_text_a_terminal_can_open() {

		let Dir = r"C:\Users\Ornek\Music";
		assert!(breakable(Dir).contains('\u{200B}'));
		assert_eq!(unbreakable(&breakable(Dir)), Dir);
		assert_eq!(unbreakable("3,53 MB (3.699.550 bayt)"), "3,53 MB (3.699.550 bayt)");
		assert_eq!(unbreakable(&breakable("a\u{200B}b.txt")), "a\u{200B}b.txt");
		assert_eq!(unbreakable(r"C:\a\ b"), r"C:\a\ b");

	}

	#[test]
	fn the_file_count_is_grouped_as_the_byte_count_is() {

		use crate::i18n::{Lang, set};
		let Shown = [Lang::from_code("zh-Hans"), Lang::En, Lang::Tr].map(|Lang| {
			set(Lang);
			(super::group(19_535), crate::preview::size_and_bytes(19_535))
		});
		assert_eq!(Shown.each_ref().map(|(Count, _)| Count.as_str()), ["19,535", "19,535", "19.535"]);
		for (Count, Size) in &Shown {
			assert!(Size.contains(&format!("({Count} ")), "{Count} beside {Size}");
		}

	}

	#[test]
	fn a_shared_file_lets_only_its_compatibility_settings_save() {

		assert!(Lock::Shared.allows(true, false));
		assert!(!Lock::Shared.allows(true, true));
		assert!(!Lock::Shared.allows(false, true));
		assert!(!Lock::ReadOnly.allows(true, false));
		assert!(Lock::Open.allows(true, true));

	}

	#[test]
	fn the_admin_box_shows_every_setting_that_starts_a_shortcut_elevated() {

		assert_eq!(admin_box(false, false, false), Some(false));
		assert_eq!(admin_box(true, false, false), Some(true));
		assert_eq!(admin_box(false, true, false), Some(true));
		assert_eq!(admin_box(true, true, false), Some(true));
		assert_eq!(admin_box(false, false, true), None, "only the all-users setting, which Foldwick reads and does not write");
		assert_eq!(admin_box(false, true, true), Some(true));
		assert_eq!(admin_click(true, false), (false, false));
		assert_eq!(admin_click(false, true), (false, false));
		assert_eq!(admin_click(true, true), (false, false));
		assert_eq!(admin_click(false, false), (true, false));

	}

	#[test]
	fn title_bar_content_leaves_room_for_window_controls() {

		use gpui::px;
		assert_eq!(title_bar_content_width(px(500.), px(16.)), px(370.));
		assert_eq!(title_bar_content_width(px(420.), px(16.)), px(290.));
		assert_eq!(title_bar_content_width(px(150.), px(16.)), px(80.));
		assert_eq!(title_bar_content_width(px(500.), px(20.)), px(366.));

	}

	#[test]
	fn attribute_tristates_merge() {

		let mut Acc = [None; 7];
		merge_attrs(&mut Acc, READONLY | ARCHIVE, true);
		merge_attrs(&mut Acc, ARCHIVE | NOT_INDEXED, false);
		assert_eq!(&Acc[..4], &[None, Some(false), Some(true), None]);
		let mut A = attrs_from(Acc);
		assert!(!A.changed());
		A.readonly.toggle();
		assert!(A.changed());
		A.commit();
		assert!(!A.changed());

	}

	#[test]
	fn system_attribute_is_independent_and_tracks_mixed_selections() {

		let mut Acc = [None; 7];
		merge_attrs(&mut Acc, super::SYSTEM, true);
		merge_attrs(&mut Acc, super::SYSTEM | super::HIDDEN, false);
		assert_eq!(Acc[6], Some(true));
		assert_eq!(Acc[1], None);
		let mut A = attrs_from(Acc);
		A.system.toggle();
		assert!(A.changed());
		assert!(!A.hidden.changed());
		A.commit();
		assert!(!A.changed());
		merge_attrs(&mut Acc, 0, false);
		assert_eq!(Acc[6], None);

	}

	#[test]
	fn kinds_of_files() {

		assert!(is_pe(Path::new(r"C:\a\b.EXE")) && is_pe(Path::new("x.dll")) && !is_pe(Path::new("x.txt")));
		assert!(signable(Path::new("kur.msi")) && signable(Path::new("a.ps1")) && !signable(Path::new("a.png")));
		assert!(is_root(Path::new(r"C:\")) && !is_root(Path::new(r"C:\Windows")));

	}

	#[test]
	fn walking_a_tree() {

		let D = std::env::temp_dir().join(format!("fw-props-walk-{}", std::process::id()));
		std::fs::create_dir_all(D.join("a/b")).unwrap();
		std::fs::write(D.join("a/b/x.txt"), b"x").unwrap();
		std::fs::write(D.join("y.txt"), b"y").unwrap();
		let All = walk(&D, &AtomicBool::new(false));
		assert_eq!(All.len(), 5, "{All:?}");
		std::fs::remove_dir_all(&D).unwrap();

	}
}
