fn main() -> anyhow::Result<()> {

	let Path = std::env::args().nth(1).expect("dosya");
	let Sink = fw_player::wasapi_sink()?;
	println!("aygıt: {} Hz, {} kanal", Sink.sample_rate(), Sink.channels());
	let mut P = fw_player::Player::new(fw_player::open(std::path::Path::new(&Path))?, Sink);
	P.play();
	for _ in 0..6 {
		std::thread::sleep(std::time::Duration::from_millis(250));
		println!("{:?}", P.state());
	}
	Ok(())

}
