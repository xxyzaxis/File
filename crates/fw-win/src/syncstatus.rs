use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use fw_core::syncstate::{SyncMark, SyncState, SyncStatus, icon_reference};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Variant::{VARENUM, VT_BLOB, VT_LPWSTR, VT_UI1, VT_UI4, VT_VECTOR};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::{
	IPersistSerializedPropStorage, IPropertyStore, PCUSERIALIZEDPROPSTORAGE, PSCreateMemoryPropertyStore, PSGetPropertyKeyFromName,
};
use windows::Win32::UI::Shell::{IShellFolder, IShellItem2, SHBindToObject, SHCreateItemWithParent, SHParseDisplayName};
use windows::core::{Interface, PCWSTR, PWSTR, w};

use crate::overlays::Pidl;
use crate::wide::wide;

type Job = Box<dyn FnOnce() + Send>;

const LONGEST: Duration = Duration::from_secs(30);

fn worker() -> &'static Mutex<mpsc::Sender<Job>> {

	static WORKER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
	WORKER.get_or_init(|| {
		let (Tx, Rx) = mpsc::channel::<Job>();
		let _ = std::thread::Builder::new().name("syncstatus".into()).spawn(move || {
			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			for Job in Rx {
				Job();
			}
		});
		Mutex::new(Tx)
	})

}

struct Keys {
	ui_status: PROPERTYKEY,
	state: PROPERTYKEY,
	custom: PROPERTYKEY,
	labels: PROPERTYKEY,
	icons: PROPERTYKEY,
}

fn keys() -> Option<&'static Keys> {

	static KEYS: OnceLock<Option<Keys>> = OnceLock::new();
	let Key = |Name: PCWSTR| {
		let mut K = PROPERTYKEY::default();
		unsafe { PSGetPropertyKeyFromName(Name, &mut K) }.ok().map(|_| K)
	};
	KEYS.get_or_init(|| {
		Some(Keys {
			ui_status: Key(w!("System.StorageProviderUIStatus"))?,
			state: Key(w!("System.StorageProviderState"))?,
			custom: Key(w!("System.StorageProviderCustomStates"))?,
			labels: Key(w!("System.ItemCustomState.Values"))?,
			icons: Key(w!("System.ItemCustomState.IconReferences"))?,
		})
	})
	.as_ref()

}

fn unpack(V: &PROPVARIANT) -> Option<IPropertyStore> {
	unsafe {
		let Inner = &V.Anonymous.Anonymous;
		let (Data, Len) = if Inner.vt == VT_BLOB {
			(Inner.Anonymous.blob.pBlobData, Inner.Anonymous.blob.cbSize)
		} else if Inner.vt == VARENUM(VT_VECTOR.0 | VT_UI1.0) {
			(Inner.Anonymous.caub.pElems, Inner.Anonymous.caub.cElems)
		} else {
			return None;
		};
		if Data.is_null() || Len == 0 {
			return None;
		}
		let mut Raw = std::ptr::null_mut();
		PSCreateMemoryPropertyStore(&IPropertyStore::IID, &mut Raw).ok()?;
		let Store = (!Raw.is_null()).then(|| IPropertyStore::from_raw(Raw))?;
		Store.cast::<IPersistSerializedPropStorage>().ok()?.SetPropertyStorage(PCUSERIALIZEDPROPSTORAGE(Data as isize), Len).ok()?;
		Some(Store)
	}
}

fn number(V: &PROPVARIANT) -> Option<u32> {
	unsafe {
		let Inner = &V.Anonymous.Anonymous;
		(Inner.vt == VT_UI4).then(|| Inner.Anonymous.ulVal)
	}
}

fn strings(V: &PROPVARIANT) -> Vec<String> {
	unsafe {
		let Inner = &V.Anonymous.Anonymous;
		if Inner.vt != VARENUM(VT_VECTOR.0 | VT_LPWSTR.0) || Inner.Anonymous.calpwstr.pElems.is_null() {
			return Vec::new();
		}
		let List: &[PWSTR] = std::slice::from_raw_parts(Inner.Anonymous.calpwstr.pElems, Inner.Anonymous.calpwstr.cElems as usize);
		List.iter().map(|S| if S.is_null() { String::new() } else { S.to_string().unwrap_or_default() }).collect()
	}
}

fn status_of(Item: &IShellItem2, K: &Keys) -> Option<SyncStatus> {
	unsafe {
		let Ui = unpack(&Item.GetProperty(&K.ui_status).ok()?)?;
		let State = Ui.GetValue(&K.state).ok().as_ref().and_then(number).and_then(SyncState::from_windows);
		let mut Marks = Vec::new();
		if let Some(Custom) = Ui.GetValue(&K.custom).ok().as_ref().and_then(unpack) {
			let Labels = Custom.GetValue(&K.labels).map(|V| strings(&V)).unwrap_or_default();
			let Icons = Custom.GetValue(&K.icons).map(|V| strings(&V)).unwrap_or_default();
			Marks = Labels
				.into_iter()
				.enumerate()
				.map(|(I, Label)| SyncMark { label: Label, icon: Icons.get(I).and_then(|R| icon_reference(&crate::localized::expand_env(R))) })
				.collect();
		}
		Some(SyncStatus { state: State, marks: Marks })
	}
}

fn folder_of(Dir: &Path) -> Option<IShellFolder> {

	let W = wide(Dir);
	let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
	unsafe {
		SHParseDisplayName(PCWSTR(W.as_ptr()), None, &mut pidl, 0, None).ok()?;
		let pidl = Pidl(pidl);
		SHBindToObject(None, pidl.0, None).ok()
	}

}

pub fn read(Dir: &Path, Names: Vec<String>, Cancel: Arc<AtomicBool>) -> Vec<(String, SyncStatus)> {

	let Dir = Dir.to_path_buf();
	let Stop = Cancel.clone();
	let (Tx, Rx) = mpsc::sync_channel(1);
	let Job = move || {
		let mut Out = Vec::new();
		if let (Some(K), Some(Folder)) = (keys(), folder_of(&Dir)) {
			for Name in Names {
				if Cancel.load(Ordering::Relaxed) {
					break;
				}
				let mut W = wide(&Name);
				let mut Child: *mut ITEMIDLIST = std::ptr::null_mut();
				if unsafe { Folder.ParseDisplayName(HWND::default(), None, PWSTR(W.as_mut_ptr()), None, &mut Child, std::ptr::null_mut()) }.is_err() {
					continue;
				}
				let Child = Pidl(Child);
				let Ok(Item) = (unsafe { SHCreateItemWithParent::<_, IShellItem2>(None, &Folder, Child.0) }) else { continue };
				if let Some(S) = status_of(&Item, K) {
					Out.push((Name, S));
				}
			}
		}
		let _ = Tx.send(Out);
	};
	if worker().lock().send(Box::new(Job)).is_err() {
		return Vec::new();
	}
	let Asked = Instant::now();
	loop {
		match Rx.recv_timeout(Duration::from_millis(200)) {
			Ok(Out) => return Out,
			Err(mpsc::RecvTimeoutError::Timeout) if !Stop.load(Ordering::Relaxed) && Asked.elapsed() < LONGEST => {}
			Err(_) => return Vec::new(),
		}
	}

}
