use std::sync::Arc;

use fw_win::tray_wire::notify::{DataTier, Nim, NotifyIconData, NotifyIconRequest, nif};
use fw_win::tray_wire::forward::{Method, Outcome};
use fw_win::tray_wire::rect::{IconRectQuery, RectPacking};
use fw_win::tray_wire::{DW_APPBAR, DW_ICON_RECT, DW_NOTIFY_ICON, Rect, TRAY_CLASS, WireGuid};
use fw_win::trayhost::core::{Core, CoreConfig};
use fw_win::trayhost::fakes::{FakeOwners, FakePixels, FakeRelay, ManualClock};
use fw_win::trayhost::lifecycle::should_mirror_prop;
use fw_win::trayhost::relay::TrayFinder;
use fw_win::trayhost::shared::Shared;
use fw_win::trayhost::traits::Raw;
use fw_win::trayhost::win::{Win32Finder, read_only_facts, taskbar_created_id};
use serde_json::json;

fn data(Hwnd: u32, Uid: u32, Flags: u32) -> NotifyIconData {
	NotifyIconData {
		cb_size: 956,
		hwnd: Hwnd,
		uid: Uid,
		flags: Flags,
		callback_message: 0x8005,
		icon: 0,
		tip: String::new(),
		state: 0,
		state_mask: 0,
		info: String::new(),
		timeout_or_version: 0,
		info_title: String::new(),
		info_flags: 0,
		guid: WireGuid::default(),
		balloon_icon: 0,
		tier: DataTier::Full,
	}
}

fn block(M: Nim, D: NotifyIconData) -> Vec<u8> {
	NotifyIconRequest { message: M, data: D, trailing_len: 0, trailing_word: None }.encode()
}

fn run_fake(Target: Option<isize>, Packing: Option<RectPacking>) -> serde_json::Value {

	let Relay = Arc::new(FakeRelay::new(Target, Outcome::Delivered(1)));
	let Pixels = FakePixels::new();
	Pixels.set(0x77, 32, 32, 200);
	let Owners = FakeOwners::new();
	Owners.add_window(0x10, 4242);
	Owners.set_exe(4242, "demo.exe");
	let (shared, _events) = Shared::new();
	let core = Core::new(Arc::new(shared), CoreConfig { log_only: false, rect_packing: Packing, ..Default::default() }, Box::new(Relay.clone()), Box::new(Pixels), Arc::new(Owners), Box::new(ManualClock::default()));
	let raw = Raw { msg: 0x4A, wparam: 1, lparam: 2 };
	let mut Replies = Vec::new();
	let mut Send = |Name: &str, Dw: usize, Bytes: Vec<u8>| {
		let R = core.on_copydata(Dw, &Bytes, raw);
		Replies.push(json!({ "block": Name, "reply": R }));
	};
	let mut Add = data(0x10, 1, nif::MESSAGE | nif::ICON | nif::TIP);
	Add.icon = 0x77;
	Add.tip = "made-up tip".into();
	Send("NIM_ADD", DW_NOTIFY_ICON, block(Nim::Add, Add.clone()));
	Send("NIM_ADD again", DW_NOTIFY_ICON, block(Nim::Add, Add));
	let mut V = data(0x10, 1, 0);
	V.timeout_or_version = 4;
	Send("NIM_SETVERSION 4", DW_NOTIFY_ICON, block(Nim::SetVersion, V));
	let mut Balloon = data(0x10, 1, nif::INFO);
	Balloon.info = "made-up balloon".into();
	Send("NIM_MODIFY with a balloon", DW_NOTIFY_ICON, block(Nim::Modify, Balloon));
	Send("NIM_MODIFY, unknown icon", DW_NOTIFY_ICON, block(Nim::Modify, data(0x99, 9, nif::TIP)));
	Send("appbar block", DW_APPBAR, vec![0u8; 64]);
	Send("garbage", DW_NOTIFY_ICON, vec![1, 2, 3]);
	let Id = core.shared.snapshot().icons.first().map(|I| I.id);
	if let Some(Id) = Id {
		core.shared.set_icon_rects(&[(Id, Rect { left: 2319, top: 1392, right: 2335, bottom: 1424 })]);
	}
	for M in [1, 2] {
		let Q = IconRectQuery { magic: 0x3475_3423, message: M, cb_size: 40, hwnd: 0x10, uid: 1, guid: WireGuid::default(), trailing_len: 0 };
		Send(if M == 1 { "rect query 1" } else { "rect query 2" }, DW_ICON_RECT, Q.encode());
	}
	Send("NIM_DELETE", DW_NOTIFY_ICON, block(Nim::Delete, data(0x10, 1, 0)));
	let PassedOn = Relay.relayed().iter().filter(|(_, M)| *M == Method::Send).count();
	json!({
		"explorer_present": Target.is_some(),
		"rect_packing": Packing.map(|p| format!("{p:?}")),
		"replies": Replies,
		"relay_calls": PassedOn,
		"icons_left": core.shared.snapshot().icons.len(),
		"counts": core.shared.counters.snapshot().summary(),
	})

}

fn main() {

	let Finder = Win32Finder;
	let Windows: Vec<serde_json::Value> = Finder
		.tray_windows()
		.into_iter()
		.map(|W| {
			let F = read_only_facts(W.hwnd);
			json!({
				"class": W.class,
				"is_expected_class": W.class == TRAY_CLASS,
				"hwnd": format!("{:#x}", W.hwnd),
				"pid": W.pid,
				"program": W.exe,
				"rect": F.rect,
				"ex_style": format!("{:#x}", F.ex_style),
				"visible": F.visible,
				"tray_notify_child_rect": F.child_rect,
				"property_names": F.props,
				"property_names_the_host_would_copy": F.props.iter().filter(|n| should_mirror_prop(n)).collect::<Vec<_>>(),
			})
		})
		.collect();
	let Out = json!({
		"note": "read-only: nothing was created, sent, posted or broadcast",
		"tray_windows": Windows,
		"taskbar_created_id": taskbar_created_id(),
		"fake_run": [run_fake(Some(200), None), run_fake(Some(200), Some(RectPacking::Corners)), run_fake(None, None)],
	});
	println!("{}", serde_json::to_string_pretty(&Out).unwrap_or_default());

}
