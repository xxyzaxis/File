#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {

	fw_app::main();
	fw_app::end_after_pdf(0);

}
