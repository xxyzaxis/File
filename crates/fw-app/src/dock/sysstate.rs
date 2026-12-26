use futures::StreamExt;
use fw_ui::IconName as L;
use gpui::*;
use fw_win::sysstatus::Subscription;
use fw_win::sysstatus::audio::{self, AudioSnapshot};
use fw_win::sysstatus::network::{self, NetworkSnapshot};

use super::cc_model;
use super::right::RightIsland;

pub struct SysState {
	pub audio: Option<AudioSnapshot>,
	pub network: Option<NetworkSnapshot>,
	pub battery: fw_win::sysstatus::power::BatterySnapshot,
	_subs: Vec<Subscription>,
}

impl Global for SysState {}

enum Event {
	Audio(AudioSnapshot),
	Network(NetworkSnapshot),
	Power(fw_win::sysstatus::power::BatterySnapshot),
}

pub fn start(Right: Entity<RightIsland>, Cx: &mut App) {

	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<Event>();
	let ToAudio = Tx.clone();
	let A = audio::subscribe(move |S| {
		let _ = ToAudio.unbounded_send(Event::Audio(S.clone()));
	});
	let ToNet = Tx.clone();
	let N = network::subscribe(move |S| {
		let _ = ToNet.unbounded_send(Event::Network(S.clone()));
	});
	let Battery = fw_win::sysstatus::power::read();
	let Laptop = Battery.present;
	let mut Subs = vec![A, N];
	if Laptop {
		let ToPower = Tx.clone();
		Subs.push(fw_win::sysstatus::power::subscribe(move |B| {
			let _ = ToPower.unbounded_send(Event::Power(B));
		}));
	}
	Cx.set_global(SysState { audio: audio::snapshot(), network: network::snapshot(), battery: Battery, _subs: Subs });
	if Laptop {
		let Right = Right.clone();
		Cx.spawn(async move |Cx| {
			loop {
				Cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
				let Now = Cx.background_executor().spawn(async { fw_win::sysstatus::power::read() }).await;
				let Changed = Cx.update(|Cx| {
					let Before = Cx.try_global::<SysState>().map(|S| S.battery);
					if Before != Some(Now) {
						Cx.update_global::<SysState, _>(|S, _| S.battery = Now);
						Right.update(Cx, |_, Cx| Cx.notify());
					}
					Before != Some(Now)
				});
				let _ = Changed;
			}
		})
		.detach();
	}
	Cx.spawn(async move |Cx| {
		while let Some(Ev) = Rx.next().await {
			let _ = Cx.update(|Cx| {
				if matches!(&Ev, Event::Power(B) if Cx.try_global::<SysState>().is_some_and(|S| S.battery == *B)) {
					return;
				}
				Cx.update_global::<SysState, _>(|S, _| match Ev {
					Event::Audio(A) => S.audio = Some(A),
					Event::Network(N) => S.network = Some(N),
					Event::Power(B) => S.battery = B,
				});
				Right.update(Cx, |_, Cx| Cx.notify());
			});
		}
	})
	.detach();

}

pub fn audio(Cx: &App) -> Option<AudioSnapshot> {
	Cx.try_global::<SysState>().and_then(|S| S.audio.clone())
}

pub fn network(Cx: &App) -> Option<NetworkSnapshot> {
	Cx.try_global::<SysState>().and_then(|S| S.network.clone())
}

pub fn network_icon(Cx: &App) -> L {
	network(Cx).map_or(L::Wifi, |N| cc_model::network_icon(network::glyph(&N)))
}

pub fn has_battery(Cx: &App) -> bool {
	Cx.try_global::<SysState>().is_some_and(|S| S.battery.present)
}

pub fn battery_icon(Cx: &App) -> L {
	Cx.try_global::<SysState>().map_or(L::Battery, |S| cc_model::battery_icon(&S.battery))
}

pub fn battery_tip(Cx: &App) -> String {

	let Some(B) = Cx.try_global::<SysState>().map(|S| S.battery) else { return crate::t!("Pil").to_string() };
	let T = cc_model::battery_text(&B, cc_model::Words::current());
	match B.minutes_left.filter(|_| !B.on_ac && !B.charging) {
		Some(M) => format!("{} · {}", T.subtitle, crate::t!("{h} sa {m} dk kaldı").replace("{h}", &(M / 60).to_string()).replace("{m}", &(M % 60).to_string())),
		None => T.subtitle.to_string(),
	}

}

pub fn volume_icon(Cx: &App) -> L {
	audio(Cx).map_or(L::Volume2, |A| cc_model::volume_icon(audio::glyph(&A)))
}
