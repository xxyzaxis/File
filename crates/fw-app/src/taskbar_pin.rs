use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::*;
use parking_lot::Mutex;
use fw_ui::IconName as L;
use fw_win::taskbar_pin::{self, Pin};

use crate::settings_view::{button, card};
use crate::t;
use crate::theme::Palette;

static KNOWN: Mutex<(Option<Pin>, Option<Instant>)> = Mutex::new((None, None));
static LOOKING: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);
const FRESH: Duration = Duration::from_secs(5);

fn known(Cx: &mut App) -> Option<Pin> {

	let (pin, At) = *KNOWN.lock();
	if At.is_none_or(|At| At.elapsed() > FRESH) && !LOOKING.swap(true, Ordering::Relaxed) {
		Cx.spawn(async move |Cx| {
			let Now = Cx.background_executor().spawn(async { taskbar_pin::state() }).await;
			let Before = std::mem::replace(&mut *KNOWN.lock(), (Some(Now), Some(Instant::now()))).0;
			LOOKING.store(false, Ordering::Relaxed);
			if Before != Some(Now) {
				Cx.update(|Cx| Cx.refresh_windows());
			}
		})
		.detach();
	}
	pin

}

pub(crate) fn row(P: &Palette, Cx: &mut App) -> AnyElement {

	let (pin, Asking) = (known(Cx), ASKING.load(Ordering::Relaxed));
	let Text = match pin {
		Some(Pin::Pinned) => t!("foldwick sabitlendi. Kaldırmak için görev çubuğundaki simgesine sağ tıklayın."),
		Some(Pin::Unsupported) => t!("Windows'un bu sürümü bunu size bırakıyor: görev çubuğunda açık foldwick penceresinin simgesine sağ tıklayıp “Görev çubuğuna sabitle”yi seçin."),
		_ if Asking => t!("Windows'un size sorması bekleniyor…"),
		_ if fw_win::portable::data_dir().is_some() => {
			t!("Windows önce size sorar. Görev çubuğundaki Dosya Gezgini simgesi yine Dosya Gezgini'ni açabilir. Bu taşınabilir kopya Başlat menüsüne de eklenir: Windows yalnızca orada olan programları sabitler.")
		}
		_ => t!("Windows önce size sorar. Görev çubuğundaki Dosya Gezgini simgesi yine Dosya Gezgini'ni açabilir."),
	};
	let Control = if pin == Some(Pin::NotPinned) && !Asking { button("taskbar-pin", P, t!("Sabitle"), ask) } else { div().into_any_element() };
	card(P, L::Pin, t!("Görev çubuğunda foldwick"), Some(Text), Control)

}

fn ask(Window: &mut Window, Cx: &mut App) {

	if ASKING.swap(true, Ordering::Relaxed) {
		return;
	}
	let Origin = Window.window_handle();
	Window.refresh();
	Cx.spawn(async move |Cx| {
		let Ready = Cx.background_executor().spawn(async { taskbar_pin::prepare(crate::installer::window_app_id()) }).await;
		let Answer = match Ready {
			Ok(true) => match taskbar_pin::ask() {
				Ok(Answer) => Answer.await.map(Some),
				Err(E) => Err(E),
			},
			Ok(false) => Ok(None),
			Err(E) => Err(E),
		};
		ASKING.store(false, Ordering::Relaxed);
		log::info!("taskbar pin: {Answer:?} (true: pinned, None: not allowed now)");
		Cx.update(|Cx| {
			match Answer {
				Ok(Some(true)) => KNOWN.lock().0 = Some(Pin::Pinned),
				Ok(Some(false)) => {}
				Ok(None) | Err(_) => {
					let Text = t!("Windows şu anda buna izin vermiyor. Görev çubuğunda açık foldwick penceresinin simgesine sağ tıklayıp “Görev çubuğuna sabitle”yi seçin.");
					let _ = Origin.update(Cx, |_, Window, Cx| crate::prompt::notice(t!("Görev çubuğunda foldwick"), Text.to_string(), Window, Cx));
				}
			}
			Cx.refresh_windows();
		});
	})
	.detach();

}
