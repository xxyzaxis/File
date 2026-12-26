use gpui::*;
use fw_win::sftp::Question;

use crate::folder_view::FolderView;
use crate::t;

pub fn ask(Q: Question, View: WeakEntity<FolderView>, Window: &mut Window, Cx: &mut App) {
	match Q {
		Question::UnknownKey { target: Target, algorithm: Algorithm, fingerprint: Fingerprint } => {
			let Msg = format!(
				"{}\n\n{Algorithm}\n{Fingerprint}\n\n{}",
				t!("foldwick has not connected to {server} before and cannot tell that it is the server it claims to be. Its key:")
					.replace("{server}", &Target),
				t!("Trust it only if this is the server's fingerprint. Trusted, it is added to known_hosts, as ssh does."),
			);
			let Answer = crate::prompt::ask(t!("Trust this server?"), Msg, Window, Cx);
			Cx.spawn(async move |Cx| {
				if !Answer.await.unwrap_or(false) {
					cancelled(&View, Cx);
					return;
				}
				let Trusted = Cx.background_spawn(async move { fw_win::sftp::trust(&Target, &Fingerprint) }).await;
				let _ = View.update(Cx, |V, Cx| match Trusted {
					Ok(()) => V.refresh(Cx),
					Err(E) => V.show_error(format!("known_hosts: {E}"), Cx),
				});
			})
			.detach();
		}
		Question::Password { target: Target, wrong: Wrong, keys: Keys } => {
			use crate::prompt::{Button, Kind};
			let Msg = if Wrong {
				t!("The password was not accepted. Try again.")
			} else if Keys {
				t!("None of your SSH keys was accepted. The password is used for this connection only and is not saved.")
			} else {
				t!("No SSH key was found in the SSH agent or in .ssh. The password is used for this connection only and is not saved.")
			};
			let (Tx, Rx) = futures::channel::oneshot::channel::<()>();
			let Tx = std::rc::Rc::new(std::cell::Cell::new(Some(Tx)));
			let OnOk = View.clone();
			crate::prompt::show_secret(
				format!("{} — {Target}", t!("Parola")),
				Some(Msg.to_string()),
				t!("Parola").to_string(),
				vec![
					Button::new(t!("Tamam"), Kind::Primary, move |text, _, Cx| {
						let pw = text.unwrap_or_default();
						if pw.is_empty() {
							return Err(t!("Parola boş olamaz").to_string());
						}
						if let Some(Tx) = Tx.take() {
							let _ = Tx.send(());
						}
						fw_win::sftp::set_password(&Target, pw);
						let _ = OnOk.update(Cx, |V, Cx| V.refresh(Cx));
						Ok(())
					}),
					Button::cancel(),
				],
				Window,
				Cx,
			);
			Cx.spawn(async move |Cx| {
				if Rx.await.is_err() {
					cancelled(&View, Cx);
				}
			})
			.detach();
		}
	}
}

pub(crate) fn cancelled(View: &WeakEntity<FolderView>, Cx: &mut AsyncApp) {
	let _ = View.update(Cx, |V, Cx| V.show_error(t!("Sign-in cancelled. Refresh to try again.").to_string(), Cx));
}
