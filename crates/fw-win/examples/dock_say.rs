fn main() {

	let Line = std::env::args().nth(1).unwrap_or_else(|| "ping".into());
	let Taken = fw_win::single_instance::send_to("foldwick-dock", &Line);
	println!("{Line}: {}", if Taken { "taken" } else { "no dock answered" });

}
