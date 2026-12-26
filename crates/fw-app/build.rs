fn build_info() {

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
	let Now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_secs());
	let Secs = if std::env::var_os("FOLDWICK_STAMP_BUILD").is_some() {
		Now()
	} else {
		Git(&["log", "-1", "--format=%ct"]).and_then(|S| S.parse().ok()).unwrap_or_else(Now)
	};
	println!("cargo:rustc-env=FOLDWICK_COMMIT={Hash}{}", if Dirty { "+" } else { "" });
	println!("cargo:rustc-env=FOLDWICK_BUILT={Secs}");
	println!("cargo:rerun-if-env-changed=FOLDWICK_STAMP_BUILD");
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

fn debug_stack() {
	if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") && std::env::var("OPT_LEVEL").as_deref() == Ok("0") {
		println!("cargo:rustc-link-arg-bin=foldwick=/STACK:8388608");
	}
}

fn delay_load() {

	if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
		return;
	}
	const LIBRARIES: &[&str] = &[
		"oleaut32", "ws2_32", "netapi32", "version", "combase", "shell32", "ole32", "icuuc", "comctl32", "shlwapi", "userenv", "uiautomationcore", "bcrypt",
		"gdiplus", "gdi32", "api-ms-win-core-winrt-error-l1-1-0", "winmm", "api-ms-win-core-winrt-l1-1-0", "imm32", "api-ms-win-shcore-scaling-l1-1-1",
		"dwmapi", "dcomp", "dxgi", "d3d11", "dwrite", "pdh", "iphlpapi", "dxva2", "psapi", "wlanapi", "mpr", "powrprof", "d3dcompiler_47", "propsys",
		"oleacc", "mfplat", "setupapi", "cfgmgr32", "mf", "mfreadwrite", "wininet", "crypt32", "wintrust", "winhttp", "rstrtmgr", "secur32",
	];
	println!("cargo:rustc-link-arg-bin=foldwick=delayimp.lib");
	for Dll in LIBRARIES {
		println!("cargo:rustc-link-arg-bin=foldwick=/DELAYLOAD:{Dll}.dll");
	}

}

fn main() {

	build_info();
	delay_load();
	debug_stack();
	println!("cargo:rerun-if-changed=foldwick.rc");
	println!("cargo:rerun-if-changed=directlook.rc");
	println!("cargo:rerun-if-changed=assets/foldwick.ico");
	println!("cargo:rerun-if-changed=assets/directlook.ico");
	#[cfg(windows)]
	{
		let Out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
		let Dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
		let Ver = std::env::var("CARGO_PKG_VERSION").unwrap();
		let Nums: Vec<u32> = Ver.split(['.', '-', '+']).take(3).map(|P| P.parse().unwrap_or(0)).collect();
		let Commas = format!("{},{},{},0", Nums.first().unwrap_or(&0), Nums.get(1).unwrap_or(&0), Nums.get(2).unwrap_or(&0));
		let OutAssets = Out.join("assets");
		let _ = std::fs::create_dir_all(&OutAssets);
		let _ = std::fs::copy(Dir.join("assets/foldwick.ico"), OutAssets.join("foldwick.ico"));
		let _ = std::fs::copy(Dir.join("assets/directlook.ico"), OutAssets.join("directlook.ico"));
		for (Rc, Bin) in [("foldwick.rc", "foldwick")] {
			let Text = std::fs::read_to_string(Dir.join(Rc)).expect("read .rc")
				.replace("0,1,0,0", &Commas)
				.replace("\"0.1.0\"", &format!("\"{Ver}\""));
			let Copy = Out.join(Rc);
			std::fs::write(&Copy, Text).expect("write .rc");
			embed_resource::compile_for(&Copy, [Bin], embed_resource::NONE).manifest_optional().expect("embed resources");
		}
	}

}
