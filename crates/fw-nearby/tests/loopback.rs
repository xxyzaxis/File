use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fw_nearby::{Config, Nearby, NearbyListener, NetStatus, Offer, Peer, SpeedResult, TransferResult, Visibility};

#[derive(Debug)]
enum Ev {
	Offer(Offer),
	Receiving(Offer),
	Speed(String, SpeedResult),
	Finished(u64, TransferResult),
	Code(String, String),
	Paired(#[allow(dead_code)] String, bool),
}

struct Listener(Mutex<Sender<Ev>>);

impl NearbyListener for Listener {
	fn peers_changed(&self, _: Vec<Peer>) {}
	fn offer(&self, offer: Offer) {
		let _ = self.0.lock().unwrap().send(Ev::Offer(offer));
	}
	fn receiving(&self, offer: Offer) {
		let _ = self.0.lock().unwrap().send(Ev::Receiving(offer));
	}
	fn progress(&self, _: u64, Done: u64, Total: u64) {
		assert!(Done <= Total, "progress past the total: {Done} / {Total}");
	}
	fn finished(&self, T: u64, R: TransferResult) {
		let _ = self.0.lock().unwrap().send(Ev::Finished(T, R));
	}
	fn pairing_code(&self, Peer: String, Code: String) {
		let _ = self.0.lock().unwrap().send(Ev::Code(Peer, Code));
	}
	fn paired(&self, Peer: String, IsOk: bool) {
		let _ = self.0.lock().unwrap().send(Ev::Paired(Peer, IsOk));
	}
	fn visibility_changed(&self, _: Visibility) {}
	fn speed_measured(&self, Peer: String, Result: SpeedResult) {
		let _ = self.0.lock().unwrap().send(Ev::Speed(Peer, Result));
	}
	fn status(&self, _: NetStatus) {}
}

struct Device {
	nearby: Arc<Nearby>,
	events: Receiver<Ev>,
	inbox: tempfile::TempDir,
	_state: tempfile::TempDir,
}

fn device(Name: &str, AutoAcceptTrusted: bool) -> Device {

	let State = tempfile::tempdir().unwrap();
	let Inbox = tempfile::tempdir().unwrap();
	let (Tx, Rx) = channel();
	let Config = Config {
		name: Name.into(),
		os: "test".into(),
		state_dir: State.path().to_string_lossy().into(),
		inbox: Inbox.path().to_string_lossy().into(),
		auto_accept_trusted: AutoAcceptTrusted,
		port: 0,
		discovery: false,
		everyone_minutes: 0,
		local_only: true,
	};
	let Nearby = Nearby::start(Config, Arc::new(Listener(Mutex::new(Tx)))).unwrap();
	Device { nearby: Nearby, events: Rx, inbox: Inbox, _state: State }

}

fn addr(D: &Device) -> String {
	format!("127.0.0.1:{}", D.nearby.port())
}

fn next(Rx: &Receiver<Ev>) -> Ev {
	Rx.recv_timeout(Duration::from_secs(20)).expect("no event within 20 s")
}

fn sample(Root: &Path) -> std::path::PathBuf {

	let Top = Root.join("project");
	std::fs::create_dir_all(Top.join("sub")).unwrap();
	std::fs::create_dir_all(Top.join("empty")).unwrap();
	std::fs::write(Top.join("readme.txt"), b"hello nearby").unwrap();
	let When = std::time::UNIX_EPOCH + Duration::from_millis(1_600_000_000_123);
	std::fs::File::options().write(true).open(Top.join("readme.txt")).unwrap().set_modified(When).unwrap();
	let Big: Vec<u8> = (0..(20u32 << 20)).map(|I| (I.wrapping_mul(2654435761) >> 24) as u8).collect();
	std::fs::write(Top.join("sub").join("big.bin"), &Big).unwrap();
	std::fs::write(Top.join("zero.txt"), b"").unwrap();
	Top

}

fn same_tree(A: &Path, B: &Path) {
	for E in std::fs::read_dir(A).unwrap().flatten() {
		let Other = B.join(E.file_name());
		if E.path().is_dir() {
			assert!(Other.is_dir(), "{} is missing", Other.display());
			same_tree(&E.path(), &Other);
		} else {
			assert_eq!(std::fs::read(E.path()).unwrap(), std::fs::read(&Other).unwrap(), "{} differs", Other.display());
		}
	}
}

#[test]
fn an_offer_is_asked_and_the_files_arrive_whole() {

	let A = device("A", true);
	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	let Src = tempfile::tempdir().unwrap();
	let Top = sample(Src.path());
	let File = Src.path().join("single.txt");
	std::fs::write(&File, b"one file").unwrap();

	let T = A.nearby.send_to_address(addr(&B), vec![Top.to_string_lossy().into(), File.to_string_lossy().into()]).unwrap();
	let Ev::Offer(offer) = next(&B.events) else { panic!("B was not asked") };
	assert_eq!((offer.from_name.as_str(), offer.trusted, offer.file_count), ("A", false, 4));
	assert_eq!(offer.names, vec!["project".to_string(), "single.txt".to_string()]);
	let Dest = tempfile::tempdir().unwrap();
	B.nearby.accept(offer.id, Dest.path().to_string_lossy().into());

	let Ev::Finished(Bt, Br) = next(&B.events) else { panic!("B did not finish") };
	assert_eq!(Bt, offer.transfer);
	assert!(Br.ok, "{Br:?}");
	let Ev::Finished(At, Ar) = next(&A.events) else { panic!("A did not finish") };
	assert_eq!(At, T);
	assert!(Ar.ok, "{Ar:?}");
	same_tree(&Top, &Dest.path().join("project"));
	assert!(Dest.path().join("project").join("empty").is_dir());
	let Kept = std::fs::metadata(Dest.path().join("project").join("readme.txt")).unwrap().modified().unwrap();
	assert_eq!(Kept, std::time::UNIX_EPOCH + Duration::from_millis(1_600_000_000_123), "the time was not kept");
	assert_eq!(std::fs::read(Dest.path().join("single.txt")).unwrap(), b"one file");
	assert_eq!(Br.paths.len(), 2);
	let Leftovers: Vec<_> = walkdir(Dest.path()).into_iter().filter(|P| P.to_string_lossy().ends_with(fw_nearby::PART)).collect();
	assert!(Leftovers.is_empty(), "{Leftovers:?}");

}

#[test]
fn a_declined_offer_sends_nothing() {

	let A = device("A", true);
	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	let Src = tempfile::tempdir().unwrap();
	let File = Src.path().join("x.txt");
	std::fs::write(&File, b"x").unwrap();
	A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	let Ev::Offer(offer) = next(&B.events) else { panic!() };
	B.nearby.reject(offer.id);
	let Ev::Finished(_, R) = next(&A.events) else { panic!() };
	assert!(!R.ok && !R.cancelled, "{R:?}");
	assert!(std::fs::read_dir(B.inbox.path()).unwrap().next().is_none());

}

#[test]
fn paired_devices_show_the_same_code_and_then_trust_each_other() {

	let A = device("A", true);
	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	A.nearby.pair_with_address(addr(&B), B.nearby.id()).unwrap();
	let Ev::Code(PeerOnB, CodeB) = next(&B.events) else { panic!("B shows no code") };
	let Ev::Code(PeerOnA, CodeA) = next(&A.events) else { panic!("A shows no code") };
	assert_eq!(CodeA, CodeB);
	assert_eq!(CodeA.len(), 6);
	assert_eq!((PeerOnA, PeerOnB), (B.nearby.id(), A.nearby.id()));
	A.nearby.confirm_pairing(B.nearby.id(), true);
	B.nearby.confirm_pairing(A.nearby.id(), true);
	assert!(matches!(next(&A.events), Ev::Paired(_, true)));
	assert!(matches!(next(&B.events), Ev::Paired(_, true)));
	assert_eq!(A.nearby.trusted().len(), 1);
	assert_eq!(B.nearby.trusted()[0].id, A.nearby.id());

	B.nearby.set_visibility(Visibility::Trusted);
	let Src = tempfile::tempdir().unwrap();
	let File = Src.path().join("photo.jpg");
	std::fs::write(&File, b"jpeg").unwrap();
	A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	let Ev::Receiving(offer) = next(&B.events) else { panic!("B was asked") };
	assert!(offer.trusted && offer.from_name == "A" && offer.names == ["photo.jpg"]);
	let Ev::Finished(T, R) = next(&B.events) else { panic!("B did not finish") };
	assert_eq!(T, offer.transfer);
	assert!(R.ok, "{R:?}");
	assert_eq!(std::fs::read(B.inbox.path().join("photo.jpg")).unwrap(), b"jpeg");

}

#[test]
fn trusted_only_turns_strangers_away_and_a_refused_pairing_trusts_nobody() {

	let A = device("A", true);
	let B = device("B", true);
	let Src = tempfile::tempdir().unwrap();
	let File = Src.path().join("x.txt");
	std::fs::write(&File, b"x").unwrap();
	A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	let Ev::Finished(_, R) = next(&A.events) else { panic!() };
	assert!(!R.ok, "{R:?}");
	assert!(B.events.recv_timeout(Duration::from_millis(500)).is_err(), "B was bothered");

	B.nearby.set_visibility(Visibility::Everyone);
	A.nearby.pair_with_address(addr(&B), B.nearby.id()).unwrap();
	let Ev::Code(..) = next(&B.events) else { panic!() };
	let Ev::Code(..) = next(&A.events) else { panic!() };
	A.nearby.confirm_pairing(B.nearby.id(), true);
	B.nearby.confirm_pairing(A.nearby.id(), false);
	assert!(matches!(next(&A.events), Ev::Paired(_, false)));
	assert!(matches!(next(&B.events), Ev::Paired(_, false)));
	assert!(A.nearby.trusted().is_empty() && B.nearby.trusted().is_empty());

}

fn walkdir(P: &Path) -> Vec<std::path::PathBuf> {

	let mut Out = Vec::new();
	for E in std::fs::read_dir(P).unwrap().flatten() {
		if E.path().is_dir() {
			Out.extend(walkdir(&E.path()));
		}
		Out.push(E.path());
	}
	Out

}

#[test]
fn a_broken_transfer_goes_on_and_a_damaged_part_is_sent_again() {

	let A = device("A", true);
	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	let Src = tempfile::tempdir().unwrap();
	let Top = sample(Src.path());
	let Dest = tempfile::tempdir().unwrap();
	let Stage = Dest.path().join(format!("project{}", fw_nearby::PART));
	std::fs::create_dir_all(Stage.join("sub")).unwrap();
	let Big = std::fs::read(Top.join("sub").join("big.bin")).unwrap();
	std::fs::write(Stage.join("sub").join("big.bin"), &Big[..5 << 20]).unwrap();
	std::fs::write(Stage.join("readme.txt"), b"HELLO").unwrap();
	let Send = || A.nearby.send_to_address(addr(&B), vec![Top.to_string_lossy().into()]).unwrap();

	Send();
	let Ev::Offer(offer) = next(&B.events) else { panic!() };
	B.nearby.accept(offer.id, Dest.path().to_string_lossy().into());
	let Ev::Finished(_, R) = next(&B.events) else { panic!() };
	assert!(!R.ok, "a damaged file was kept: {R:?}");
	let Ev::Finished(_, R) = next(&A.events) else { panic!() };
	assert!(!R.ok);
	assert!(!Stage.join("readme.txt").exists());
	assert_eq!(std::fs::read(Stage.join("sub").join("big.bin")).unwrap(), Big);
	assert!(!Dest.path().join("project").exists());

	Send();
	let Ev::Offer(offer) = next(&B.events) else { panic!() };
	B.nearby.accept(offer.id, Dest.path().to_string_lossy().into());
	let Ev::Finished(_, R) = next(&B.events) else { panic!() };
	assert!(R.ok, "{R:?}");
	assert_eq!(R.paths, vec![Dest.path().join("project").to_string_lossy().to_string()]);
	let Ev::Finished(_, R) = next(&A.events) else { panic!() };
	assert!(R.ok, "{R:?}");
	same_tree(&Top, &Dest.path().join("project"));
	assert!(!Stage.exists());

}

#[test]
fn a_device_cannot_pile_up_offers() {

	let A = device("A", true);
	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	let Src = tempfile::tempdir().unwrap();
	let File = Src.path().join("x.txt");
	std::fs::write(&File, b"x").unwrap();
	A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	let Ev::Offer(First) = next(&B.events) else { panic!() };
	let Second = A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	let Ev::Finished(T, R) = next(&A.events) else { panic!() };
	assert_eq!(T, Second);
	assert!(!R.ok, "{R:?}");
	assert!(B.events.recv_timeout(Duration::from_millis(300)).is_err(), "B was asked twice");
	B.nearby.reject(First.id);
	let Ev::Finished(..) = next(&A.events) else { panic!() };
	A.nearby.send_to_address(addr(&B), vec![File.to_string_lossy().into()]).unwrap();
	assert!(matches!(next(&B.events), Ev::Offer(_)));

}

#[test]
fn strangers_cannot_pile_up_pairings() {

	let B = device("B", true);
	B.nearby.set_visibility(Visibility::Everyone);
	let Strangers: Vec<Device> = (0..6).map(|I| device(&format!("S{I}"), true)).collect();
	for S in &Strangers {
		S.nearby.pair_with_address(addr(&B), B.nearby.id()).unwrap();
	}
	let mut Asked = 0;
	while let Ok(E) = B.events.recv_timeout(Duration::from_secs(3)) {
		Asked += matches!(E, Ev::Code(..)) as usize;
	}
	assert_eq!(Asked, 4, "the user is asked about the first four only");

}

#[test]
fn a_speed_test_measures_both_ways_and_is_not_repeated_at_once() {

	let A = device("A", true);
	let B = device("B", true);
	A.nearby.measure_speed_address(addr(&B), B.nearby.id()).unwrap();
	let Ev::Speed(Peer, R) = next(&A.events) else { panic!() };
	assert_eq!(Peer, B.nearby.id());
	assert!(!R.ok && R.error.as_deref().is_some_and(|e| e.contains("trusted")), "{R:?}");

	B.nearby.set_visibility(Visibility::Everyone);
	A.nearby.measure_speed_address(addr(&B), B.nearby.id()).unwrap();
	let Ev::Speed(_, R) = next(&A.events) else { panic!() };
	assert!(R.ok, "{R:?}");
	assert!(R.up_bps > 1_000_000 && R.down_bps > 1_000_000, "{R:?}");
	assert!(B.events.recv_timeout(Duration::from_millis(200)).is_err());
	assert!(std::fs::read_dir(B.inbox.path()).unwrap().next().is_none());
	A.nearby.measure_speed_address(addr(&B), B.nearby.id()).unwrap();
	let Ev::Speed(_, R) = next(&A.events) else { panic!() };
	assert!(!R.ok && R.error.as_deref().is_some_and(|e| e.contains("busy")), "{R:?}");

}

#[test]
fn pairing_started_on_both_devices_at_once_asks_once_and_pairs() {

	let A = device("A", true);
	let B = device("B", true);
	A.nearby.set_visibility(Visibility::Everyone);
	B.nearby.set_visibility(Visibility::Everyone);
	A.nearby.pair_with_address(addr(&B), B.nearby.id()).unwrap();
	B.nearby.pair_with_address(addr(&A), A.nearby.id()).unwrap();
	let Settle = |Rx: &Receiver<Ev>| {
		let mut Code = None;
		while let Ok(Ev) = Rx.recv_timeout(Duration::from_millis(1500)) {
			match Ev {
				Ev::Code(_, C) => Code = Some(C),
				Ev::Paired(_, IsOk) => panic!("the pairing ended before an answer (ok = {IsOk})"),
				Other => panic!("unexpected {Other:?}"),
			}
		}
		Code.expect("no code shown")
	};
	let (CodeA, CodeB) = (Settle(&A.events), Settle(&B.events));
	assert_eq!(CodeA, CodeB, "the two devices show different codes");
	A.nearby.confirm_pairing(B.nearby.id(), true);
	B.nearby.confirm_pairing(A.nearby.id(), true);
	assert!(matches!(next(&A.events), Ev::Paired(_, true)));
	assert!(matches!(next(&B.events), Ev::Paired(_, true)));
	assert!(A.events.recv_timeout(Duration::from_millis(800)).is_err(), "A heard more");
	assert!(B.events.recv_timeout(Duration::from_millis(800)).is_err(), "B heard more");
	assert_eq!(A.nearby.trusted().len(), 1);
	assert_eq!(B.nearby.trusted().len(), 1);

}
