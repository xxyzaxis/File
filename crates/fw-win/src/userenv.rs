use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

type Vars = HashMap<String, (String, String)>;

pub fn follow() {

	let Some(Start) = fresh() else { return };
	let Last = Mutex::new(Start);
	let Watch = crate::desktop::regnotify::watch_hive_keys(
		&[(HKEY_CURRENT_USER, "Environment"), (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")],
		false,
		Arc::new(move |_| {
			std::thread::sleep(std::time::Duration::from_millis(300));
			let Some(Now) = fresh() else { return };
			let mut Last = Last.lock().unwrap_or_else(|E| E.into_inner());
			for (Name, Value) in changes(&Last, &Now) {
				match Value {
					Some(V) => unsafe { std::env::set_var(Name, V) },
					None => unsafe { std::env::remove_var(Name) },
				}
			}
			*Last = Now;
		}),
	);
	std::mem::forget(Watch);

}

fn changes(Old: &Vars, New: &Vars) -> Vec<(String, Option<String>)> {

	let mut Out: Vec<_> = New.iter().filter(|(K, (_, V))| Old.get(*K).is_none_or(|(_, Was)| Was != V)).map(|(_, (N, V))| (N.clone(), Some(V.clone()))).collect();
	Out.extend(Old.iter().filter(|(K, _)| !New.contains_key(*K)).map(|(_, (N, _))| (N.clone(), None)));
	Out

}

fn fresh() -> Option<Vars> {
	unsafe {
		let mut Token = HANDLE::default();
		OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut Token).ok()?;
		let mut Block = std::ptr::null_mut();
		let Made = CreateEnvironmentBlock(&mut Block, Some(Token), false);
		let _ = CloseHandle(Token);
		Made.ok()?;
		let Vars = parse(Block as *const u16);
		let _ = DestroyEnvironmentBlock(Block);
		Some(Vars)
	}
}

unsafe fn parse(mut P: *const u16) -> Vars {

	let mut Vars = Vars::new();
	unsafe {
		while *P != 0 {
			let mut Len = 0;
			while *P.add(Len) != 0 {
				Len += 1;
			}
			let Entry = String::from_utf16_lossy(std::slice::from_raw_parts(P, Len));
			if let Some((Name, Value)) = Entry.split_once('=').filter(|(N, _)| !N.is_empty()) {
				Vars.insert(Name.to_uppercase(), (Name.to_string(), Value.to_string()));
			}
			P = P.add(Len + 1);
		}
	}
	Vars

}

#[cfg(test)]
mod tests {
	use super::*;

	fn vars(List: &str) -> Vars {

		let Block: Vec<u16> = List.split(';').map(|S| format!("{S}\0")).collect::<String>().encode_utf16().chain([0]).collect();
		unsafe { parse(Block.as_ptr()) }

	}

	#[test]
	fn only_what_changed_in_the_registry_is_applied() {

		let Old = vars("Path=a;XXVER=1;GONE=x;Same=s");
		let New = vars("PATH=a;XXVER=2;Same=s;NEW=n");
		let mut Got = changes(&Old, &New);
		Got.sort();
		assert_eq!(Got, [("GONE".to_string(), None), ("NEW".to_string(), Some("n".to_string())), ("XXVER".to_string(), Some("2".to_string()))]);

	}

	#[test]
	fn cmd_drive_entries_are_skipped_and_values_keep_their_equals_signs() {

		let V = vars("=C:=C:\\x;A=b=c");
		assert_eq!(V.len(), 1);
		assert_eq!(V["A"], ("A".to_string(), "b=c".to_string()));

	}

	#[test]
	fn the_users_environment_can_be_read() {
		assert!(fresh().is_some_and(|v| v.contains_key("PATH")));
	}
}
