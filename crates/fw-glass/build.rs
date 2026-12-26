use std::path::{Path, PathBuf};

const SHADERS: [(&str, &str, &str, u32); 5] = [
	("vs_main.dxbc", "VSMain", "vs_5_0", 0),
	("ps_crop.dxbc", "PSCrop", "ps_5_0", 0),
	("ps_down.dxbc", "PSDown", "ps_5_0", 0),
	("ps_glass.dxbc", "PSGlass", "ps_5_0", 0),
	("ps_glass_strict.dxbc", "PSGlass", "ps_5_0", D3DCOMPILE_IEEE_STRICTNESS),
];
const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;
const D3DCOMPILE_IEEE_STRICTNESS: u32 = 1 << 13;

fn main() {

	println!("cargo:rerun-if-changed=build.rs");
	println!("cargo:rerun-if-changed=src/glass.hlsl");
	let Out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
	let Src = std::fs::read("src/glass.hlsl").expect("src/glass.hlsl");
	for (File, Entry, Target, Flags) in SHADERS {
		let Bytes = match compile(&Src, Entry, Target, D3DCOMPILE_OPTIMIZATION_LEVEL3 | Flags) {
			Ok(B) => B,
			Err(Why) => {
				for Line in format!("the shader {Entry} ({Target}) was not compiled at build time, the program will compile it at start: {Why}").lines() {
					println!("cargo:warning={Line}");
				}
				Vec::new()
			}
		};
		write(&Out.join(File), &Bytes);
	}

}

fn write(path: &Path, Bytes: &[u8]) {

	if std::fs::read(path).is_ok_and(|Old| Old == Bytes) {
		return;
	}
	std::fs::write(path, Bytes).unwrap_or_else(|E| panic!("cannot write {}: {E}", path.display()));

}

#[cfg(not(windows))]
fn compile(_: &[u8], _: &str, _: &str, _: u32) -> Result<Vec<u8>, String> {
	Err("not a Windows host".into())
}

#[cfg(windows)]
fn compile(Src: &[u8], Entry: &str, Target: &str, Flags: u32) -> Result<Vec<u8>, String> {

	use std::ffi::c_void;

	#[repr(C)]
	struct Blob {
		vtbl: *const BlobVtbl,
	}
	#[repr(C)]
	struct BlobVtbl {
		query_interface: usize,
		add_ref: usize,
		release: unsafe extern "system" fn(*mut Blob) -> u32,
		buffer_pointer: unsafe extern "system" fn(*mut Blob) -> *mut c_void,
		buffer_size: unsafe extern "system" fn(*mut Blob) -> usize,
	}
	type D3DCompile = unsafe extern "system" fn(
		*const c_void,
		usize,
		*const u8,
		*const c_void,
		*const c_void,
		*const u8,
		*const u8,
		u32,
		u32,
		*mut *mut Blob,
		*mut *mut Blob,
	) -> i32;

	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn LoadLibraryExW(Name: *const u16, File: *mut c_void, Flags: u32) -> *mut c_void;
		fn GetProcAddress(Module: *mut c_void, Name: *const u8) -> *mut c_void;
	}

	unsafe fn text(B: *mut Blob) -> Vec<u8> {

		if B.is_null() {
			return Vec::new();
		}
		unsafe {
			let V = &*(*B).vtbl;
			let Bytes = std::slice::from_raw_parts((V.buffer_pointer)(B) as *const u8, (V.buffer_size)(B)).to_vec();
			(V.release)(B);
			Bytes
		}

	}

	unsafe {
		let Dll: Vec<u16> = "d3dcompiler_47.dll".encode_utf16().chain([0]).collect();
		let Module = LoadLibraryExW(Dll.as_ptr(), std::ptr::null_mut(), 0x0000_0800u32);
		if Module.is_null() {
			return Err("d3dcompiler_47.dll cannot be loaded".into());
		}
		let F = GetProcAddress(Module, c"D3DCompile".as_ptr() as *const u8);
		if F.is_null() {
			return Err("D3DCompile is not in d3dcompiler_47.dll".into());
		}
		let D3dCompile: D3DCompile = std::mem::transmute(F);
		let (Name, EntryZ, TargetZ) = (b"glass.hlsl\0".as_slice(), format!("{Entry}\0"), format!("{Target}\0"));
		let (mut Code, mut Errors): (*mut Blob, *mut Blob) = (std::ptr::null_mut(), std::ptr::null_mut());
		let Hr = D3dCompile(
			Src.as_ptr() as *const c_void,
			Src.len(),
			Name.as_ptr(),
			std::ptr::null(),
			std::ptr::null(),
			EntryZ.as_ptr(),
			TargetZ.as_ptr(),
			Flags,
			0,
			&mut Code,
			&mut Errors,
		);
		let Message = String::from_utf8_lossy(&text(Errors)).into_owned();
		if Hr < 0 {
			return Err(format!("D3DCompile failed ({Hr:#x}): {Message}"));
		}
		let Bytes = text(Code);
		if Bytes.is_empty() {
			return Err("D3DCompile returned no bytecode".into());
		}
		Ok(Bytes)
	}

}
