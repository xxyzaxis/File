use std::sync::Arc;

use fw_win::dock::tray_order::{Dest, StableId, TrayOrder};
use fw_win::dock::tray_strip as ts;
use fw_win::tray_wire::forward::Outcome;
use fw_win::tray_wire::notify::{DataTier, Nim, NotifyIconData, NotifyIconRequest, nif};
use fw_win::tray_wire::{DW_NOTIFY_ICON, WireGuid};
use fw_win::trayhost::core::{Core, CoreConfig};
use fw_win::trayhost::fakes::{FakeOwners, FakePixels, FakeRelay, ManualClock};
use fw_win::trayhost::own_icons::{self, OwnButtons, Owner, SystemIcon};
use fw_win::trayhost::shared::Shared;
use fw_win::trayhost::traits::Raw;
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

fn block(M: Nim, d: NotifyIconData) -> Vec<u8> {
	NotifyIconRequest { message: M, data: d, trailing_len: 0, trailing_word: None }.encode()
}

fn adoption() -> Vec<serde_json::Value> {

	let raw = Raw { msg: 0x4A, wparam: 1, lparam: 2 };
	let Cases: [(&str, Outcome, u32, bool); 6] = [
		("full modify, Explorer accepted", Outcome::Delivered(1), nif::MESSAGE | nif::ICON | nif::TIP, true),
		("full modify, Explorer refused", Outcome::Delivered(0), nif::MESSAGE | nif::ICON | nif::TIP, true),
		("full modify, Explorer silent", Outcome::TimedOut, nif::MESSAGE | nif::ICON | nif::TIP, true),
		("tip only", Outcome::Delivered(1), nif::TIP, true),
		("picture without a callback", Outcome::Delivered(1), nif::ICON | nif::TIP, true),
		("full modify, owner window not a window", Outcome::Delivered(1), nif::MESSAGE | nif::ICON | nif::TIP, false),
	];
	Cases
		.into_iter()
		.map(|(Name, Explorer, Flags, OwnerWindow)| {
			let Relay = Arc::new(FakeRelay::new(Some(200), Explorer));
			let Pixels = FakePixels::new();
			Pixels.set(0x77, 16, 16, 9);
			let Owners = FakeOwners::new();
			if OwnerWindow {
				Owners.add_window(0x10, 4242);
				Owners.set_exe(4242, "demo.exe");
			}
			let (shared, _events) = Shared::new();
			let core = Core::new(Arc::new(shared), CoreConfig::default(), Box::new(Relay), Box::new(Pixels), Arc::new(Owners), Box::new(ManualClock::default()));
			let mut d = data(0x10, 5, Flags);
			d.icon = 0x77;
			d.tip = "made-up".into();
			let Reply = core.on_copydata(DW_NOTIFY_ICON, &block(Nim::Modify, d), raw);
			json!({ "case": Name, "reply": Reply, "icons_in_the_model": core.shared.snapshot().icons.len(), "counts": core.shared.counters.snapshot().summary() })
		})
		.collect()

}

fn duplicates() -> serde_json::Value {

	let Win = "C:\\Windows";
	let Owners: [(&str, Owner); 5] = [
		("explorer.exe in Windows", Owner::Path("C:\\Windows\\explorer.exe")),
		("a driver's control panel", Owner::Path("C:\\Program Files\\Vendor\\Audio\\panel.exe")),
		("explorer.exe elsewhere", Owner::Path("D:\\Tools\\explorer.exe")),
		("only the name explorer.exe known", Owner::Name("explorer.exe")),
		("nothing known", Owner::Unknown),
	];
	let Guids: [(&str, Option<WireGuid>); 4] = [
		("volume GUID", Some(own_icons::system_guid(SystemIcon::Volume))),
		("network GUID", Some(own_icons::system_guid(SystemIcon::Network))),
		("power GUID", Some(own_icons::system_guid(SystemIcon::Power))),
		("no GUID", None),
	];
	let Dock = OwnButtons { volume: true, network: true, power: false };
	let NoVolume = OwnButtons { volume: false, network: true, power: false };
	let mut Rows = Vec::new();
	for (Oname, Owner) in Owners {
		for (Gname, Guid) in Guids {
			Rows.push(json!({
				"owner": Oname,
				"identity": Gname,
				"left_out_with_the_docks_buttons": own_icons::duplicate_of(Owner, Guid.as_ref(), Win, Dock).map(|i| format!("{i:?}")),
				"left_out_without_a_volume_button": own_icons::duplicate_of(Owner, Guid.as_ref(), Win, NoVolume).map(|i| format!("{i:?}")),
			}));
		}
	}
	json!(Rows)

}

fn guid_icon(N: u8) -> StableId {
	StableId::from_guid(&format!("{{fa4e0000-0000-4000-8000-0000000000{N:02x}}}")).expect("a valid guid")
}

fn names(Ids: &[usize], Present: &[StableId]) -> Vec<String> {
	Ids.iter().map(|&I| Present[I].as_str().to_string()).collect()
}

fn placement() -> serde_json::Value {

	let Present = vec![StableId::from_program("C:\\Apps\\Mail.exe", 1), guid_icon(2), StableId::from_program("C:\\Apps\\Cloud.exe", 3)];
	let mut Order = TrayOrder::new();
	let Fresh = Order.arrange(&Present);
	Order.reorder(&Present, 2, Dest::Strip, 0);
	Order.reorder(&Present, 0, Dest::Strip, 1);
	let Placed = Order.arrange(&Present);
	let Text = Order.to_json();
	let Later = vec![guid_icon(2), StableId::from_program("C:\\Apps\\New.exe", 9), StableId::from_program("C:\\Apps\\Mail.exe", 1), StableId::from_program("C:\\Apps\\Cloud.exe", 3)];
	let Again = TrayOrder::parse(&Text).expect("the file reads back").arrange(&Later);
	let Old = r#"{"version":1,"order":["guid:{fa4e0000-0000-4000-8000-000000000001}","guid:{fa4e0000-0000-4000-8000-000000000002}"],"hidden":["guid:{fa4e0000-0000-4000-8000-000000000002}"]}"#;
	let OldPresent = vec![guid_icon(1), guid_icon(2), guid_icon(3)];
	let Migrated = TrayOrder::parse(Old).expect("an old file reads").arrange(&OldPresent);
	json!({
		"empty_list": { "strip": names(&Fresh.strip(), &Present), "panel": names(&Fresh.hidden_list(), &Present) },
		"after_two_drags": { "strip": names(&Placed.strip(), &Present), "panel": names(&Placed.hidden_list(), &Present) },
		"next_run": { "strip": names(&Again.strip(), &Later), "panel": names(&Again.hidden_list(), &Later) },
		"file_before_shown_existed": { "strip": names(&Migrated.strip(), &OldPresent), "panel": names(&Migrated.hidden_list(), &OldPresent) },
		"file": Text,
	})

}

fn panel() -> serde_json::Value {

	let Screens = [("1366 x 768 laptop, 100 %", 1366.0, 728.0), ("1920 x 1080, 125 %", 1536.0, 854.0), ("2560 x 1440, 100 %", 2560.0, 1392.0)];
	let mut Rows = Vec::new();
	for (Name, W, H) in Screens {
		let Lim = ts::OvfLimits::for_work(W, H);
		for N in [1usize, 9, 30, 256] {
			let G = ts::ovf_grid(N, Lim);
			let (Pw, Ph) = ts::ovf_size_in(N, Lim);
			Rows.push(json!({ "screen": Name, "icons": N, "columns": G.cols, "rows": G.rows, "all_shown": G.shown == N, "panel_px": [Pw, Ph], "limit_px": [Lim.max_w, Lim.max_h] }));
		}
	}
	let Tr = ts::ovf_empty("Gizli simge yok", "Gizlemek için simgeleri buraya sürükleyin");
	let En = ts::ovf_empty("No hidden icons", "Drag icons here to hide them");
	json!({
		"grids": Rows,
		"empty_turkish": { "title": Tr.title, "hint": Tr.hint, "panel_px": [Tr.size.0, Tr.size.1] },
		"empty_english": { "title": En.title, "hint": En.hint, "panel_px": [En.size.0, En.size.1] },
	})

}

fn main() {

	let Out = json!({
		"note": "nothing of Windows was touched: made-up blocks over the host's fakes, and pure rules",
		"adoption": adoption(),
		"duplicates": duplicates(),
		"placement": placement(),
		"panel": panel(),
	});
	println!("{}", serde_json::to_string_pretty(&Out).unwrap_or_default());

}
