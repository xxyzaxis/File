fn main() {
	#[cfg(windows)]
	resources();
}

#[cfg(windows)]
fn resources() {

	let Out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
	let Ver = std::env::var("CARGO_PKG_VERSION").unwrap();
	let N: Vec<u32> = Ver.split(['.', '-', '+']).take(3).map(|P| P.parse().unwrap_or(0)).collect();
	let Commas = format!("{},{},{},0", N.first().unwrap_or(&0), N.get(1).unwrap_or(&0), N.get(2).unwrap_or(&0));
	let Icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../fw-app/assets/foldwick.ico");
	println!("cargo:rerun-if-changed={}", Icon.display());
	let Icon = Icon.display().to_string().replace('\\', "/");
	let Rc = format!(
		"1 ICON \"{Icon}\"\n1 VERSIONINFO\nFILEVERSION {Commas}\nPRODUCTVERSION {Commas}\nFILEOS 0x40004\nFILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Foldwick\"\n      VALUE \"FileDescription\", \"foldwick launcher\"\n      VALUE \"ProductName\", \"foldwick\"\n      VALUE \"FileVersion\", \"{Ver}\"\n      VALUE \"ProductVersion\", \"{Ver}\"\n      VALUE \"OriginalFilename\", \"foldwick-launcher.exe\"\n      VALUE \"LegalCopyright\", \"MIT License\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x0409, 0x04B0\n  END\nEND\n"
	);
	let Path = Out.join("launcher.rc");
	std::fs::write(&Path, Rc).expect("write launcher.rc");
	embed_resource::compile_for(&Path, ["foldwick-launcher", "foldwick-open"], embed_resource::NONE)
		.manifest_optional()
		.expect("embed the launcher's resources");
	let DlIcon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../fw-app/assets/directlook.ico");
	println!("cargo:rerun-if-changed={}", DlIcon.display());
	let DlIcon = DlIcon.display().to_string().replace('\\', "/");
	let Dl = format!(
		"1 ICON \"{DlIcon}\"\n1 VERSIONINFO\nFILEVERSION {Commas}\nPRODUCTVERSION {Commas}\nFILEOS 0x40004\nFILETYPE 0x1\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Foldwick\"\n      VALUE \"FileDescription\", \"DirectLook\"\n      VALUE \"ProductName\", \"foldwick\"\n      VALUE \"FileVersion\", \"{Ver}\"\n      VALUE \"ProductVersion\", \"{Ver}\"\n      VALUE \"OriginalFilename\", \"directlook.exe\"\n      VALUE \"LegalCopyright\", \"MIT License\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x0409, 0x04B0\n  END\nEND\n"
	);
	let DlPath = Out.join("directlook.rc");
	std::fs::write(&DlPath, Dl).expect("write directlook.rc");
	embed_resource::compile_for(&DlPath, ["directlook"], embed_resource::NONE).manifest_optional().expect("embed DirectLook's resources");

}
