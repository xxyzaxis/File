use super::{Accounts, CloudError, MANAGER, Manager, REQUEST, RcClient, Request, current};
use crate::prompt::{self, Button, Choice, Kind};
use crate::{status_center, t};
use anyhow::{Result, bail, ensure};
use gpui::{App, AppContext, Window};
use fw_core::hyperdrive::CloudPath;
use fw_win::{drives, fileops::Tracker};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
	Disable,
	Idle,
	Quit,
	Restart,
	SignOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
	Opening,
	Mounted,
	Checking,
	Waiting(u64),
	Force(u64),
}

struct Drive {
	name: String,
	letter: char,
	read_only: bool,
	phase: Phase,
	uncertain: bool,
}

pub(super) struct Drives {
	pub(super) probed: bool,
	pub(super) available: bool,
	items: Vec<Drive>,
	after: Option<End>,
}

impl Default for Drives {
	fn default() -> Self { Self::new() }
}

impl Drives {
	pub(super) const fn new() -> Self {
		Self { probed: false, available: false, items: Vec::new(), after: None }
	}

	pub(super) fn active(&self) -> bool { !self.items.is_empty() }

	fn reserved(&self) -> u32 {
		self.items.iter().filter_map(|D| drives::letter_bit(D.letter)).fold(0, |M, B| M | B)
	}

	fn can_mount(&self) -> bool {
		self.available && self.after.is_none() && !self.items.iter().any(|D| D.phase == Phase::Opening)
	}
}

pub(super) fn probe(Cx: &mut App) {

	let Generation = {
		let mut State = MANAGER.lock();
		if State.drives.probed || !matches!(State.accounts, Accounts::Ready(_)) { return; }
		State.drives.probed = true;
		State.generation
	};
	Cx.spawn(async move |Cx| {
		let Available = Cx.background_spawn(async { drives::winfsp_installed() }).await;
		{
			let mut State = MANAGER.lock();
			if State.generation != Generation { return; }
			State.drives.available = Available;
		}
		Cx.update(|Cx| Cx.refresh_windows());
	}).detach();

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Control {
	generation: u64,
	pub letter: Option<char>,
	phase: Option<Phase>,
}

fn action(State: &Manager, Name: &str) -> Option<Control> {

	if !State.enabled || State.changing { return None; }
	let Generation = State.generation;
	if let Some(D) = State.drives.items.iter().find(|D| D.name == Name) {
		return Some(Control { generation: Generation, letter: Some(D.letter), phase: Some(D.phase) });
	}
	if !State.drives.can_mount() || State.configuring { return None; }
	State.authorize(Generation, &CloudPath::root(Name)?).ok()?;
	Some(Control { generation: Generation, letter: None, phase: None })

}

pub(crate) fn control(Name: &str) -> Option<Control> {
	action(&MANAGER.lock(), Name)
}

pub(crate) fn extra_rows(accounts: &Accounts) -> Vec<String> {
	MANAGER.lock().drives.items.iter()
		.filter(|D| !matches!(accounts, Accounts::Ready(names) if names.contains(&D.name)))
		.map(|D| D.name.clone()).collect()
}

fn title() -> &'static str { t!("hyperdrive sürücüsü") }
fn mount_label() -> &'static str { t!("Sürücü olarak bağla") }
fn unmount_label() -> &'static str { t!("Sürücüyü ayır") }
fn force_label() -> &'static str { t!("Yine de ayır") }
fn unavailable() -> &'static str { t!("hyperdrive sürücüsü bağlanamadı. WinFsp kurulumunu ve sürücü harfini kontrol edin.") }
fn failure() -> &'static str { t!("hyperdrive sürücüsü ayrılamadı. Açık dosyaları kapatıp yeniden deneyin.") }

impl Control {
	pub fn busy(self) -> bool {
		matches!(self.phase, Some(Phase::Opening | Phase::Checking | Phase::Force(_)))
	}

	pub fn label(self, Name: &str) -> String {

		let Label = match self.phase {
			None => mount_label(),
			Some(Phase::Opening) => t!("Bağlanıyor…"),
			Some(Phase::Waiting(_)) => force_label(),
			Some(Phase::Checking | Phase::Force(_)) => t!("Bağlantı kesiliyor…"),
			Some(Phase::Mounted) => unmount_label(),
		};
		match self.letter {
			Some(Letter) => format!("{Label} · {Name} ({Letter}:)"),
			None => format!("{Label} · {Name}"),
		}

	}

	pub fn click(self, Name: &str, window: &mut Window, Cx: &mut App) {

		if control(Name) != Some(self) { return; }
		let Generation = self.generation;
		let Name = Name.to_owned();
		match self.phase {
			None => choose(Generation, Name, window, Cx),
			Some(Phase::Mounted) => drain(Generation, &Name, Cx),
			Some(Phase::Waiting(N)) => {
				let Text = t!("{n} dosya henüz yüklenmedi. Şimdi ayırırsanız bu değişiklikler kaybolabilir.");
				let Warning = format!("{}\n{}", self.label(&Name), Text.replace("{n}", &N.to_string()));
				prompt::show(title(), Some(Warning), None, vec![
					Button::new(t!("Bekle"), Kind::Primary, |_, _, _| Ok(())),
					Button::new(force_label(), Kind::Danger, move |_, _, Cx| {
						let mut state = MANAGER.lock();
						if action(&state, &Name) == Some(self)
							&& let Some(d) = state.drives.items.iter_mut().find(|d| d.name == Name) {
							d.phase = Phase::Force(N);
						}
						drop(state);
						Cx.refresh_windows();
						Ok(())
					}),
				], window, Cx);
			}
			_ => {}
		}

	}
}

fn selected(Input: &str, Free: &[char]) -> Option<char> {

	let Input = Input.trim();
	let mut Chars = Input.strip_suffix(':').unwrap_or(Input).chars();
	let Letter = Chars.next()?.to_ascii_uppercase();
	(Chars.next().is_none() && Free.contains(&Letter)).then_some(Letter)

}

fn suggested(Preferred: Option<char>, Free: &[char]) -> Option<char> {
	Preferred.filter(|c| Free.contains(c)).or_else(|| Free.first().copied())
}

fn choose(Generation: u64, Name: String, window: &mut Window, Cx: &mut App) {

	let Owner = window.window_handle();
	let Reserved = MANAGER.lock().drives.reserved();
	Cx.spawn(async move |Cx| {
		let Free = Cx.background_spawn(async move { drives::free_mount_letters(Reserved) }).await;
		let _ = Owner.update(Cx, |_, window, Cx| {
			if current(Generation).is_err() || prompt::active_id(Cx).is_some() { return; }
			let Saved = Cx.global::<crate::settings::Settings>().hyperdrive_letters.get(&Name).copied();
			let Some(Preferred) = suggested(Saved, &Free) else {
				return prompt::notice(title(), t!("Boş sürücü harfi yok.").into(), window, Cx);
			};
			let Access = Rc::new(Cell::new(0));
			let choice = Choice {
				label: t!("İzin").into(), options: vec![t!("Okuma ve yazma").into(), t!("Salt okunur").into()],
				selected: Access.clone(),
			};
			let Letters = Free.iter().map(char::to_string).collect::<Vec<_>>().join(" ");
			let Message = format!("{Name}\n{} · {Letters}", t!("Boş sürücü harfleri"));
			prompt::show_with(mount_label(), Some(Message), Some((Preferred.to_string(), t!("Sürücü harfi").into())), vec![choice], vec![
				Button::new(t!("Bağla"), Kind::Primary, move |input, _, Cx| {
					let letter = selected(&input.unwrap_or_default(), &Free)
						.ok_or_else(|| t!("Listeden boş bir sürücü harfi girin.").to_string())?;
					start(Generation, Name.clone(), letter, Access.get() == 1, Cx)
				}),
				Button::cancel(),
			], window, Cx);
		});
	}).detach();

}

fn start(Generation: u64, Name: String, Letter: char, ReadOnly: bool, Cx: &mut App) -> Result<(), String> {

	{
		let mut State = MANAGER.lock();
		if action(&State, &Name) != Some(Control { generation: Generation, letter: None, phase: None })
			|| State.drives.items.iter().any(|D| D.letter == Letter) {
			return Err(unavailable().into());
		}
		State.drives.items.push(Drive { name: Name.clone(), letter: Letter, read_only: ReadOnly, phase: Phase::Opening, uncertain: false });
	}
	let Account = Name.clone();
	let Id = status_center::start_with_id(Cx, format!("{} · {Name} ({Letter}:)", mount_label()), move |Tracker| {
		mount(Generation, &Account, Letter, ReadOnly, &Tracker)
	}, Some(Box::new(move |IsOk, Cx| {
		{
			let mut State = MANAGER.lock();
			if State.generation != Generation { return; }
			State.drives.items.retain(|D| D.letter != Letter || IsOk || D.uncertain);
			if let Some(D) = State.drives.items.iter_mut().find(|D| D.letter == Letter) {
				D.phase = Phase::Mounted;
			}
		}
		if IsOk {
			crate::settings::update(Cx, |S| { S.hyperdrive_letters.insert(Name, Letter); });
			reconcile(Generation, Cx);
		}
		changed(Generation, Cx);
	})));
	if Id == 0 {
		MANAGER.lock().drives.items.retain(|D| D.letter != Letter);
		return Err(unavailable().into());
	}
	status_center::mark_cloud(Cx, Id);
	Cx.refresh_windows();
	Ok(())

}

fn call(Client: &RcClient, Request: Request<'_>) -> Result<Value, CloudError> {
	call_within(Client, Request, REQUEST)
}

fn call_within(Client: &RcClient, Request: Request<'_>, Timeout: Duration) -> Result<Value, CloudError> {

	current(Client.generation)?;
	let Bytes = Client.post(Request, Timeout)?;
	current(Client.generation)?;
	let Reply: Value = serde_json::from_slice(&Bytes).map_err(|_| CloudError::InvalidReply)?;
	if !Reply.is_object() || Reply.get("error").is_some() { return Err(CloudError::InvalidReply); }
	Ok(Reply)

}

fn listed(Reply: &Value, Letter: char) -> Option<bool> {

	let Points = Reply.get("mountPoints")?;
	if Points.is_null() { return Some(false); }
	for Entry in Points.as_array()? {
		let Point = Entry.as_str().or_else(|| Entry.get("MountPoint").or_else(|| Entry.get("mountPoint"))?.as_str())?;
		if Point.eq_ignore_ascii_case(&format!("{Letter}:")) { return Some(true); }
	}
	Some(false)

}

fn mount(Generation: u64, Name: &str, Letter: char, ReadOnly: bool, Tracker: &Tracker) -> Result<bool> {

	let Failed = || anyhow::anyhow!(unavailable());
	ensure!(super::program().is_some() && drives::winfsp_installed(), "{}", unavailable());
	ensure!(fw_win::helper::watch_session(), "{}", unavailable());
	let Client = super::connect().map_err(|_| Failed())?;
	ensure!(Client.generation == Generation && Client.list_remotes(None).is_ok_and(|V| V.iter().any(|n| n == Name)), "{}", unavailable());
	let Attempt = {
		let State = MANAGER.lock();
		State.authorize(Generation, &CloudPath::root(Name).ok_or_else(Failed)?).map_err(|_| Failed())?;
		State.attempt.clone().ok_or_else(Failed)?
	};
	if !ReadOnly && Attempt.cache_lock.get().is_none() {
		let Lock = std::fs::File::options().write(true).create(true).truncate(false)
			.open(super::data_dir().ok_or_else(Failed)?.join("mount.lock")).map_err(|_| Failed())?;
		Lock.try_lock().map_err(|_| anyhow::anyhow!(t!("Başka bir hyperdrive oturumu yazma önbelleğini kullanıyor.")))?;
		let _ = Attempt.cache_lock.set(Lock);
	}
	ensure!(drives::free_mount_letters(0).contains(&Letter), "{}", unavailable());
	if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
	let result = call(&Client, Request::Mount(Name, Letter, ReadOnly));
	if result.as_ref().is_ok_and(|V| V["mountPoint"] == format!("{Letter}:")) { return Ok(true); }
	if matches!(result, Err(CloudError::Denied | CloudError::Missing | CloudError::Unsupported)) {
		return Err(Failed());
	}
	match call(&Client, Request::Mounts).ok().and_then(|V| listed(&V, Letter)) {
		Some(true) => Ok(true),
		Some(false) if matches!(result, Err(CloudError::InvalidReply)) => Err(Failed()),
		_ => {
			let mut State = MANAGER.lock();
			if State.generation == Generation && let Some(D) = State.drives.items.iter_mut().find(|D| D.letter == Letter) {
				D.uncertain = true;
			}
			bail!("{}", t!("hyperdrive sürücüsünün durumu doğrulanamadı. Ayırmayı yeniden deneyin."))
		}
	}

}

fn pending(Stats: &Value, Queue: &Value, ReadOnly: bool) -> Option<u64> {

	if ReadOnly && Stats.get("diskCache").is_none() && Queue.get("queue").is_none() { return Some(0); }
	let Queued = match Queue.get("queue")? {
		Value::Null => 0,
		Value::Array(Items) => Items.len() as u64,
		_ => return None,
	};
	if ReadOnly && Stats.get("diskCache").is_none() { return Some(Queued); }
	let Cache = &Stats["diskCache"];
	let Total = Cache["uploadsQueued"].as_u64()?.checked_add(Cache["uploadsInProgress"].as_u64()?)?;
	Some(Total.max(Queued).max(Cache["erroredFiles"].as_u64()?))

}

fn uploads(Client: &RcClient, Name: &str, ReadOnly: bool, Deadline: Instant) -> Option<u64> {

	let Stats = call_within(Client, Request::VfsStats(Name), super::remaining(Deadline).ok()?).ok()?;
	let Queue = call_within(Client, Request::VfsQueue(Name), super::remaining(Deadline).ok()?).ok()?;
	pending(&Stats, &Queue, ReadOnly)

}

fn may_unmount(Phase: &mut Phase, Count: u64, Quiet: bool) -> bool {

	let Force = *Phase == Phase::Force(Count);
	*Phase = if Count == 0 || Force { Phase::Checking } else { Phase::Waiting(Count) };
	Force || Count == 0 && Quiet

}

fn drain(Generation: u64, Name: &str, Cx: &mut App) {

	let (Letter, ReadOnly, Uncertain) = {
		let mut State = MANAGER.lock();
		if State.generation != Generation { return; }
		let Some(D) = State.drives.items.iter_mut().find(|D| D.name == Name && D.phase == Phase::Mounted) else { return };
		D.phase = Phase::Checking;
		(D.letter, D.read_only, D.uncertain)
	};
	let Account = Name.to_owned();
	let Id = status_center::start_with_id(Cx, format!("{} · {Name} ({Letter}:)", unmount_label()), move |Tracker| {
		unmount(Generation, &Account, Letter, ReadOnly, Uncertain, &Tracker)
	}, Some(Box::new(move |IsOk, Cx| {
		{
			let mut State = MANAGER.lock();
			if State.generation != Generation { return; }
			if IsOk {
				State.drives.items.retain(|D| D.letter != Letter);
			} else {
				State.drives.after = None;
				if let Some(D) = State.drives.items.iter_mut().find(|D| D.letter == Letter) {
					D.phase = Phase::Mounted;
				}
			}
		}
		if IsOk && !Uncertain { crate::workspace::release_drive(Letter, Cx); }
		changed(Generation, Cx);
	})));
	if Id == 0 {
		let mut State = MANAGER.lock();
		State.drives.after = None;
		if let Some(D) = State.drives.items.iter_mut().find(|D| D.letter == Letter) { D.phase = Phase::Mounted; }
		return;
	}
	status_center::mark_cloud(Cx, Id);
	Cx.refresh_windows();

}

fn unmount(Generation: u64, Name: &str, Letter: char, ReadOnly: bool, Uncertain: bool, Tracker: &Tracker) -> Result<bool> {

	let Failed = || anyhow::anyhow!(failure());
	let Attempt = MANAGER.lock().attempt.clone().ok_or_else(Failed)?;
	let Client = Attempt.ready.get().and_then(|R| R.as_ref().ok()).ok_or_else(Failed)?;
	ensure!(Client.generation == Generation, "{}", failure());
	if !Attempt.alive() {
		let _ = super::connect();
		return Err(Failed());
	}
	if Uncertain {
		match call(Client, Request::Mounts).ok().and_then(|V| listed(&V, Letter)) {
			Some(true) => {}
			Some(false) => return Ok(true),
			None => return Err(Failed()),
		}
	}
	let mut Peak = 0;
	let mut Quiet = false;
	loop {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let Count = uploads(Client, Name, ReadOnly, Instant::now() + REQUEST).ok_or_else(Failed)?;
		let Proceed = {
			let mut State = MANAGER.lock();
			ensure!(State.generation == Generation, "{}", failure());
			let D = State.drives.items.iter_mut().find(|D| D.letter == Letter && D.name == Name).ok_or_else(Failed)?;
			may_unmount(&mut D.phase, Count, ReadOnly || Quiet)
		};
		if Proceed { break; }
		Quiet = Count == 0;
		if Count > 0 {
			let Left = Count.min(u32::MAX as u64) as u32;
			Peak = Peak.max(Left);
			(Tracker.on_progress)(Peak, Peak - Left, Some(format!("{} · {Count}", t!("Yüklenmeyi bekleyen hyperdrive dosyaları"))));
		}
		std::thread::sleep(Duration::from_millis(750));
	}
	if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
	if call(Client, Request::Unmount(Letter)).is_err() {
		match call(Client, Request::Mounts).ok().and_then(|V| listed(&V, Letter)) {
			Some(false) => {}
			Present => {
				let mut State = MANAGER.lock();
				if State.generation == Generation && let Some(D) = State.drives.items.iter_mut().find(|D| D.letter == Letter) {
					D.uncertain = Present.is_none();
				}
				return Err(Failed());
			}
		}
	}
	Ok(true)

}

pub(super) fn reconcile(Generation: u64, Cx: &mut App) {

	let Removed = {
		let State = MANAGER.lock();
		if State.generation != Generation { return; }
		let Accounts::Ready(Names) = &State.accounts else { return };
		State.drives.items.iter().filter(|D| !Names.contains(&D.name)).map(|D| D.name.clone()).collect::<Vec<_>>()
	};
	for Name in Removed { drain(Generation, &Name, Cx); }

}

pub(crate) fn defer(End: End, Cx: &mut App) -> bool {

	let (Generation, Names) = {
		let mut State = MANAGER.lock();
		if !State.drives.active() { return false; }
		if State.drives.after.is_none() || End == End::Quit {
			State.drives.after = Some(End);
		}
		(State.generation, State.drives.items.iter().map(|D| D.name.clone()).collect::<Vec<_>>())
	};
	for Name in Names { drain(Generation, &Name, Cx); }
	true

}

fn changed(Generation: u64, Cx: &mut App) {

	crate::workspace::refresh_places_everywhere(Cx);
	Cx.refresh_windows();
	let (Active, End) = {
		let mut State = MANAGER.lock();
		if State.generation != Generation { return; }
		if State.drives.active() { (true, State.drives.after) } else { (false, State.drives.after.take()) }
	};
	if !Active || End.is_none() { fw_win::helper::clear_session_reason(); }
	let Some(End) = End else { return };
	if Active {
		defer(End, Cx);
		return;
	}
	match End {
		End::Disable => crate::settings::update(Cx, |S| S.hyperdrive_enabled = false),
		End::Idle if !crate::workspace::any_main_window(Cx) => crate::quit_when_idle(Cx),
		End::Quit => crate::background::quit_all(Cx),
		End::Restart => crate::restart(Cx),
		End::SignOut | End::Idle => {}
	}

}

fn session_check(Ending: bool) -> Option<String> {

	let (Attempt, Drives) = {
		let State = MANAGER.lock();
		if !State.drives.active() { return None; }
		let Drives = State.drives.items.iter().map(|D| (D.name.clone(), D.letter, D.read_only, D.phase)).collect::<Vec<_>>();
		(State.attempt.clone()?, Drives)
	};
	if !Attempt.alive() { return None; }
	let Client = Attempt.ready.get()?.as_ref().ok()?;
	let Deadline = Instant::now() + Duration::from_secs(2);
	let mut Total = 0u64;
	let mut Unknown = false;
	for (Name, Letter, ReadOnly, Phase) in Drives {
		if Ending {
			if Phase != Phase::Opening && let Ok(Left) = super::remaining(Deadline) {
				let _ = call_within(Client, Request::Unmount(Letter), Left);
			}
		} else if !ReadOnly {
			match uploads(Client, &Name, false, Deadline) {
				Some(N) => Total = Total.saturating_add(N),
				None => Unknown = true,
			}
		}
	}
	if Total > 0 {
		Some(t!("hyperdrive {n} dosya yüklüyor").replace("{n}", &Total.to_string()))
	} else if Unknown {
		Some(t!("hyperdrive bekleyen yüklemeleri doğrulayamadı.").into())
	} else {
		None
	}

}

pub(crate) fn guard_sign_out(Cx: &mut App) {

	use futures::StreamExt;
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded();
	fw_win::helper::set_session_check(move |Ending| {
		let Reason = session_check(Ending)?;
		let _ = Tx.unbounded_send(());
		Some(Reason)
	});
	Cx.spawn(async move |Cx| {
		while Rx.next().await.is_some() {
			Cx.update(|Cx| {
				if !defer(End::SignOut, Cx) { fw_win::helper::clear_session_reason(); }
			});
		}
	}).detach();

}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn only_usable_installed_enabled_accounts_offer_mount_with_winfsp() {

		let mut State = Manager::default();
		for Enabled in [false, true] {
			for Installed in [false, true] {
				for Available in [false, true] {
					State.enabled = Enabled;
					State.drives.available = Available;
					State.accounts = if Installed {
						Accounts::Ready(vec!["Work".to_string(), "C".to_string()].into())
					} else { Accounts::Hidden };
					assert_eq!(action(&State, "Work").is_some(), Enabled && Installed && Available);
					assert_eq!(action(&State, "work"), None);
					assert_eq!(action(&State, "C"), None);
				}
			}
		}
		State.changing = true;
		assert_eq!(action(&State, "Work"), None);

	}

	#[test]
	fn ownership_survives_account_removal_but_not_a_restarted_helper() {

		let mut State = Manager { enabled: true, ..Default::default() };
		State.drives.available = true;
		State.publish(0, Ok(vec!["Work".to_string(), "Home".to_string()].into()));
		let Original = action(&State, "Work").unwrap();
		State.drives.items.push(Drive { name: "Work".into(), letter: 'Y', read_only: false, phase: Phase::Opening, uncertain: false });
		assert!(action(&State, "Work").unwrap().busy());
		assert_eq!(action(&State, "Home"), None);
		State.drives.items[0].phase = Phase::Mounted;
		State.publish(0, Ok(vec!["Home".to_string()].into()));
		assert_eq!(action(&State, "Work").unwrap().letter, Some('Y'));
		assert_eq!(State.drives.reserved(), 1 << 24);
		State.drives.after = Some(End::Disable);
		assert_eq!(action(&State, "Home"), None);
		State.invalidate();
		assert!(!State.drives.active());
		State.publish(1, Ok(vec!["Work".to_string()].into()));
		State.drives.available = true;
		let Next = action(&State, "Work").unwrap();
		assert_ne!(Original, Next);
		assert_eq!(Next.letter, None);

	}

	#[test]
	fn the_saved_letter_must_still_be_free() {

		let Free = ['Z', 'W', 'D'];
		assert_eq!(suggested(None, &Free), Some('Z'));
		assert_eq!(suggested(Some('W'), &Free), Some('W'));
		assert_eq!(suggested(Some('Y'), &Free), Some('Z'));
		assert_eq!(suggested(Some('W'), &[]), None);
		assert_eq!(selected(" w: ", &Free), Some('W'));
		for Input in ["", "C", "Z::", "A:", "D:/", "*", "WZ", "İ", "Work:"] {
			assert_eq!(selected(Input, &Free), None);
		}

	}

	#[test]
	fn mounts_use_an_explicit_network_letter_and_account_root() {

		let (Method, Body, _) = Request::Mount("Work", 'Z', false).parts();
		assert_eq!(Method, "mount/mount");
		assert_eq!(Body, json!({"fs":"Work:", "mountPoint":"Z:", "network_mode":true,
			"volname":"hyperdrive-Z", "read_only":false, "vfs_cache_mode":"writes"}));
		let Read = Request::Mount("Work", 'Y', true).parts().1;
		assert_eq!(Read["read_only"], true);
		assert_eq!(Read["vfs_cache_mode"], "off");
		for (Request, Method, Body) in [
			(Request::Mounts, "mount/listmounts", json!({})),
			(Request::VfsStats("Work"), "vfs/stats", json!({"fs":"Work:"})),
			(Request::VfsQueue("Work"), "vfs/queue", json!({"fs":"Work:"})),
			(Request::Unmount('Z'), "mount/unmount", json!({"mountPoint":"Z:"})),
		] {
			let (Path, Payload, _) = Request.parts();
			assert_eq!((Path, Payload), (Method, Body));
		}
		assert_eq!(listed(&json!({"mountPoints":[{"MountPoint":"Z:"}]}), 'Z'), Some(true));
		assert_eq!(listed(&json!({"mountPoints":["Y:"]}), 'Z'), Some(false));
		assert_eq!(listed(&json!({"mountPoints":[{}]}), 'Z'), None);
		assert_eq!(listed(&json!({}), 'Z'), None);

	}

	#[test]
	fn pending_counts_uploads_once_and_never_assumes_a_failed_read_is_empty() {

		let Stats = json!({"diskCache":{"uploadsQueued":1,"uploadsInProgress":1,"erroredFiles":0}});
		let Queue = json!({"queue":[{"uploading":false},{"uploading":true}]});
		let Idle = json!({"diskCache":{"uploadsQueued":0,"uploadsInProgress":0,"erroredFiles":0}});
		let Empty = json!({"queue":null});
		assert_eq!(pending(&Stats, &Queue, false), Some(2));
		assert_eq!(pending(&Idle, &Queue, false), Some(2));
		assert_eq!(pending(&Stats, &Empty, false), Some(2));
		assert_eq!(pending(&Idle, &Empty, false), Some(0));
		assert_eq!(pending(&json!({}), &Empty, false), None);
		assert_eq!(pending(&Idle, &json!({}), false), None);
		assert_eq!(pending(&Idle, &json!({"queue":"unknown"}), false), None);
		assert_eq!(pending(&json!({"fs":"Work:"}), &json!({}), true), Some(0));
		let mut Retry = Idle;
		Retry["diskCache"]["erroredFiles"] = json!(1);
		assert_eq!(pending(&Retry, &Empty, false), Some(1));

	}

	#[test]
	fn unmount_waits_for_an_empty_queue_or_a_current_warning() {

		let mut Phase = Phase::Checking;
		assert!(!may_unmount(&mut Phase, 3, false));
		assert_eq!(Phase, Phase::Waiting(3));
		assert!(!may_unmount(&mut Phase, 1, false));
		assert!(!may_unmount(&mut Phase, 0, false));
		assert!(may_unmount(&mut Phase, 0, true));
		Phase = Phase::Force(2);
		assert!(!may_unmount(&mut Phase, 4, false));
		assert_eq!(Phase, Phase::Waiting(4));
		Phase = Phase::Force(4);
		assert!(may_unmount(&mut Phase, 4, false));

	}
}
