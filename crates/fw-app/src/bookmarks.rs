use std::path::{Path, PathBuf};

use gpui::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Bookmark {
	Link { name: String, target: String },
	Folder { name: String, children: Vec<Bookmark> },
}

impl Bookmark {
	pub fn name(&self) -> &str {
		match self {
			Bookmark::Link { name: Name, .. } | Bookmark::Folder { name: Name, .. } => Name,
		}
	}

	pub fn for_path(path: &Path) -> Self {

		let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
		Bookmark::Link { name: Name, target: path.to_string_lossy().into_owned() }

	}
}

pub fn local_path(Target: &str) -> Option<PathBuf> {

	let T = Target.trim();
	let B = T.as_bytes();
	let IsPath = (B.len() >= 2 && B[1] == b':' && B[0].is_ascii_alphabetic()) || T.starts_with("\\\\");
	IsPath.then(|| PathBuf::from(T))

}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bookmarks {
	pub items: Vec<Bookmark>,
	#[serde(skip)]
	unreadable: bool,
}

impl Global for Bookmarks {}

type PendingEdit = Box<dyn FnOnce(&mut Vec<Bookmark>)>;

#[derive(Default)]
struct BookmarkLoad {
	ready: bool,
	pending: Vec<PendingEdit>,
}

impl Global for BookmarkLoad {}

fn file() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("bookmarks.json"))
}

fn ensure_loaded(Cx: &mut App) {

	if Cx.has_global::<BookmarkLoad>() {
		return;
	}
	if !Cx.has_global::<Bookmarks>() {
		Cx.set_global(Bookmarks::default());
	}
	let Some(path) = file() else {
		Cx.set_global(BookmarkLoad { ready: true, pending: Vec::new() });
		return;
	};
	Cx.set_global(BookmarkLoad { ready: false, pending: Vec::new() });
	Cx.spawn(async move |Cx| {
		let Loaded = Cx.background_executor().spawn(async move { load(&path) }).await;
		Cx.update(|Cx| finish_load(Loaded, Cx));
	})
	.detach();

}

fn apply_loaded(mut Loaded: Bookmarks, Pending: Vec<PendingEdit>) -> (Bookmarks, bool) {

	let HadPending = !Pending.is_empty();
	for Edit in Pending {
		Edit(&mut Loaded.items);
	}
	(Loaded, HadPending)

}

fn finish_load(Loaded: Bookmarks, Cx: &mut App) {

	let Pending = {
		let State = Cx.global_mut::<BookmarkLoad>();
		State.ready = true;
		std::mem::take(&mut State.pending)
	};
	let (Store, ShouldSave) = apply_loaded(Loaded, Pending);
	Cx.set_global(Store.clone());
	if ShouldSave {
		spawn_save(Store);
	}
	Cx.refresh_windows();

}

pub fn is_loading(Cx: &App) -> bool {
	Cx.try_global::<BookmarkLoad>().is_some_and(|State| !State.ready)
}

pub fn items(Cx: &mut App) -> Vec<Bookmark> {

	ensure_loaded(Cx);
	Cx.global::<Bookmarks>().items.clone()

}

fn load(path: &Path) -> Bookmarks {

	let Text = match fw_core::read_config(path) {
		Ok(T) => T,
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Bookmarks::default(),
		Err(E) if E.kind() == std::io::ErrorKind::InvalidData => {
			log::warn!("bookmarks: {E}");
			fw_core::backup_corrupt(path);
			return Bookmarks::default();
		}
		Err(E) => {
			log::warn!("bookmarks: {E}");
			return Bookmarks {
				items: Vec::new(),
				unreadable: true,
			};
		}
	};
	match serde_json::from_str::<Bookmarks>(Text.trim_start_matches('\u{feff}')) {
		Ok(Store) => Store,
		Err(E) => {
			log::warn!("bookmarks: {E}");
			fw_core::backup_corrupt(path);
			Bookmarks::default()
		}
	}

}

fn save(path: &Path, Store: &Bookmarks) -> std::io::Result<()> {

	if Store.unreadable {
		return Err(std::io::Error::new(
			std::io::ErrorKind::PermissionDenied,
			"bookmarks file could not be read; refusing to overwrite",
		));
	}
	let Text = serde_json::to_string_pretty(Store).map_err(|E| std::io::Error::other(E))?;
	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let Tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), n));
	let Written = std::fs::write(&Tmp, Text).and_then(|()| std::fs::rename(&Tmp, path));
	if Written.is_err() {
		let _ = std::fs::remove_file(&Tmp);
	}
	Written

}

fn spawn_save(Store: Bookmarks) {

	let Some(path) = file() else { return };
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	static LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let Mine = LATEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
	std::thread::spawn(move || {
		let _turn = LOCK.lock().unwrap_or_else(|E| E.into_inner());
		if Mine < LATEST.load(std::sync::atomic::Ordering::Relaxed) {
			return;
		}
		if let Err(E) = save(&path, &Store) {
			log::warn!("bookmarks save: {E}");
		}
	});

}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut Vec<Bookmark>) + 'static) {

	ensure_loaded(Cx);
	if !Cx.global::<BookmarkLoad>().ready {
		Cx.global_mut::<BookmarkLoad>().pending.push(Box::new(F));
		return;
	}
	let mut Store = Cx.global::<Bookmarks>().clone();
	F(&mut Store.items);
	Cx.set_global(Store.clone());
	spawn_save(Store);
	Cx.refresh_windows();

}

fn unescape(S: &str) -> String {
	S.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn escape(S: &str) -> String {
	S.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn attr(Tag: &str, Name: &str) -> Option<String> {

	let Lower = Tag.to_ascii_lowercase();
	let At = Lower.find(&format!("{Name}=\""))? + Name.len() + 2;
	let End = Tag[At..].find('"')? + At;
	Some(Tag[At..End].to_string())

}

fn percent_decode(S: &str) -> String {

	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'%' && I + 2 < B.len() {
			if let Ok(V) = u8::from_str_radix(std::str::from_utf8(&B[I + 1..I + 3]).unwrap_or(""), 16) {
				Out.push(V);
				I += 3;
				continue;
			}
		}
		Out.push(B[I]);
		I += 1;
	}
	String::from_utf8_lossy(&Out).into_owned()

}

fn percent_encode_path(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for c in S.chars() {
		match c {
			'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' | '/' | ':' | '(' | ')' | '!' | '$' | '\'' | '*' | ',' | ';' | '=' | '@' | '+' => Out.push(c),
			_ => {
				let mut Buf = [0u8; 4];
				for Byte in c.encode_utf8(&mut Buf).bytes() {
					Out.push_str(&format!("%{Byte:02X}"));
				}
			}
		}
	}
	Out

}

fn target_of(Href: &str) -> String {

	let H = Href.trim();
	match H.strip_prefix("file:///").or_else(|| H.strip_prefix("FILE:///")) {
		Some(Rest) => percent_decode(Rest).replace('/', "\\"),
		None => match H.strip_prefix("file://") {
			Some(Rest) => format!("\\\\{}", percent_decode(Rest).replace('/', "\\")),
			None => H.to_string(),
		},
	}

}

fn href_of(Target: &str) -> String {
	match local_path(Target) {
		Some(P) => {
			let S = P.to_string_lossy().replace('\\', "/");
			match S.strip_prefix("//") {
				Some(Share) => format!("file://{}", percent_encode_path(Share)),
				None => format!("file:///{}", percent_encode_path(&S)),
			}
		}
		None => Target.to_string(),
	}
}

pub fn parse_html(Text: &str) -> Vec<Bookmark> {

	let Lower = Text.to_ascii_lowercase();
	let mut Stack: Vec<(String, Vec<Bookmark>, bool)> = vec![(String::new(), Vec::new(), false)];
	let mut Header: Option<(String, bool)> = None;
	let mut Toolbar: Option<Vec<Bookmark>> = None;
	let mut I = 0;
	while let Some(Off) = Lower[I..].find('<') {
		let Start = I + Off;
		let Some(Len) = Lower[Start..].find('>') else { break };
		let End = Start + Len;
		let Tag = &Lower[Start + 1..End];
		let Raw = &Text[Start + 1..End];
		I = End + 1;
		if Tag.starts_with("h3") {
			let Close = Lower[I..].find("</h3>").map_or(I, |O| I + O);
			Header = Some((unescape(&Text[I..Close]), Tag.contains("personal_toolbar_folder=\"true\"")));
			I = Close;
		} else if Tag == "a" || Tag.starts_with("a ") {
			let Close = Lower[I..].find("</a>").map_or(I, |O| I + O);
			let Name = unescape(&Text[I..Close]);
			if let Some(Href) = attr(Raw, "href") {
				let Target = target_of(&unescape(&Href));
				let Name = if Name.is_empty() { Target.clone() } else { Name };
				if let Some(Top) = Stack.last_mut() {
					Top.1.push(Bookmark::Link { name: Name, target: Target });
				}
			}
			I = Close;
		} else if Tag.starts_with("dl") {
			let (Name, IsToolbar) = Header.take().unwrap_or_default();
			Stack.push((Name, Vec::new(), IsToolbar));
		} else if Tag.starts_with("/dl") && Stack.len() > 1 {
			let (Name, Children, IsToolbar) = Stack.pop().unwrap_or_default();
			if IsToolbar && Toolbar.is_none() {
				Toolbar = Some(Children);
			} else if Name.is_empty() {
				if let Some(Top) = Stack.last_mut() {
					Top.1.extend(Children);
				}
			} else if let Some(Top) = Stack.last_mut() {
				Top.1.push(Bookmark::Folder { name: Name, children: Children });
			}
		}
	}
	while Stack.len() > 1 {
		let (Name, Children, IsToolbar) = Stack.pop().unwrap_or_default();
		if IsToolbar && Toolbar.is_none() {
			Toolbar = Some(Children);
		} else if let Some(Top) = Stack.last_mut() {
			if Name.is_empty() {
				Top.1.extend(Children);
			} else {
				Top.1.push(Bookmark::Folder { name: Name, children: Children });
			}
		}
	}
	let Rest = Stack.pop().map(|S| S.1).unwrap_or_default();
	let mut Out = Toolbar.unwrap_or_default();
	Out.extend(Rest);
	Out

}

pub fn to_html(Items: &[Bookmark]) -> String {

	fn write(Out: &mut String, Items: &[Bookmark], Depth: usize) {

		let Pad = "    ".repeat(Depth);
		for B in Items {
			match B {
				Bookmark::Link { name: Name, target: Target } => {
					Out.push_str(&format!("{Pad}<DT><A HREF=\"{}\">{}</A>\n", escape(&href_of(Target)), escape(Name)));
				}
				Bookmark::Folder { name: Name, children: Children } => {
					Out.push_str(&format!("{Pad}<DT><H3>{}</H3>\n{Pad}<DL><p>\n", escape(Name)));
					write(Out, Children, Depth + 1);
					Out.push_str(&format!("{Pad}</DL><p>\n"));
				}
			}
		}

	}
	let Now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_secs()).unwrap_or(0);
	let mut Out = String::from(
		"<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!-- This is an automatically generated file.\n     It will be read and overwritten.\n     DO NOT EDIT! -->\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
	);
	Out.push_str(&format!("    <DT><H3 ADD_DATE=\"{Now}\" LAST_MODIFIED=\"{Now}\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks</H3>\n    <DL><p>\n"));
	write(&mut Out, Items, 2);
	Out.push_str("    </DL><p>\n</DL><p>\n");
	Out

}

#[cfg(test)]
mod tests {
	use super::{Bookmark, Bookmarks, PendingEdit, apply_loaded, load, parse_html, save, to_html};

	#[test]
	fn reads_the_toolbar_folder_first_then_the_rest() {

		let Items = parse_html(r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1498714413" LAST_MODIFIED="1552072263" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks</H3>
    <DL><p>
        <DT><A HREF="file:///D:/Projects/My%20Folder" ADD_DATE="1498714479" ICON="data:image/png;base64,AAAA">My Folder</A>
        <DT><H3>More</H3>
        <DL><p>
            <DT><A HREF="https://example.com/a?b=1&amp;c=2">Web &amp; more</A>
        </DL><p>
    </DL><p>
    <DT><A HREF="file:///C:/Tools">Tools</A>
</DL><p>
"#);
		assert_eq!(
			Items,
			vec![
				Bookmark::Link { name: "My Folder".into(), target: r"D:\Projects\My Folder".into() },
				Bookmark::Folder {
					name: "More".into(),
					children: vec![Bookmark::Link { name: "Web & more".into(), target: "https://example.com/a?b=1&c=2".into() }]
				},
				Bookmark::Link { name: "Tools".into(), target: r"C:\Tools".into() },
			]
		);

	}

	#[test]
	fn reads_a_real_file() {

		let Some(path) = std::env::var_os("BOOKMARKS_FILE") else { return };
		let Text = std::fs::read_to_string(path).unwrap();
		let Items = parse_html(Text.trim_start_matches('\u{feff}'));
		for B in &Items {
			println!("{B:?}");
		}
		assert!(!Items.is_empty());
		assert_eq!(parse_html(&to_html(&Items)), Items);

	}

	#[test]
	fn a_damaged_file_is_kept_aside_not_overwritten() {

		let Dir = std::env::temp_dir().join(format!("fw-bookmarks-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("bookmarks.json");

		assert!(load(&path).items.is_empty());
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 0);

		std::fs::write(&path, "[{\"kind\":\"link\",\"name\":\"cut off\"").unwrap();
		assert!(load(&path).items.is_empty());
		assert!(!path.exists());
		let Kept: Vec<_> = std::fs::read_dir(&Dir).unwrap().flatten().map(|E| E.path()).collect();
		assert_eq!(Kept.len(), 1);
		assert!(Kept[0].file_name().unwrap().to_string_lossy().starts_with("bookmarks.json.bozuk-"));
		assert!(std::fs::read_to_string(&Kept[0]).unwrap().contains("cut off"));

		let List = vec![Bookmark::Link { name: "Tools".into(), target: r"C:\Tools".into() }];
		let Store = Bookmarks { items: List.clone(), unreadable: false };
		save(&path, &Store).unwrap();
		assert_eq!(load(&path).items, List);
		assert!(Kept[0].exists());
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 2);

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn writes_what_it_reads_back() {

		let Items = parse_html(r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1498714413" LAST_MODIFIED="1552072263" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks</H3>
    <DL><p>
        <DT><A HREF="file:///D:/Projects/My%20Folder" ADD_DATE="1498714479" ICON="data:image/png;base64,AAAA">My Folder</A>
        <DT><H3>More</H3>
        <DL><p>
            <DT><A HREF="https://example.com/a?b=1&amp;c=2">Web &amp; more</A>
        </DL><p>
    </DL><p>
    <DT><A HREF="file:///C:/Tools">Tools</A>
</DL><p>
"#);
		assert_eq!(parse_html(&to_html(&Items)), Items);
		assert!(to_html(&Items).contains("file:///D:/Projects/My%20Folder"));

	}

	#[test]
	#[cfg(windows)]
	fn an_unreadable_bookmarks_file_is_not_overwritten_on_save() {

		use std::os::windows::fs::OpenOptionsExt;

		let Dir = std::env::temp_dir().join(format!("fw-bookmarks-locked-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("bookmarks.json");

		let Original = Bookmarks {
			items: vec![Bookmark::Link {
				name: "Projects".into(),
				target: r"D:\Projects".into(),
			}],
			unreadable: false,
		};
		save(&path, &Original).unwrap();

		let Lock = std::fs::OpenOptions::new()
			.read(true)
			.write(true)
			.share_mode(0)
			.open(&path)
			.unwrap();
		let mut Loaded = load(&path);
		drop(Lock);

		assert!(Loaded.items.is_empty());
		assert!(path.exists());
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 1);

		Loaded.items.push(Bookmark::Link {
			name: "New".into(),
			target: r"C:\New".into(),
		});
		let Failure = save(&path, &Loaded).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::PermissionDenied);

		let Recovered = load(&path);
		assert_eq!(Recovered.items, Original.items);
		save(&path, &Recovered).unwrap();

		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn queued_edits_apply_to_loaded_bookmarks_in_order() {

		let Loaded = Bookmarks {
			items: vec![Bookmark::Link { name: "Docs".into(), target: r"C:\Docs".into() }],
			unreadable: false,
		};
		let Pending: Vec<PendingEdit> = vec![
			Box::new(|b| b.push(Bookmark::Link { name: "Tools".into(), target: r"C:\Tools".into() })),
			Box::new(|b| {
				if let Some(Bookmark::Link { name, .. }) = b.get_mut(0) {
					*name = "Documents".into();
				}
			}),
		];
		let (Store, ShouldSave) = apply_loaded(Loaded, Pending);
		assert!(ShouldSave);
		assert_eq!(
			Store.items,
			vec![
				Bookmark::Link { name: "Documents".into(), target: r"C:\Docs".into() },
				Bookmark::Link { name: "Tools".into(), target: r"C:\Tools".into() },
			]
		);

	}

	#[test]
	fn apply_loaded_without_pending_edits_does_not_request_save() {

		let Loaded = Bookmarks {
			items: vec![Bookmark::Link { name: "Docs".into(), target: r"C:\Docs".into() }],
			unreadable: false,
		};
		let (Store, ShouldSave) = apply_loaded(Loaded.clone(), Vec::new());
		assert!(!ShouldSave);
		assert_eq!(Store, Loaded);

	}

	#[test]
	fn queued_edits_preserve_unreadable_flag_and_existing_bookmarks() {

		let Unreadable = Bookmarks { items: Vec::new(), unreadable: true };
		let Pending: Vec<PendingEdit> = vec![Box::new(|b| {
			b.push(Bookmark::Link { name: "New".into(), target: r"C:\New".into() });
		})];
		let (Store, ShouldSave) = apply_loaded(Unreadable, Pending);
		assert!(ShouldSave);
		assert!(Store.unreadable);
		let Dir = std::env::temp_dir().join(format!("fw-bookmarks-unreadable-pending-{}", std::process::id()));
		let Failure = save(&Dir.join("bookmarks.json"), &Store).unwrap_err();
		assert_eq!(Failure.kind(), std::io::ErrorKind::PermissionDenied);

		let Disk = Bookmarks {
			items: vec![Bookmark::Link { name: "Existing".into(), target: r"D:\Existing".into() }],
			unreadable: false,
		};
		let Imported = vec![Bookmark::Link { name: "Imported".into(), target: "https://example.com".into() }];
		let ImportEdit: Vec<PendingEdit> = vec![Box::new(move |b| {
			if b.is_empty() {
				*b = Imported;
			} else {
				b.push(Bookmark::Folder { name: "browser".into(), children: Imported });
			}
		})];
		let (Merged, ShouldSave) = apply_loaded(Disk, ImportEdit);
		assert!(ShouldSave);
		assert_eq!(Merged.items.len(), 2);
		assert!(matches!(&Merged.items[1], Bookmark::Folder { name, children } if name == "browser" && children.len() == 1));

	}
}
