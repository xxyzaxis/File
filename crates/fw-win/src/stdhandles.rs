pub fn drop_null_std_handles() {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType};
	use windows::Win32::System::Console::{GetConsoleCP, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};

	unsafe {
		if GetConsoleCP() != 0 {
			return;
		}
		for Which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
			if GetStdHandle(Which).is_ok_and(|H| GetFileType(H) == FILE_TYPE_CHAR) {
				let _ = SetStdHandle(Which, HANDLE::default());
			}
		}
	}

}
