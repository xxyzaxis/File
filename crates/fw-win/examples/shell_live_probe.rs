use fw_core::desktop::cover::bare;
use fw_win::dock::layout::reserved_thickness;
use fw_win::shellhost::appcmd::{self, AppCommand, Shell};
use fw_win::shellhost::mode;
use fw_win::shellhost::watch::{Cause, ModeWatch, SystemLook};
use fw_win::shellhost::workarea;
use serde_json::json;

fn main() {

	let shell = appcmd::shell_now();
	let ShellName = match shell {
		Shell::Explorer => "explorer",
		Shell::Foreign => "foreign",
		Shell::Nobody => "nobody",
	};
	let mut W = ModeWatch::new(&SystemLook);
	let mut Steps = Vec::new();
	for I in 0..5u64 {
		Steps.push(format!("{:?}", W.check(&SystemLook, I * 2_000, Cause::Tick)));
		if I < 4 {
			std::thread::sleep(std::time::Duration::from_millis(2_000));
		}
	}
	let Names = [(8u16, "mute"), (9, "volume down"), (10, "volume up"), (11, "next"), (12, "previous"), (13, "stop"), (14, "play/pause")];
	let Decisions: Vec<_> = Names.iter().map(|(C, N)| json!({ "command": N, "does": format!("{:?}", appcmd::decide(AppCommand::from_code(*C), shell)) })).collect();
	let Work = fw_win::dock::primary_monitor().map(|M| {
		json!({
			"monitor": [M.rect.left, M.rect.top, M.rect.right, M.rect.bottom],
			"work": [M.work.left, M.work.top, M.work.right, M.work.bottom],
			"dpi": M.dpi,
			"bottom_left_out_of_work_area_px": M.rect.bottom - M.work.bottom,
			"band_thickness_at_default_size_px": reserved_thickness(M.scale()),
			"real_setter_permitted": workarea::permitted(shell),
		})
	});
	let State = fw_win::desktop::bare::state_now();
	let Out = json!({
		"shell_now": { "who": ShellName, "mode": mode::detect().name() },
		"watch": { "mode": W.mode().name(), "five_checks_at_2s": Steps },
		"key_decisions": Decisions,
		"work_area": Work,
		"bare": { "state": format!("{State:?}"), "place": format!("{:?}", bare::place_for(State)), "wallpaper_route": format!("{:?}", bare::route_for(State)) },
	});
	println!("{}", serde_json::to_string_pretty(&Out).unwrap());

}
