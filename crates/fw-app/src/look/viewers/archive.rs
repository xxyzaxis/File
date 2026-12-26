use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::look::viewer::{MoreItem, Prepared, Probe, Viewer};
use crate::t;
use crate::theme::Palette;

#[derive(Default)]
pub struct ArchiveViewer {
	view: Option<Entity<ArchiveView>>,
	path: PathBuf,
}

impl Viewer for ArchiveViewer {
	fn name(&self) -> &'static str {
		"archive"
	}
	fn priority(&self) -> i32 {
		-5
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && fw_archive::is_supported(&F.path) && fw_win::apppkg::kind_of(&F.path).is_none()
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		self.path = F.path.clone();
		let path = F.path.clone();
		self.view = Some(Cx.new(|Cx| ArchiveView::new(path, Cx)));
		let mut P = Prepared::new((760.0, 560.0), super::file_name(&F.path));
		P.drag_by_body = false;
		P

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn more_menu(&self) -> Vec<MoreItem> {

		let path = self.path.clone();
		vec![MoreItem {
			label: t!("foldwick'te aç").into(),
			action: Rc::new(move |_, cx: &mut App| {
				crate::look::LookManager::close(cx);
				open_in_foldwick(path.clone());
			}),
		}]

	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

pub fn foldwick_launch(path: &Path) -> (String, String) {

	let P = path.display().to_string();
	if crate::archive_view::is_browsable(path) {
		(P.clone(), P)
	} else {
		(format!("{}{P}", crate::workspace::SELECT_PREFIX), format!("/select,{P}"))
	}

}

fn open_in_foldwick(path: PathBuf) {
	std::thread::spawn(move || {
		let (Msg, Arg) = foldwick_launch(&path);
		fw_win::look::win::allow_any_foreground();
		if fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &Msg) {
			return;
		}
		let Exe = std::env::current_exe().map(|E| E.with_file_name("foldwick.exe"));
		match Exe {
			Ok(Exe) if Exe.exists() => {
				if let Err(E) = std::process::Command::new(Exe).arg(Arg).spawn() {
					log::warn!("foldwick başlatılamadı: {E}");
				}
			}
			_ => log::warn!("foldwick.exe bulunamadı"),
		}
	});
}

#[derive(Debug, Default)]
pub struct Node {
	pub name: String,
	pub key: String,
	pub is_dir: bool,
	pub size: u64,
	pub modified_ms: i64,
	pub children: Vec<Node>,
}

#[derive(Debug, Default)]
pub struct Tree {
	pub root: Node,
	pub folders: usize,
	pub files: usize,
	pub size: u64,
	pub packed: u64,
}

#[derive(Default)]
struct Building {
	is_dir: bool,
	size: u64,
	modified_ms: i64,
	children: BTreeMap<String, Building>,
}

fn finish(Name: String, Key: String, B: Building) -> Node {

	let mut Children: Vec<Node> = B
		.children
		.into_iter()
		.map(|(n, c)| {
			let K = if Key.is_empty() { n.clone() } else { format!("{Key}/{n}") };
			finish(n, K, c)
		})
		.collect();
	Children.sort_by(|A, B| B.is_dir.cmp(&A.is_dir).then_with(|| fw_core::sort::natural_cmp(&A.name, &B.name)));
	let Size = if B.is_dir { Children.iter().map(|c| c.size).sum() } else { B.size };
	Node { name: Name, key: Key, is_dir: B.is_dir, size: Size, modified_ms: B.modified_ms, children: Children }

}

pub fn build_tree(Entries: &[fw_archive::ArchiveEntry]) -> Tree {

	let mut Root = Building { is_dir: true, ..Default::default() };
	let (mut Folders, mut Files, mut Size, mut Packed) = (0, 0, 0u64, 0u64);
	for E in Entries {
		let Norm = E.path.replace('\\', "/");
		let Parts: Vec<&str> = Norm.split('/').filter(|P| !P.is_empty() && *P != ".").collect();
		if Parts.is_empty() {
			continue;
		}
		let mut Cur = &mut Root;
		for (I, Part) in Parts.iter().enumerate() {
			let Last = I + 1 == Parts.len();
			let Dir = !Last || E.is_dir;
			let IsNew = !Cur.children.contains_key(*Part);
			let Node = Cur.children.entry((*Part).to_string()).or_default();
			if IsNew {
				if Dir {
					Folders += 1;
				} else {
					Files += 1;
				}
			}
			if Dir {
				Node.is_dir = true;
			} else {
				Node.size = E.size;
				Node.modified_ms = E.modified_ms;
			}
			Cur = Node;
		}
		if !E.is_dir {
			Size += E.size;
			Packed += E.packed;
		}
	}
	Tree { root: finish(String::new(), String::new(), Root), folders: Folders, files: Files, size: Size, packed: Packed }

}

pub struct Row<'a> {
	pub depth: usize,
	pub key: String,
	pub node: &'a Node,
}

pub fn rows<'a>(Root: &'a Node, Open: &HashSet<String>) -> Vec<Row<'a>> {

	fn walk<'a>(n: &'a Node, Depth: usize, Open: &HashSet<String>, Out: &mut Vec<Row<'a>>) {
		for c in &n.children {
			Out.push(Row { depth: Depth, key: c.key.clone(), node: c });
			if c.is_dir && Open.contains(&c.key) {
				walk(c, Depth + 1, Open, Out);
			}
		}
	}
	let mut Out = Vec::new();
	walk(Root, 0, Open, &mut Out);
	Out

}

pub struct ArchiveView {
	path: PathBuf,
	tree: Option<Tree>,
	error: Option<String>,
	open: HashSet<String>,
	rows: Option<Rc<Vec<ShownRow>>>,
	scroll: UniformListScrollHandle,
	_task: Task<()>,
}

type ShownRow = (usize, String, String, bool, u64, i64, bool, L);

impl ArchiveView {
	fn new(path: PathBuf, Cx: &mut Context<Self>) -> Self {

		let P = path.clone();
		let Opts = crate::archive_view::options(&path);
		let Task = Cx.background_spawn(async move { fw_archive::list_with(&P, &Opts).map(|List| build_tree(&List)) });
		let Task = Cx.spawn(async move |This, Cx| {
			let R = Task.await;
			let _ = This.update(Cx, |V, Cx| {
				V.rows = None;
				match R {
					Ok(Tree) => {
						if Tree.root.children.len() == 1 && Tree.root.children[0].is_dir {
							V.open.insert(Tree.root.children[0].key.clone());
						}
						V.tree = Some(Tree);
					}
					Err(E) => {
						V.error = Some(if crate::archive_view::password_problem(&E).is_some() {
							t!("Bu arşiv parolalı; içeriğini görmek için klasör olarak açın").to_string()
						} else {
							format!("{E:#}")
						})
					}
				}
				Cx.notify();
			});
		});
		Self { path, tree: None, error: None, open: HashSet::new(), rows: None, scroll: UniformListScrollHandle::new(), _task: Task }

	}

	fn kind_label(&self) -> String {

		let Name = self.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
		let Ext = if Name.ends_with(".tar.gz") || Name.ends_with(".tgz") {
			"TAR.GZ".to_string()
		} else {
			self.path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_uppercase()
		};
		format!("{Ext} {}", t!("arşivi"))

	}
}

fn icon_for(n: &Node) -> L {

	if n.is_dir {
		return L::Folder;
	}
	let Ext = n.name.rsplit_once('.').map(|(_, E)| E.to_ascii_lowercase()).unwrap_or_default();
	match Ext.as_str() {
		"jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "svg" | "heic" | "avif" | "tif" | "tiff" => L::FileImage,
		"mp4" | "mkv" | "mov" | "avi" | "webm" | "mts" | "m2ts" | "mxf" => L::FileVideoCamera,
		"mp3" | "flac" | "wav" | "m4a" | "ogg" | "opus" | "aac" => L::FileMusic,
		"zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" | "bz2" | "cab" | "iso" => L::FileArchive,
		"rs" | "c" | "cpp" | "h" | "py" | "js" | "ts" | "json" | "xml" | "html" | "css" | "toml" | "yaml" | "yml" => L::FileCode,
		"txt" | "md" | "log" | "pdf" | "doc" | "docx" | "rtf" => L::FileText,
		"xls" | "xlsx" | "csv" => L::FileSpreadsheet,
		_ => L::File,
	}

}

impl Render for ArchiveView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(window);
		let Some(Tree) = &self.tree else {
			let Msg = self.error.clone().unwrap_or_else(|| t!("Yükleniyor…").to_string());
			return div()
				.size_full()
				.flex()
				.items_center()
				.justify_center()
				.p_4()
				.text_color(if self.error.is_some() { P.danger } else { P.text_secondary })
				.child(Msg)
				.into_any_element();
		};
		let Summary = format!(
			"{}, {} {} {} {} {}",
			self.kind_label(),
			Tree.folders,
			t!("klasör"),
			t!("ve"),
			Tree.files,
			t!("dosya")
		);
		let Sizes = format!(
			"{} {} · {} {}",
			t!("Sıkıştırılmış:"),
			if Tree.packed > 0 { format::size(Tree.packed) } else { "—".into() },
			t!("Açılmış:"),
			format::size(Tree.size)
		);
		let List = match &self.rows {
			Some(R) => R.clone(),
			None => {
				let Built: Vec<ShownRow> = rows(&Tree.root, &self.open)
					.into_iter()
					.map(|R| {
						let Open = self.open.contains(&R.key);
						(R.depth, R.key, R.node.name.clone(), R.node.is_dir, R.node.size, R.node.modified_ms, Open, icon_for(R.node))
					})
					.collect();
				let Built = Rc::new(Built);
				self.rows = Some(Built.clone());
				Built
			}
		};
		let n = List.len();
		let View = cx.entity().downgrade();
		v_flex()
			.size_full()
			.bg(P.content_bg)
			.child(
				v_flex()
					.px_4()
					.py_3()
					.gap_0p5()
					.border_b_1()
					.border_color(P.divider)
					.child(div().text_sm().text_color(P.text).child(Summary))
					.child(div().text_xs().text_color(P.text_secondary).child(Sizes)),
			)
			.child(
				uniform_list("look-archive", n, move |Range, _window, _cx| {
					Range
						.map(|I| {
							let (Depth, Key, Name, IsDir, Size, Ms, Open, icon) = List[I].clone();
							let View = View.clone();
							h_flex()
								.id(I)
								.w_full()
								.h(px(26.0f32))
								.px_3()
								.gap_1p5()
								.items_center()
								.text_sm()
								.hover(|S| S.bg(P.hover))
								.child(div().w(px(Depth as f32 * 16.0)).flex_shrink_0())
								.child(
									div()
										.w(px(14.))
										.flex_shrink_0()
										.when(IsDir, |D| D.child(Icon::new(if Open { L::ChevronDown } else { L::ChevronRight }).size(icon::XS))),
								)
								.child(Icon::new(icon).size(icon::MD).text_color(if IsDir { rgb(0xE8B931).into() } else { P.text_secondary }))
								.child(div().flex_1().min_w_0().truncate().text_color(P.text).child(crate::rtl::display_text(&Name)))
								.child(div().w(px(90.)).flex_shrink_0().text_right().text_color(P.text_secondary).child(if IsDir {
									String::new()
								} else {
									format::size(Size)
								}))
								.child(div().w(px(130.)).flex_shrink_0().text_right().text_xs().text_color(P.text_tertiary).child(if Ms > 0 {
									format::datetime(Ms)
								} else {
									String::new()
								}))
								.when(IsDir, |D| {
									D.on_click(move |_, _, cx| {
										let _ = View.update(cx, |V, cx| {
											if !V.open.remove(&Key) {
												V.open.insert(Key.clone());
											}
											V.rows = None;
											cx.notify();
										});
									})
								})
						})
						.collect()
				})
				.track_scroll(&self.scroll)
				.flex_1(),
			)
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{build_tree, rows, foldwick_launch};

	#[test]
	fn archives_open_in_foldwick_as_folder_or_selected() {

		let Zip = std::path::Path::new(r"C:\a b\x.zip");
		assert_eq!(foldwick_launch(Zip), (r"C:\a b\x.zip".to_string(), r"C:\a b\x.zip".to_string()));
		let Gz = std::path::Path::new(r"C:\a\log.gz");
		let (Msg, Arg) = foldwick_launch(Gz);
		assert_eq!(Msg, format!("{}C:\\a\\log.gz", crate::workspace::SELECT_PREFIX));
		assert_eq!(Arg, r"/select,C:\a\log.gz");
		assert_eq!(crate::workspace::parse_launch(&Msg).1.as_deref(), Some("log.gz"));

	}

	fn e(path: &str, IsDir: bool, Size: u64) -> fw_archive::ArchiveEntry {
		fw_archive::ArchiveEntry { path: path.into(), size: Size, packed: Size / 2, is_dir: IsDir, modified_ms: 0, encrypted: false, is_link: false }
	}

	#[test]
	fn builds_tree_from_flat_list() {

		let T = build_tree(&[e("a/b/c.txt", false, 10), e("a/d.txt", false, 5), e("e/", true, 0)]);
		assert_eq!(T.folders, 3);
		assert_eq!(T.files, 2);
		assert_eq!(T.root.children.len(), 2);
		assert_eq!((T.size, T.packed), (15, 7));

	}

	#[test]
	fn folders_first_then_names() {

		let T = build_tree(&[e("z.txt", false, 1), e("b/x", false, 1), e("a.txt", false, 1)]);
		let Names: Vec<_> = T.root.children.iter().map(|n| n.name.as_str()).collect();
		assert_eq!(Names, ["b", "a.txt", "z.txt"]);

	}

	#[test]
	fn rows_follow_expansion() {

		let T = build_tree(&[e("a/b/c.txt", false, 10), e("a/d.txt", false, 5), e("e/", true, 0)]);
		let mut Open = std::collections::HashSet::new();
		assert_eq!(rows(&T.root, &Open).len(), 2);
		Open.insert("a".to_string());
		let R = rows(&T.root, &Open);
		assert_eq!(R.iter().map(|R| (R.depth, R.key.as_str())).collect::<Vec<_>>(), [(0, "a"), (1, "a/b"), (1, "a/d.txt"), (0, "e")]);

	}

	#[test]
	fn backslashes_and_dot_segments() {

		let T = build_tree(&[e("a\\b.txt", false, 1), e("./c.txt", false, 1)]);
		assert_eq!(T.folders, 1);
		assert_eq!(T.files, 2);

	}
}
