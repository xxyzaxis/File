fn main() {
	#[cfg(windows)]
	version_resource("foldwick helper for administrator jobs", "foldwick-elevated.exe");
}

#[cfg(windows)]
fn version_resource(Description: &str, File: &str) {

	let Out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
	let Ver = std::env::var("CARGO_PKG_VERSION").unwrap();
	let N: Vec<u32> = Ver.split(['.', '-', '+']).take(3).map(|P| P.parse().unwrap_or(0)).collect();
	let Commas = format!("{},{},{},0", N.first().unwrap_or(&0), N.get(1).unwrap_or(&0), N.get(2).unwrap_or(&0));
	let Icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../fw-app/assets/foldwick.ico");
	println!("cargo:rerun-if-changed={}", Icon.display());
	let Icon = Icon.display().to_string().replace('\\', "/");
	let Rc = format!(
		"1 ICON \"{Icon}\"\n1 VERSIONINFO\nFILEVERSION {Commas}\nPRODUCTVERSION {Commas}\nFILEOS 0x40004\nFILETYPE {kind}\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Foldwick\"\n      VALUE \"FileDescription\", \"{Description}\"\n      VALUE \"ProductName\", \"foldwick\"\n      VALUE \"FileVersion\", \"{Ver}\"\n      VALUE \"ProductVersion\", \"{Ver}\"\n      VALUE \"OriginalFilename\", \"{File}\"\n      VALUE \"LegalCopyright\", \"MIT License\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x0409, 0x04B0\n  END\nEND\n",
		kind = if File.ends_with(".dll") { "0x2" } else { "0x1" },
	);
	let Path = Out.join("version.rc");
	std::fs::write(&Path, Rc).expect("write version.rc");
	embed_resource::compile_for(&Path, ["foldwick-elevated"], embed_resource::NONE).manifest_optional().expect("embed the version resource");

}
