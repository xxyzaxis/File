use std::cell::RefCell;
use std::path::PathBuf;

use anyhow::Context as _;
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::core::{AgileReference, HSTRING, Interface};
use windows_collections::IIterable;

thread_local! {
	static LAST: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
}

pub struct Prepared {
	items: AgileReference<IIterable<IStorageItem>>,
	count: usize,
}

pub fn prepare(Paths: &[PathBuf]) -> anyhow::Result<Prepared> {

	anyhow::ensure!(!Paths.is_empty(), "nothing to share");
	unsafe {
		let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
	}
	let mut Items: Vec<Option<IStorageItem>> = Vec::with_capacity(Paths.len());
	for P in Paths {
		let H = HSTRING::from(P.as_os_str());
		let Item: IStorageItem = if P.is_dir() {
			StorageFolder::GetFolderFromPathAsync(&H)?.join().with_context(|| format!("folder {}", P.display()))?.cast()?
		} else {
			StorageFile::GetFileFromPathAsync(&H)?.join().with_context(|| format!("file {}", P.display()))?.cast()?
		};
		Items.push(Some(Item));
	}
	let List: IIterable<IStorageItem> = Items.into();
	Ok(Prepared { items: AgileReference::new(&List)?, count: Paths.len() })

}

pub fn show(Hwnd: isize, Items: Prepared, Title: &str) -> anyhow::Result<()> {

	let Title = HSTRING::from(Title);
	let Interop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
	let Window = HWND(Hwnd as *mut _);
	let Manager: DataTransferManager = unsafe { Interop.GetForWindow(Window)? };
	LAST.with(|L| {
		if let Some((M, Token)) = L.borrow_mut().take() {
			let _ = M.RemoveDataRequested(Token);
		}
	});
	let Count = Items.count;
	let List = Items.items;
	let Token = Manager.DataRequested(&TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, Args| {
		let Some(Args) = Args.as_ref() else { return Ok(()) };
		let Data = Args.Request()?.Data()?;
		Data.Properties()?.SetTitle(&Title)?;
		Data.SetStorageItemsReadOnly(&List.resolve()?)?;
		log::info!("share: {Count} item(s) handed to the sheet");
		Ok(())
	}))?;
	LAST.with(|L| *L.borrow_mut() = Some((Manager, Token)));
	unsafe { Interop.ShowShareUIForWindow(Window)? };
	log::info!("share: the sheet was asked for, {Count} item(s)");
	Ok(())

}
