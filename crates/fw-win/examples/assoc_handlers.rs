use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{ASSOC_FILTER_NONE, ASSOC_FILTER_RECOMMENDED, IAssocHandler, SHAssocEnumHandlers};
use windows::core::HSTRING;

fn main() -> windows::core::Result<()> {

	let Ext = std::env::args().nth(1).unwrap_or_else(|| ".7z".into());
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		for (Label, Filter) in [("önerilen", ASSOC_FILTER_RECOMMENDED), ("hepsi", ASSOC_FILTER_NONE)] {
			println!("--- {Label}");
			let En = SHAssocEnumHandlers(&HSTRING::from(Ext.as_str()), Filter)?;
			loop {
				let mut H: [Option<IAssocHandler>; 1] = [None];
				let mut N = 0u32;
				if En.Next(&mut H, Some(&mut N)).is_err() || N == 0 {
					break;
				}
				let H = H[0].take().unwrap();
				let Name = H.GetName().map(|P| { let S = P.to_string().unwrap_or_default(); CoTaskMemFree(Some(P.0 as _)); S }).unwrap_or_default();
				let Ui = H.GetUIName().map(|P| { let S = P.to_string().unwrap_or_default(); CoTaskMemFree(Some(P.0 as _)); S }).unwrap_or_default();
				println!("{Ui}  |  {Name}");
			}
		}
	}
	Ok(())

}
