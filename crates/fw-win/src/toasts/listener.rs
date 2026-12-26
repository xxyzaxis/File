use std::collections::VecDeque;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{NotificationKinds, UserNotification};
use windows::core::HSTRING;

use super::hint::{db_stamp, log_notice, notifications_dir};
use super::{Access, Fake, HR_NOT_FOUND, HintTimer, PanelWait, REMOVE_ENV, RawAccess, RemoveWatch, Snapshot, Toast, access_of, batch_refused, fake_from_env, fake_toasts, now_unix, panel_wait, readable_count, removal_enabled, remove_burst_due, take_turn, unix_from_ticks};
use crate::sysstatus::{Subscription, init_mta};

enum Msg {
	Read,
	Hint(Instant),
	Remove(u32),
	RemoveMany(Vec<u32>),
	Clear,
	Quit,
}

pub struct Watch {
	tx: Sender<Msg>,
	_end: Subscription,
}

impl Watch {
	pub fn remove(&self, Id: u32) {
		let _ = self.tx.send(Msg::Remove(Id));
	}

	pub fn remove_many(&self, Ids: Vec<u32>) {
		if !Ids.is_empty() {
			let _ = self.tx.send(Msg::RemoveMany(Ids));
		}
	}

	pub fn clear(&self) {
		let _ = self.tx.send(Msg::Clear);
	}

	pub fn refresh(&self) {
		let _ = self.tx.send(Msg::Read);
	}
}

pub fn watch(Poll: Duration, Callback: impl Fn(&Snapshot) + Send + 'static) -> Watch {

	let (Tx, Rx) = channel::<Msg>();
	let fake = fake_from_env();
	let Dir = fake.is_none().then(|| notifications_dir().filter(|D| D.is_dir())).flatten();
	let HintTx = Tx.clone();
	let Spawned = std::thread::Builder::new().name("fw-toasts".into()).spawn(move || {
		init_mta();
		let _dir_watch = Dir.as_ref().and_then(|D| {
			crate::watch::watch_dir(D, Duration::from_millis(300), move || {
				let _ = HintTx.send(Msg::Hint(Instant::now()));
			})
			.map_err(|E| log::debug!("notifications (panel): the folder cannot be watched ({E}); falling back to polling"))
			.ok()
		});
		let Hinted = _dir_watch.is_some();
		let Listener = if fake.is_some() { None } else { UserNotificationListener::Current().ok() };
		let mut FakeList = matches!(fake, Some(Fake::Many | Fake::Arriving)).then(|| fake_toasts(now_unix()));
		let mut ToArrive: Vec<Toast> = match (&mut FakeList, fake) {
			(Some(List), Some(Fake::Arriving)) => List.split_off(1),
			_ => Vec::new(),
		};
		let mut Refused = false;
		let RemovalOn = removal_enabled(fake, std::env::var(REMOVE_ENV).ok().as_deref());
		let mut Removal = RemoveWatch::default();
		let mut Last: Option<Snapshot> = None;
		let mut Timer = HintTimer::default();
		let mut LastRead: Option<Instant> = None;
		let mut NeedRead = true;
		let mut PendingMsgs: VecDeque<Msg> = VecDeque::new();
		let mut RemoveBurst: Option<(Instant, Instant)> = None;
		loop {
			if NeedRead {
				NeedRead = false;
				RemoveBurst = None;
				let (Reading, Finished, WroteSelf) = match fake {
					Some(F) => (Some(fake_snapshot(F, FakeList.as_deref().unwrap_or_default())), Instant::now(), false),
					None => {
						let Before = Dir.as_deref().map(db_stamp);
						let Got = read(Listener.as_ref());
						let After = Dir.as_deref().map(db_stamp);
						let Finished = Instant::now();
						let MayRead = Got.as_ref().is_some_and(|S| S.access.may_read());
						let WroteSelf = MayRead && matches!((Before, After), (Some(a), Some(b)) if a != b);
						(Got, Finished, WroteSelf)
					}
				};
				LastRead = Some(Finished);
				let Changed = if let Some(Snap) = take_turn(Reading, &mut Removal, Refused, RemovalOn, &mut Last) {
					Callback(Snap);
					true
				} else {
					false
				};
				if fake.is_none() {
					log_notice("panel", Timer.read_done(Changed, Finished, WroteSelf));
				}
			}
			let RemoveDue = remove_burst_due(RemoveBurst);
			let Deadline = if RemoveDue.is_some() {
				RemoveDue
			} else {
				match panel_wait(fake.is_some(), Removal.pending(), Last.as_ref().map(|S| S.access), Hinted, Timer.self_writes(), Timer.due(LastRead), Poll) {
					PanelWait::Poll(P) => Some(LastRead.unwrap_or_else(Instant::now) + P),
					PanelWait::Until(At) => At,
				}
			};
			let Msg = if let Some(M) = PendingMsgs.pop_front() {
				Some(M)
			} else {
				match Deadline {
					None => match Rx.recv() {
						Ok(M) => Some(M),
						Err(_) => break,
					},
					Some(At) => match Rx.recv_timeout(At.saturating_duration_since(Instant::now())) {
						Ok(M) => Some(M),
						Err(RecvTimeoutError::Timeout) => None,
						Err(RecvTimeoutError::Disconnected) => break,
					},
				}
			};
			match Msg {
				Some(Msg::Quit) => break,
				Some(Msg::Read) => NeedRead = true,
				Some(Msg::Hint(At)) => Timer.hint(At),
				None => {
					if RemoveBurst.is_none()
						&& let Some(List) = FakeList.as_mut()
						&& !ToArrive.is_empty()
					{
						List.push(ToArrive.remove(0));
					}
					NeedRead = true;
				}
				Some(Msg::Remove(Id)) if RemovalOn => {
					let mut Batch = vec![Id];
					while let Ok(Next) = Rx.try_recv() {
						match Next {
							Msg::Remove(Other) => {
								if !Batch.contains(&Other) {
									Batch.push(Other);
								}
							}
							Other => PendingMsgs.push_back(Other),
						}
					}
					Removal.asked(Batch.iter().copied());
					if let Some(List) = FakeList.as_mut() {
						List.retain(|T| !Batch.contains(&T.id));
					} else if let Some(L) = &Listener {
						let mut Succeeded = 0usize;
						let mut NonNotFoundFailed = 0usize;
						let mut FirstError = None;
						for &Rid in &Batch {
							match L.RemoveNotification(Rid) {
								Ok(()) => Succeeded += 1,
								Err(E) => {
									let Code = E.code().0;
									if Code != HR_NOT_FOUND {
										NonNotFoundFailed += 1;
										FirstError.get_or_insert(Code);
									}
								}
							}
						}
						if NonNotFoundFailed > 0 {
							log::warn!(
								"notifications: RemoveNotification removed {} of {}; first error {:#010x}",
								Succeeded,
								Batch.len(),
								FirstError.unwrap_or(0)
							);
						}
						if batch_refused(Batch.len(), Succeeded, NonNotFoundFailed) {
							Refused = true;
						}
					}
					let Now = Instant::now();
					RemoveBurst = Some(match RemoveBurst {
						Some((First, _)) => (First, Now),
						None => (Now, Now),
					});
				}
				Some(Msg::Clear) if RemovalOn => {
					let Ids: Vec<u32> = Last.iter().flat_map(|S| S.toasts.iter().map(|T| T.id)).collect();
					Removal.asked(Ids.iter().copied());
					if let Some(List) = FakeList.as_mut() {
						List.clear();
					} else if let Some(L) = &Listener {
						let mut FirstError = None;
						let Failed = Ids.iter().filter(|&&Id| L.RemoveNotification(Id).map_err(|E| FirstError.get_or_insert(E.code().0)).is_err()).count();
						if Failed > 0 {
							log::warn!("notifications: clear all removed {} of {}; first error {:#010x}", Ids.len() - Failed, Ids.len(), FirstError.unwrap_or(0));
						} else {
							log::info!("notifications: clear all removed {}", Ids.len());
						}
						Refused = !Ids.is_empty() && Failed == Ids.len();
					}
					NeedRead = true;
				}
				Some(Msg::RemoveMany(mut Ids)) if RemovalOn => {
					let mut Seen = Vec::with_capacity(Ids.len());
					Ids.retain(|Id| {
						if Seen.contains(Id) {
							false
						} else {
							Seen.push(*Id);
							true
						}
					});
					if Ids.is_empty() {
						continue;
					}
					Removal.asked(Ids.iter().copied());
					if let Some(List) = FakeList.as_mut() {
						List.retain(|T| !Ids.contains(&T.id));
					} else if let Some(L) = &Listener {
						let mut FirstError = None;
						let Failed = Ids.iter().filter(|&&Id| L.RemoveNotification(Id).map_err(|E| FirstError.get_or_insert(E.code().0)).is_err()).count();
						if Failed > 0 {
							log::warn!("notifications: group clear removed {} of {}; first error {:#010x}", Ids.len() - Failed, Ids.len(), FirstError.unwrap_or(0));
						} else {
							log::info!("notifications: group clear removed {}", Ids.len());
						}
						Refused = !Ids.is_empty() && Failed == Ids.len();
					}
					NeedRead = true;
				}
				Some(Msg::Remove(_) | Msg::RemoveMany(_) | Msg::Clear) => {}
			}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("notifications: the thread did not start: {E}");
	}
	let Quit = Tx.clone();
	Watch {
		tx: Tx,
		_end: Subscription::new(move || {
			let _ = Quit.send(Msg::Quit);
		}),
	}

}

fn fake_snapshot(F: Fake, List: &[Toast]) -> Snapshot {
	match F {
		Fake::Many | Fake::Arriving => Snapshot { access: Access::Granted, toasts: List.to_vec(), remove_refused: false },
		Fake::Empty => Snapshot::empty(Access::Granted),
		Fake::Denied => Snapshot::empty(Access::Denied),
		Fake::NotAsked => Snapshot::empty(Access::NotAsked),
	}
}

fn raw_access(L: &UserNotificationListener) -> RawAccess {
	match L.GetAccessStatus() {
		Ok(S) if S == UserNotificationListenerAccessStatus::Allowed => RawAccess::Allowed,
		Ok(S) if S == UserNotificationListenerAccessStatus::Denied => RawAccess::Denied,
		Ok(_) => RawAccess::Unspecified,
		Err(_) => RawAccess::Failed,
	}
}

fn read(Listener: Option<&UserNotificationListener>) -> Option<Snapshot> {

	let Some(L) = Listener else { return Some(Snapshot::empty(Access::Unavailable)) };
	let Access = access_of(raw_access(L));
	if !Access.may_read() {
		return Some(Snapshot::empty(Access));
	}
	let List = L.GetNotificationsAsync(NotificationKinds::Toast).ok().and_then(|Op| Op.join().ok())?;
	let N = List.Size().unwrap_or(0);
	let Items: Vec<UserNotification> = (0..N).filter_map(|I| List.GetAt(I).ok()).collect();
	let Workers = super::read_worker_count(Items.len());
	let Toasts = if Workers <= 1 {
		Items.iter().filter_map(read_toast).collect()
	} else {
		let ChunkSize = Items.len().div_ceil(Workers);
		std::thread::scope(|Scope| {
			let Handles: Vec<_> = Items
				.chunks(ChunkSize)
				.map(|Chunk| {
					Scope.spawn(move || {
						init_mta();
						Chunk.iter().filter_map(read_toast).collect::<Vec<_>>()
					})
				})
				.collect();
			let mut Out = Vec::with_capacity(Items.len());
			for H in Handles {
				if let Ok(Part) = H.join() {
					Out.extend(Part);
				}
			}
			Out
		})
	};
	Some(Snapshot { access: Access, toasts: Toasts, remove_refused: false })

}

fn read_toast(N: &UserNotification) -> Option<Toast> {

	let Id = N.Id().ok()?;
	let Created = N.CreationTime().map(|T| unix_from_ticks(T.UniversalTime)).unwrap_or(0).max(0);
	let (AppId, mut App, Package) = match N.AppInfo() {
		Ok(Info) => (
			Info.AppUserModelId().map(|S| S.to_string()).unwrap_or_default(),
			Info.DisplayInfo().and_then(|D| D.DisplayName()).map(|S| S.to_string()).unwrap_or_default(),
			Info.Package().and_then(|P| P.Id()).and_then(|Id| Id.FullName()).map(|S| S.to_string()).unwrap_or_default(),
		),
		Err(_) => (String::new(), String::new(), String::new()),
	};
	if super::restext::is_reference(&App) {
		App = super::restext::real(App, &Package).unwrap_or_default();
	}
	if App.trim().is_empty() {
		App = crate::sysstatus::media::app_name(&AppId);
	}
	let Texts: Vec<String> = N
		.Notification()
		.and_then(|X| X.Visual())
		.and_then(|V| V.GetBinding(&HSTRING::from("ToastGeneric")))
		.and_then(|B| B.GetTextElements())
		.map(|Elements| {
			let Count = Elements.Size().unwrap_or(0);
			(0..Count).filter_map(|I| Elements.GetAt(I).ok()).filter_map(|T| T.Text().ok()).filter_map(|S| super::restext::real(S.to_string(), &Package)).collect()
		})
		.unwrap_or_default();
	let (Title, Body) = super::toast_texts(Texts)?;
	Some(Toast { id: Id, app_id: AppId, app: App, title: Title, body: Body, created: Created })

}

fn has_visible_text(N: &UserNotification) -> bool {

	let Ok(Elements) = N
		.Notification()
		.and_then(|X| X.Visual())
		.and_then(|V| V.GetBinding(&HSTRING::from("ToastGeneric")))
		.and_then(|B| B.GetTextElements())
	else {
		return false;
	};
	let Count = Elements.Size().unwrap_or(0);
	let mut Package: Option<String> = None;
	for I in 0..Count {
		let Ok(Raw) = Elements.GetAt(I).and_then(|T| T.Text()) else { continue };
		let S = Raw.to_string();
		if S.trim().is_empty() {
			continue;
		}
		if !super::restext::is_reference(&S) {
			return true;
		}
		let Pkg = Package.get_or_insert_with(|| {
			N.AppInfo()
				.and_then(|Info| Info.Package())
				.and_then(|P| P.Id())
				.and_then(|Id| Id.FullName())
				.map(|S| S.to_string())
				.unwrap_or_default()
		});
		if super::restext::real(S, Pkg).is_some_and(|R| !R.trim().is_empty()) {
			return true;
		}
	}
	false

}

pub fn count_now() -> Option<(Access, usize)> {

	if let Some(F) = fake_from_env() {
		let S = fake_snapshot(F, &fake_toasts(now_unix()));
		return Some((S.access, S.toasts.len()));
	}
	init_mta();
	let L = UserNotificationListener::Current().ok()?;
	let Access = access_of(raw_access(&L));
	if !Access.may_read() {
		return Some((Access, 0));
	}
	let List = L.GetNotificationsAsync(NotificationKinds::Toast).ok()?.join().ok()?;
	let N = List.Size().ok()?;
	Some((Access, readable_count((0..N).map(|I| List.GetAt(I).ok().filter(has_visible_text).and_then(|Item| Item.Id().ok())))))

}
