use std::sync::Mutex;

use velopack::sources::GithubSource;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

const REPO: &str = "";

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum UpdateState {
	NotInstalled,
	UpToDate,
	Ready { version: String },
	Failed { message: String },
}

static PENDING: Mutex<Option<UpdateInfo>> = Mutex::new(None);

#[uniffi::export]
pub fn updates_startup() {
	VelopackApp::build().set_auto_apply_on_startup(true).run();
}

pub(crate) fn is_beta(version: &str) -> bool {
	version.split('+').next().unwrap_or("").contains('-')
}

fn manager(betas: bool) -> Option<UpdateManager> {
	if REPO.is_empty() {
		return None;
	}
	let betas = betas || is_beta(&installed_version().unwrap_or_default());
	UpdateManager::new(GithubSource::new(REPO, None, betas), None, None).ok()
}

#[uniffi::export]
pub fn installed_version() -> Option<String> {
	UpdateManager::new(GithubSource::new(REPO, None, false), None, None).ok().map(|m| m.get_current_version_as_string())
}

pub(crate) fn deltas_are_the_smaller_download(deltas: &[u64], full: u64) -> bool {
	let sum = deltas.iter().fold(0u64, |all, one| all.saturating_add(*one));
	!deltas.is_empty() && sum < full
}

#[uniffi::export]
pub fn update_check(betas: bool) -> UpdateState {
	let Some(um) = manager(betas) else { return UpdateState::NotInstalled };
	if let Some(ready) = um.get_update_pending_restart() {
		return UpdateState::Ready { version: ready.Version };
	}
	match um.check_for_updates() {
		Ok(UpdateCheck::UpdateAvailable(mut info)) => {
			let deltas: Vec<u64> = info.DeltasToTarget.iter().map(|a| a.Size).collect();
			if !deltas.is_empty() && !deltas_are_the_smaller_download(&deltas, info.TargetFullRelease.Size) {
				info.DeltasToTarget.clear();
				info.BaseRelease = None;
			}
			let version = info.TargetFullRelease.Version.clone();
			match um.download_updates(&info, None) {
				Ok(()) => {
					*PENDING.lock().unwrap() = Some(*info);
					UpdateState::Ready { version }
				}
				Err(e) => UpdateState::Failed { message: e.to_string() },
			}
		}
		Ok(_) => UpdateState::UpToDate,
		Err(e) => UpdateState::Failed { message: e.to_string() },
	}
}

#[uniffi::export]
pub fn update_apply_and_restart() -> bool {
	let Some(um) = manager(false) else { return false };
	let asset = match PENDING.lock().unwrap().clone() {
		Some(info) => info.TargetFullRelease.clone(),
		None => match um.get_update_pending_restart() {
			Some(a) => a,
			None => return false,
		},
	};
	um.wait_exit_then_apply_updates(&asset, false, true, Vec::<String>::new()).is_ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn betas_and_deltas_are_told_apart() {
		assert!(is_beta("0.9.8-beta.1"));
		assert!(!is_beta("0.9.8"));
		assert!(!is_beta("0.9.8+abc"));
		assert!(deltas_are_the_smaller_download(&[10, 10], 39));
		assert!(!deltas_are_the_smaller_download(&[10, 10, 10, 10], 39));
		assert!(!deltas_are_the_smaller_download(&[], 39));
		assert_eq!(update_check(false), UpdateState::NotInstalled);
	}
}
