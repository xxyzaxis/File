fn main() -> anyhow::Result<()> {

	let mut Args = std::env::args().skip(1);
	let Out = std::path::PathBuf::from(Args.next().expect("out.zip"));
	let Password = Args.next().expect("password");
	let Sources: Vec<std::path::PathBuf> = Args.map(std::path::PathBuf::from).collect();
	let Opts = fw_archive::CompressOptions { password: Some(Password), ..Default::default() };
	fw_archive::compress_with(&Sources, &Out, fw_archive::Format::Zip, 5, &Opts, &mut |_| {}, &|| false)?;
	println!("made {}", Out.display());
	Ok(())

}
