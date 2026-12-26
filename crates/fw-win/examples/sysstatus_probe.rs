use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use fw_win::sysstatus::{audio, bluetooth, brightness, media, network, power};

fn main() {

	println!("-- audio (read once)");
	let A = audio::read_once();
	println!(
		"available: {}  volume: {} %  muted: {}  steps: {}  default output: {:?}  outputs: {}  glyph: {:?}  slider fraction: {:.2}",
		A.available,
		audio::percent(A.volume),
		A.muted,
		A.steps,
		A.device,
		A.devices.len(),
		audio::glyph(&A),
		audio::volume_to_slider(A.volume),
	);
	for D in &A.devices {
		println!("  output: {:?}{}", D.name, if D.default { "  (default)" } else { "" });
	}

	println!("-- audio (the event thread: the first callback after subscribing)");
	let (Tx, Rx) = channel();
	let Started = Instant::now();
	let Sub = audio::subscribe(move |S| {
		let _ = Tx.send(S.clone());
	});
	match Rx.recv_timeout(Duration::from_secs(5)) {
		Ok(S) => println!("first callback after {} ms: available {}, volume {} %, muted {}", Started.elapsed().as_millis(), S.available, audio::percent(S.volume), S.muted),
		Err(_) => println!("NO callback within 5 s"),
	}
	drop(Sub);

	println!("-- network (read once)");
	let N = network::read_once();
	let Link = match &N.link {
		network::Link::Disconnected => "not connected".to_string(),
		network::Link::Ethernet => "Ethernet".to_string(),
		network::Link::WiFi { name: Name, bars: Bars } => format!("Wi-Fi ({} bars, name has {} characters)", Bars, Name.chars().count()),
		network::Link::Cellular => "mobile broadband".to_string(),
		network::Link::Other => "something else".to_string(),
	};
	println!("source available: {}  link: {}  reach: {:?}  glyph: {:?}", N.available, Link, N.reach, network::glyph(&N));
	println!("-- network (the event thread: the first callback)");
	let (Tx, Rx) = channel();
	let Started = Instant::now();
	let Sub = network::subscribe(move |S| {
		let _ = Tx.send(S.clone());
	});
	match Rx.recv_timeout(Duration::from_secs(5)) {
		Ok(S) => println!("first callback after {} ms: {:?}", Started.elapsed().as_millis(), network::glyph(&S)),
		Err(_) => println!("NO callback within 5 s"),
	}
	drop(Sub);

	println!("-- media session (read once)");
	let M = media::read_once();
	match &M.session {
		Some(S) => println!(
			"manager available: {}  a session exists: yes  program: {:?}  playing: {}  previous/next/toggle enabled: {}/{}/{}  artwork: {}",
			M.available,
			S.app,
			S.playing,
			S.can_previous,
			S.can_next,
			S.can_toggle,
			S.artwork.as_ref().map_or("none".to_string(), |A| format!("{0}x{0} px, {1} bytes", A.size, A.bgra.len())),
		),
		None => println!("manager available: {}  a session exists: no", M.available),
	}

	println!("-- bluetooth (read once)");
	let B = bluetooth::read_once();
	println!("radio present: {}  power: {:?}  connected devices: {}", B.available, B.power, B.connected.len());

	println!("-- the follow functions that run while the panel is open (first callback; no command is sent)");
	{
		let (Tx, Rx) = channel();
		let Started = Instant::now();
		let Follow = media::subscribe(move |S| {
			let _ = Tx.send((S.available, S.session.as_ref().map(|X| X.app.clone())));
		});
		match Rx.recv_timeout(Duration::from_secs(5)) {
			Ok((Available, App)) => println!("media: first callback after {} ms: manager {}, a session exists: {}{}", Started.elapsed().as_millis(), Available, if App.is_some() { "yes" } else { "no" }, App.map(|A| format!(" ({A})")).unwrap_or_default()),
			Err(_) => println!("media: NO callback within 5 s"),
		}
		drop(Follow);

		let (Tx, Rx) = channel();
		let Started = Instant::now();
		let Sub = bluetooth::subscribe(move |S| {
			let _ = Tx.send(S.clone());
		});
		match Rx.recv_timeout(Duration::from_secs(5)) {
			Ok(S) => println!("bluetooth: first callback after {} ms: radio {}, {:?}, {} connected", Started.elapsed().as_millis(), S.available, S.power, S.connected.len()),
			Err(_) => println!("bluetooth: NO callback within 5 s"),
		}
		drop(Sub);

		let (Tx, Rx) = channel();
		let Started = Instant::now();
		let Br = brightness::open(move |S| {
			let _ = Tx.send(*S);
		});
		match Rx.recv_timeout(Duration::from_secs(5)) {
			Ok(S) => println!("brightness: first callback after {} ms: available {}, value {}", Started.elapsed().as_millis(), S.available, S.value),
			Err(_) => println!("brightness: NO callback within 5 s"),
		}
		drop(Br);

		let Sub = power::subscribe(|_| {});
		drop(Sub);
		println!("power: subscribed and unsubscribed");
		std::thread::sleep(Duration::from_millis(500));
	}

	println!("-- battery");
	let P = power::read();
	println!("{P:?}");

	println!("-- brightness (DDC/CI of the primary monitor, one read)");
	let Started = Instant::now();
	let Br = brightness::read_once();
	println!("available: {}  range {}..={}  value {}  fraction {:.2}  ({} ms)", Br.available, Br.min, Br.max, Br.value, Br.fraction(), Started.elapsed().as_millis());

}
