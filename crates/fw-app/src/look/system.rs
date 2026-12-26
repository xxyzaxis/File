use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::*;
use fw_win::look::hook::{HookHandle, LookEvent};
use fw_win::look::keys::LookAction;
use fw_win::look::target::TargetKind;

use super::{LookManager, ShowOpts, ToggleAction};
use crate::look::config::LookSettings;

const IPC_PREFIX: &str = "\u{1}look:";

pub fn parse_look_args(Args: &[&str]) -> Option<(PathBuf, ShowOpts)> {

	if Args.first().copied() != Some("--look") {
		return None;
	}
	let path = Args.get(1)?.trim().trim_matches('"');
	if path.is_empty() {
		return None;
	}
	Some((PathBuf::from(path), parse_opts(Args.get(2).copied().unwrap_or(""))))

}

fn parse_opts(S: &str) -> ShowOpts {

	let mut O = ShowOpts::default();
	for W in S.split(',').map(|W| W.trim().to_ascii_lowercase()) {
		match W.as_str() {
			"top" | "topmost" => O.topmost = true,
			"pin" => O.pin = true,
			_ => {}
		}
	}
	O

}

pub fn ipc_message(path: &Path, O: ShowOpts) -> String {

	let Opts = [(O.topmost, "top"), (O.pin, "pin")].iter().filter(|(On, _)| *On).map(|(_, N)| *N).collect::<Vec<_>>().join(",");
	format!("{IPC_PREFIX}{Opts}|{}", path.display())

}

pub fn parse_ipc(Msg: &str) -> Option<(PathBuf, ShowOpts)> {

	let Rest = Msg.strip_prefix(IPC_PREFIX)?;
	let (Opts, path) = Rest.split_once('|')?;
	Some((PathBuf::from(path), parse_opts(Opts)))

}

pub struct LookFilter {
	allow_mode: bool,
	allow: Vec<String>,
	block: Vec<String>,
}

fn ext_list(S: &str) -> Vec<String> {
	S.split([';', ',', ' ']).map(|E| E.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|E| !E.is_empty()).collect()
}

impl LookFilter {
	pub fn new(AllowMode: bool, Allowlist: &str, Blocklist: &str) -> LookFilter {
		LookFilter { allow_mode: AllowMode, allow: ext_list(Allowlist), block: ext_list(Blocklist) }
	}

	pub fn from_settings(S: &LookSettings) -> LookFilter {
		LookFilter::new(S.look_ext_allow_mode, &S.look_ext_allowlist, &S.look_ext_blocklist)
	}

	pub fn allows(&self, Name: &str) -> bool {

		let Ext = Path::new(Name).extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
		if self.allow_mode { self.allow.contains(&Ext) } else { !self.block.contains(&Ext) }

	}
}

pub fn show_filtered(path: PathBuf, Opts: ShowOpts, Cx: &mut App) {

	if !allowed(&path, Cx) {
		return;
	}
	LookManager::show(path, Opts, Cx);

}

pub(super) fn allowed(path: &Path, Cx: &App) -> bool {

	let Name = path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	LookFilter::from_settings(Cx.global::<LookSettings>()).allows(&Name)

}

pub fn follow(path: PathBuf, Cx: &mut App) {
	if allowed(&path, Cx) { LookManager::switch(path, Cx) } else { LookManager::close(Cx) }
}

#[derive(Default)]
pub struct LookSystem {
	hook: Option<HookHandle>,
	source: Option<(TargetKind, isize)>,
	watching: bool,
}

impl Global for LookSystem {}

struct HookMsg {
	ev: LookEvent,
	path: Option<PathBuf>,
}

pub fn quicklook_running() -> bool {
	fw_win::look::win::process_running("QuickLook.exe")
}

pub fn sync(Cx: &mut App) {

	let Want = Cx.global::<LookSettings>().look_system_wide;
	let Force = Cx.global::<LookSettings>().look_ignore_quicklook;
	let Running = Cx.try_global::<LookSystem>().is_some_and(|S| S.hook.is_some());
	if Want && !Running {
		if quicklook_running() && !Force {
			log::info!("look: QuickLook çalışıyor, sistem geneli kısayol başlatılmadı");
			return;
		}
		start(Cx);
	} else if !Want && Running {
		if let Some(H) = Cx.default_global::<LookSystem>().hook.take() {
			H.stop();
		}
	}

}

fn start(Cx: &mut App) {

	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<HookMsg>();
	let Hook = fw_win::look::hook::start(move |Ev| {
		if Ev.target == TargetKind::None {
			return;
		}
		fw_win::shell::ensure_com();
		let path = match Ev.action {
			LookAction::Toggle | LookAction::SelectionMoved => fw_win::look::target::selected_path(Ev.target, Ev.hwnd),
			_ => None,
		};
		let _ = Tx.unbounded_send(HookMsg { ev: Ev, path });
	});
	Cx.default_global::<LookSystem>().hook = Some(Hook);
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while let Some(M) = Rx.next().await {
			Cx.update(|Cx| handle(M, Cx));
		}
	})
	.detach();

}

pub fn opens_on_enter(Target: TargetKind) -> bool {
	!matches!(Target, TargetKind::Explorer | TargetKind::Desktop)
}

fn handle(M: HookMsg, Cx: &mut App) {

	let Visible = LookManager::is_visible(Cx);
	match M.ev.action {
		LookAction::Toggle => match LookManager::toggle_action_for(Cx) {
			ToggleAction::Close => LookManager::close(Cx),
			ToggleAction::Open | ToggleAction::Raise => {
				if let Some(P) = M.path {
					Cx.default_global::<LookSystem>().source = Some((M.ev.target, M.ev.hwnd));
					show_filtered(P, ShowOpts::default(), Cx);
					watch_selection(Cx);
				}
			}
		},
		LookAction::SelectionMoved if Visible => {
			if let Some(P) = M.path {
				follow(P, Cx);
			}
		}
		LookAction::RunAndClose if Visible => {
			if opens_on_enter(M.ev.target) {
				LookManager::run_and_close(Cx)
			} else {
				LookManager::close(Cx)
			}
		}
		LookAction::Close if Visible => LookManager::close(Cx),
		LookAction::Reload if Visible => LookManager::reload(Cx),
		LookAction::Fullscreen if Visible => LookManager::fullscreen(Cx),
		_ => {}
	}

}

pub fn app_source(Cx: &mut App) {
	Cx.default_global::<LookSystem>().source = None;
}

pub fn from_app(Cx: &mut App) -> bool {
	Cx.default_global::<LookSystem>().source.is_none()
}

fn watch_selection(Cx: &mut App) {

	if std::mem::replace(&mut Cx.default_global::<LookSystem>().watching, true) {
		return;
	}
	Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(Duration::from_millis(300)).await;
			let Src = Cx.update(|Cx| LookManager::is_visible(Cx).then(|| Cx.default_global::<LookSystem>().source).flatten());
			let Some((Kind, Hwnd)) = Src else { break };
			let path = Cx
				.background_spawn(async move {
					fw_win::shell::ensure_com();
					fw_win::look::target::selected_path(Kind, Hwnd)
				})
				.await;
			if let Some(P) = path {
				Cx.update(|Cx| follow(P, Cx));
			}
		}
		Cx.update(|Cx| Cx.default_global::<LookSystem>().watching = false);
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{LookFilter, parse_look_args};
	use crate::look::ShowOpts;

	#[test]
	fn look_cli_args() {

		assert_eq!(parse_look_args(&["--look", r"C:\a b\x.mp4", "top,pin"]), Some((PathBuf::from(r"C:\a b\x.mp4"), ShowOpts { topmost: true, pin: true })));
		assert_eq!(parse_look_args(&["--look", r"C:\x.png"]), Some((PathBuf::from(r"C:\x.png"), ShowOpts::default())));
		assert_eq!(parse_look_args(&[r"C:\x"]), None);
		assert_eq!(parse_look_args(&["--look"]), None);

	}

	#[test]
	fn enter_in_explorer_only_closes() {

		use fw_win::look::target::TargetKind;
		assert!(!super::opens_on_enter(TargetKind::Explorer));
		assert!(!super::opens_on_enter(TargetKind::Desktop));
		assert!(super::opens_on_enter(TargetKind::None));

	}

	#[test]
	fn ext_filter() {

		let S = LookFilter::new(false, "", ".insv");
		assert!(!S.allows("a.INSV"));
		assert!(S.allows("a.mp4"));
		let A = LookFilter::new(true, ".mp4;.png", "");
		assert!(A.allows("x.png") && !A.allows("x.txt"));

	}

	#[test]
	fn ipc_message_round_trip() {

		let M = super::ipc_message(&PathBuf::from(r"C:\a\b.jpg"), ShowOpts { topmost: true, pin: false });
		assert_eq!(super::parse_ipc(&M), Some((PathBuf::from(r"C:\a\b.jpg"), ShowOpts { topmost: true, pin: false })));
		assert_eq!(super::parse_ipc(r"C:\klasör"), None);

	}
}
