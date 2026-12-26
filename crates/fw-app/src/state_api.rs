use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::App;
use fw_core::history::Location;

static ON: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn apply(On: bool, Cx: &mut App) {

	ON.store(On, Ordering::Relaxed);
	if !On || STARTED.swap(true, Ordering::Relaxed) {
		return;
	}
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<std::sync::mpsc::Sender<String>>();
	let Served = fw_win::statepipe::serve(move || {
		if !ON.load(Ordering::Relaxed) {
			return "{\"version\":1,\"enabled\":false}".to_string();
		}
		let (Back, Answer) = std::sync::mpsc::channel();
		if Tx.unbounded_send(Back).is_err() {
			return "{\"version\":1,\"error\":\"foldwick is closing\"}".to_string();
		}
		Answer.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| "{\"version\":1,\"error\":\"foldwick did not answer\"}".to_string())
	});
	if !Served {
		log::warn!("state API: the pipe could not be started");
		STARTED.store(false, Ordering::Relaxed);
		return;
	}
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while let Some(Back) = Rx.next().await {
			let Text = Cx.update(|Cx| json(Cx));
			let _ = Back.send(Text);
		}
	})
	.detach();

}

fn kind_of(L: &Location) -> &'static str {
	match L {
		Location::Home => "home",
		Location::Path(_) => "folder",
		Location::RecycleBin => "recycle_bin",
		Location::Search { .. } => "search",
		Location::Settings => "settings",
		Location::Tag(_) => "tag",
		Location::Library { .. } => "library",
		Location::Shell { .. } => "shell",
		#[allow(unreachable_patterns)]
		_ => "other",
	}
}

fn selection_snapshot(Paths: &[PathBuf], SelectedCount: usize, Limit: usize) -> (Vec<String>, bool, bool) {

	let Truncated = Paths.len() > Limit;
	let Unavailable = Paths.len() < SelectedCount || Paths.iter().any(|P| !P.is_absolute() || P.to_str().is_none());
	let Selection = Paths.iter().take(Limit).map(|P| P.to_string_lossy().into_owned()).collect();
	(Selection, Truncated, Unavailable)

}

pub fn json(Cx: &mut App) -> String {

	use serde_json::{Value, json};
	let ActiveWindow = Cx.active_window();
	let mut Windows: Vec<Value> = Vec::new();
	for (Handle, Ws) in crate::workspace::open_workspaces(Cx) {
		let Some(Ws) = Ws.upgrade() else { continue };
		let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).unwrap_or(0);
		let W = Ws.read(Cx);
		if W.is_picker() {
			continue;
		}
		let Pane = |V: &gpui::Entity<crate::folder_view::FolderView>, Cx: &App| {
			let V = V.read(Cx);
			let Loc = V.location();
			let Path = Loc.path().map(|P| P.to_string_lossy().into_owned());
			let Paths = V.marked_paths();
			let (Selection, Truncated, Unavailable) = selection_snapshot(&Paths, V.selected.len(), 10_000usize);
			(Path, kind_of(Loc), Selection, Truncated, Unavailable)
		};
		let Tabs: Vec<Value> = W
			.tab_panes()
			.into_iter()
			.map(|(Active, Other)| {
				let (Path, Kind, Selection, Truncated, Unavailable) = Pane(&Active, Cx);
				let mut T = json!({
					"path": Path,
					"kind": Kind,
					"selection": Selection,
					"selection_truncated": Truncated,
					"selection_unavailable": Unavailable,
				});
				T["cursor"] = json!(Active.read(Cx).cursor_path().map(|P| P.to_string_lossy().into_owned()));
				if let Some(O) = Other {
					let (Op, IsOk, Os, Ot, Ou) = Pane(&O, Cx);
					T["other_path"] = json!(Op);
					T["other_kind"] = json!(IsOk);
					T["other_selection"] = json!(Os);
					T["other_selection_truncated"] = json!(Ot);
					T["other_selection_unavailable"] = json!(Ou);
				}
				T
			})
			.collect();
		Windows.push(json!({
			"hwnd": (Hwnd as usize).to_string(),
			"pid": std::process::id(),
			"active": ActiveWindow == Some(Handle),
			"active_tab": W.active_tab_index(),
			"tabs": Tabs,
		}));
	}
	json!({ "version": 1, "windows": Windows }).to_string()

}

pub fn cli_main() -> i32 {
	match fw_win::statepipe::ask(Duration::from_secs(2)) {
		Some(Text) => {
			write_out(&Text);
			0
		}
		None => {
			write_out("{\"version\":1,\"error\":\"foldwick is not running, or Settings > Advanced > 'Let scripts read the open folders' is off\"}");
			1
		}
	}
}

#[cfg(windows)]
pub(crate) fn write_out(Text: &str) {

	use std::io::Write;
	unsafe extern "system" {
		fn GetStdHandle(Which: u32) -> isize;
		fn AttachConsole(Pid: u32) -> i32;
	}
	const STD_OUTPUT: u32 = -11i32 as u32;
	const PARENT: u32 = u32::MAX;
	let Redirected = unsafe { GetStdHandle(STD_OUTPUT) };
	if Redirected != 0 && Redirected != -1 {
		let mut Out = std::io::stdout();
		let _ = writeln!(Out, "{Text}");
		let _ = Out.flush();
		return;
	}
	if unsafe { AttachConsole(PARENT) } != 0
		&& let Ok(mut Con) = std::fs::OpenOptions::new().write(true).open("CONOUT$")
	{
		let _ = writeln!(Con, "{Text}");
	}

}

#[cfg(not(windows))]
pub(crate) fn write_out(Text: &str) {

	use std::io::Write;
	let mut Out = std::io::stdout();
	let _ = writeln!(Out, "{Text}");
	let _ = Out.flush();

}

#[cfg(test)]
mod tests {
	use super::selection_snapshot;
	use std::path::PathBuf;

	#[test]
	fn selection_snapshot_reports_truncation_and_unavailable_items() {

		let Abs = |S: &str| {
			#[cfg(windows)]
			{
				PathBuf::from(format!(r"C:\work\{S}"))
			}
			#[cfg(not(windows))]
			{
				PathBuf::from(format!("/work/{S}"))
			}
		};
		let Two = vec![Abs("a.txt"), Abs("b.txt")];
		let (Sel, Trunc, Unavail) = selection_snapshot(&Two, 2, 10);
		assert_eq!(Sel.len(), 2);
		assert!(!Trunc);
		assert!(!Unavail);

		let (Sel, Trunc, Unavail) = selection_snapshot(&Two, 2, 1);
		assert_eq!(Sel.len(), 1);
		assert!(Trunc);
		assert!(!Unavail);

		let (_, Trunc, Unavail) = selection_snapshot(&Two, 3, 10);
		assert!(!Trunc);
		assert!(Unavail, "missing resolved path for one marked item");

		let Rel = vec![PathBuf::from("relative.txt")];
		let (_, _, Unavail) = selection_snapshot(&Rel, 1, 10);
		assert!(Unavail, "non-absolute path counts as unavailable");

	}
}
