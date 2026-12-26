fn main() {

	#[cfg(windows)]
	version_resource("foldwick Open and Save dialogs", "foldwick_dialog.dll");
	let Git = |Args: &[&str]| {
		std::process::Command::new("git")
			.arg("--no-optional-locks")
			.args(Args)
			.output()
			.ok()
			.filter(|O| O.status.success())
			.map(|O| String::from_utf8_lossy(&O.stdout).trim().to_string())
	};
	let Hash = Git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
	let Dirty = Git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|S| !S.is_empty());
	println!("cargo:rustc-env=FOLDWICK_COMMIT={Hash}{}", if Dirty { "+" } else { "" });
	if let Some(Dir) = Git(&["rev-parse", "--git-dir"]) {
		println!("cargo:rerun-if-changed={Dir}/HEAD");
	}
	if let Some(Common) = Git(&["rev-parse", "--git-common-dir"]) {
		let Branch = Git(&["symbolic-ref", "-q", "HEAD"]);
		for F in std::iter::once("packed-refs".to_string()).chain(Branch) {
			let Path = format!("{Common}/{F}");
			if std::path::Path::new(&Path).exists() {
				println!("cargo:rerun-if-changed={Path}");
			}
		}
	}

}

#[cfg(windows)]
fn version_resource(Description: &str, File: &str) {

	let Out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
	let Ver = std::env::var("CARGO_PKG_VERSION").unwrap();
	let N: Vec<u32> = Ver.split(['.', '-', '+']).take(3).map(|P| P.parse().unwrap_or(0)).collect();
	let Commas = format!("{},{},{},0", N.first().unwrap_or(&0), N.get(1).unwrap_or(&0), N.get(2).unwrap_or(&0));
	let Rc = format!(
		"1 VERSIONINFO\nFILEVERSION {Commas}\nPRODUCTVERSION {Commas}\nFILEOS 0x40004\nFILETYPE {kind}\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904B0\"\n    BEGIN\n      VALUE \"CompanyName\", \"Foldwick\"\n      VALUE \"FileDescription\", \"{Description}\"\n      VALUE \"ProductName\", \"foldwick\"\n      VALUE \"FileVersion\", \"{Ver}\"\n      VALUE \"ProductVersion\", \"{Ver}\"\n      VALUE \"OriginalFilename\", \"{File}\"\n      VALUE \"LegalCopyright\", \"MIT License\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x0409, 0x04B0\n  END\nEND\n",
		kind = if File.ends_with(".dll") { "0x2" } else { "0x1" },
	);
	let Path = Out.join("version.rc");
	std::fs::write(&Path, Rc).expect("write version.rc");
	embed_resource::compile_for_cdylib(&Path, embed_resource::NONE).manifest_optional().expect("embed the version resource");

}
