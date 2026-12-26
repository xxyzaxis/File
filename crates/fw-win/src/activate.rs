use std::time::Duration;

use windows::core::PCWSTR;

use crate::shell::ensure_com;
use crate::wide::wide;

pub const ACTIVATION_WAIT: Duration = Duration::from_millis(600);

pub fn activation_outcome(Answer: Option<Result<(), String>>) -> Result<(), String> {
	match Answer {
		Some(R) => R,
		None => Ok(()),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Late {
	Log,
	Shell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctx {
	LocalServer,
	InProcess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
	Create(String),
	Activate { code: i32, text: String },
}

pub fn server_trouble(Code: i32) -> bool {
	matches!(
		Code as u32,
		0x8004_0154
		| 0x8008_0005
		| 0x8007_06BA
		| 0x8007_06BE
		| 0x8001_0007
		| 0x8001_0108
	)
}

pub fn run_contexts(mut Attempt: impl FnMut(Ctx) -> Result<(), Fail>) -> Result<(), String> {

	let mut Last = String::new();
	for ctx in [Ctx::LocalServer, Ctx::InProcess] {
		match Attempt(ctx) {
			Ok(()) => return Ok(()),
			Err(Fail::Create(E)) => Last = E,
			Err(Fail::Activate { code: Code, text: Text }) => {
				if !server_trouble(Code) {
					return Err(format!("activation: {Text}"));
				}
				Last = Text;
			}
		}
	}
	Err(format!("activation: {Last}"))

}

fn answered_in_time(
	Wait: Duration,
	Job: impl FnOnce() -> Result<(), String> + Send + 'static,
	Late: impl FnOnce(String) + Send + 'static,
) -> anyhow::Result<Option<Result<(), String>>> {

	let (Tx, Rx) = std::sync::mpsc::channel::<Result<(), String>>();
	std::thread::Builder::new().name("fw-activate-app".into()).spawn(move || {
		let Answer = Job();
		if let Err(std::sync::mpsc::SendError(Err(E))) = Tx.send(Answer) {
			Late(E);
		}
	})?;
	Ok(Rx.recv_timeout(Wait).ok())

}

pub fn packaged(Aumid: &str, Args: &str) -> anyhow::Result<()> {
	packaged_with(Aumid, Args, Late::Log)
}

pub fn packaged_with(Aumid: &str, Args: &str, Late: Late) -> anyhow::Result<()> {

	if let Some(Family) = crate::plm::family_of_aumid(Aumid) {
		crate::plm::after_launch(Family);
	}
	let (IdText, ArgsText) = (Aumid.to_string(), Args.to_string());
	let IdForLate = IdText.clone();
	let Answer = answered_in_time(
		ACTIVATION_WAIT,
		move || run_contexts(|ctx| try_once(ctx, &IdText, &ArgsText)),
		move |E| {
			log::warn!("activate: {IdForLate} did not start in time: {E}");
			if Late == Late::Shell {
				let Target = format!("shell:AppsFolder\\{IdForLate}");
				match crate::sta::call(Duration::from_secs(15), move || crate::shellfolder::open(&Target)) {
					Some(Ok(())) => log::info!("activate: {IdForLate} started by the shell after the activation failed"),
					Some(Err(E)) => log::warn!("activate: the shell could not start {IdForLate} either: {E:#}"),
					None => log::warn!("activate: the shell did not answer for {IdForLate}"),
				}
			}
		},
	)?;
	if Answer.is_none() {
		log::info!("activate: {Aumid} has not answered in {ACTIVATION_WAIT:?}; taken as started");
	}
	activation_outcome(Answer).map_err(|E| anyhow::anyhow!(E))

}

fn try_once(ctx: Ctx, Aumid: &str, Args: &str) -> Result<(), Fail> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager};
	ensure_com();
	let Id = wide(Aumid);
	let Arguments = wide(Args);
	let Arguments = if Args.is_empty() { PCWSTR::null() } else { PCWSTR(Arguments.as_ptr()) };
	let Clsctx = match ctx {
		Ctx::LocalServer => CLSCTX_LOCAL_SERVER,
		Ctx::InProcess => CLSCTX_INPROC_SERVER,
	};
	let Manager = unsafe { CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, Clsctx) }.map_err(|E| Fail::Create(E.to_string()))?;
	unsafe { Manager.ActivateApplication(PCWSTR(Id.as_ptr()), Arguments, AO_NONE) }.map(|_| ()).map_err(|E| Fail::Activate { code: E.code().0, text: E.to_string() })

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Instant;

	#[test]
	fn an_activation_that_does_not_answer_is_taken_as_started_and_an_error_in_time_is_an_error() {

		assert_eq!(activation_outcome(Some(Ok(()))), Ok(()));
		assert_eq!(activation_outcome(Some(Err("activation: no such app".into()))), Err("activation: no such app".into()));
		assert_eq!(activation_outcome(None), Ok(()), "with no Explorer the call starts the app and stays out");

	}

	#[test]
	fn an_id_that_is_no_app_comes_back_as_an_error() {

		let R = run_contexts(|ctx| try_once(ctx, "foldwick.test.NoSuchPackage_0000000000000!App", ""));
		let E = R.expect_err("nothing is installed under this id");
		assert!(E.starts_with("activation:"), "{E}");

	}

	#[test]
	fn a_call_that_never_returns_does_not_hold_the_caller_past_the_wait() {

		let (ParkTx, ParkRx) = std::sync::mpsc::channel::<()>();
		let T = Instant::now();
		let R = answered_in_time(
			Duration::from_millis(100),
			move || {
				let _ = ParkRx.recv_timeout(Duration::from_secs(5));
				Ok(())
			},
			|_| {},
		);
		assert!(T.elapsed() < Duration::from_secs(2), "the caller was held for {:?}", T.elapsed());
		assert_eq!(R.unwrap(), None, "silence");
		let _ = ParkTx.send(());

	}

	#[test]
	fn an_error_in_time_reaches_the_caller_and_is_not_also_handed_to_the_late_step() {

		let (LateTx, LateRx) = std::sync::mpsc::channel::<String>();
		let R = answered_in_time(Duration::from_secs(5), || Err("activation: no such app".into()), move |E| {
			let _ = LateTx.send(E);
		});
		assert_eq!(R.unwrap(), Some(Err("activation: no such app".into())));
		assert!(LateRx.recv_timeout(Duration::from_millis(200)).is_err(), "the caller already has this error");

	}

	#[test]
	fn an_error_after_the_wait_is_handed_to_the_late_step_so_the_shell_second_step_is_not_lost() {

		let (LateTx, LateRx) = std::sync::mpsc::channel::<String>();
		let R = answered_in_time(
			Duration::from_millis(50),
			|| {
				std::thread::sleep(Duration::from_millis(300));
				Err("activation: the app crashed while starting".into())
			},
			move |E| {
				let _ = LateTx.send(E);
			},
		);
		assert_eq!(R.unwrap(), None, "the caller was told 'started' after the wait");
		assert_eq!(LateRx.recv_timeout(Duration::from_secs(3)).unwrap(), "activation: the app crashed while starting");

	}

	#[test]
	fn a_late_success_is_not_an_error() {

		let (LateTx, LateRx) = std::sync::mpsc::channel::<String>();
		let R = answered_in_time(
			Duration::from_millis(50),
			|| {
				std::thread::sleep(Duration::from_millis(200));
				Ok(())
			},
			move |E| {
				let _ = LateTx.send(E);
			},
		);
		assert_eq!(R.unwrap(), None);
		assert!(LateRx.recv_timeout(Duration::from_millis(600)).is_err());

	}

	#[test]
	fn an_error_about_the_app_is_not_tried_a_second_time_but_a_missing_server_is() {

		let mut Tried = Vec::new();
		let R = run_contexts(|C| {
			Tried.push(C);
			Err(Fail::Activate { code: 0x8007_0490_u32 as i32, text: "element not found".into() })
		});
		assert_eq!(R, Err("activation: element not found".into()));
		assert_eq!(Tried, vec![Ctx::LocalServer]);

		let mut Tried = Vec::new();
		let R = run_contexts(|C| {
			Tried.push(C);
			match C {
				Ctx::LocalServer => Err(Fail::Create("class not registered".into())),
				Ctx::InProcess => Ok(()),
			}
		});
		assert_eq!(R, Ok(()));
		assert_eq!(Tried, vec![Ctx::LocalServer, Ctx::InProcess]);

		let mut Tried = Vec::new();
		let R = run_contexts(|C| {
			Tried.push(C);
			match C {
				Ctx::LocalServer => Err(Fail::Activate { code: 0x8007_06BA_u32 as i32, text: "the RPC server is unavailable".into() }),
				Ctx::InProcess => Ok(()),
			}
		});
		assert_eq!(R, Ok(()));
		assert_eq!(Tried, vec![Ctx::LocalServer, Ctx::InProcess]);

		let R = run_contexts(|C| match C {
			Ctx::LocalServer => Err(Fail::Create("a".into())),
			Ctx::InProcess => Err(Fail::Create("b".into())),
		});
		assert_eq!(R, Err("activation: b".into()));

	}

	#[test]
	fn only_the_servers_own_trouble_counts_as_trouble() {

		for Code in [0x8004_0154_u32, 0x8008_0005, 0x8007_06BA, 0x8007_06BE, 0x8001_0007, 0x8001_0108] {
			assert!(server_trouble(Code as i32), "{Code:#x}");
		}
		for Code in [0x8007_0490_u32, 0x8007_0057, 0x8007_0005, 0x8007_0002] {
			assert!(!server_trouble(Code as i32), "{Code:#x}");
		}

	}
}
