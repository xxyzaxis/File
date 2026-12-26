use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;

pub const ARG: &str = "--update-splash";

const ANIMATION: &[u8] = include_bytes!("../assets/splash.webp");

const GIVE_UP: Duration = Duration::from_secs(120);

struct Splash {
	frame: Option<Arc<RenderImage>>,
	old: Vec<Arc<RenderImage>>,
}

impl Render for Splash {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		for F in self.old.drain(..) {
			Cx.drop_image(F, Some(Window));
		}
		div()
			.size_full()
			.relative()
			.bg(rgb(0x0b0b0d))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.quit())
			.children(self.frame.clone().map(|F| img(F).size_full().object_fit(ObjectFit::Cover)))
			.child(
				div().absolute().left_0().right_0().bottom_0().h(px(4.)).bg(hsla(0., 0., 1., 0.08)).child(
					div()
						.absolute()
						.top_0()
						.bottom_0()
						.w(px(520.0f32 * 0.3))
						.bg(rgb(0x14b8a6u32))
						.with_animation("run", Animation::new(Duration::from_millis(1400)).repeat(), |D, T| D.left(px(-520.0f32 * 0.3 + T * 520.0f32 * 1.3))),
				),
			)

	}
}

fn play(Send: impl Fn(Arc<RenderImage>) -> bool) {

	use image::AnimationDecoder as _;
	loop {
		let Ok(Dec) = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(ANIMATION)) else { return };
		let mut Due = Instant::now();
		let mut Any = false;
		for F in Dec.into_frames() {
			let Ok(F) = F else { break };
			Any = true;
			let Delay = Duration::from(F.delay()).max(Duration::from_millis(15));
			let mut Buf = F.into_buffer();
			for Px in Buf.chunks_exact_mut(4) {
				Px.swap(0, 2);
			}
			let Now = Instant::now();
			if Due > Now {
				std::thread::sleep(Due - Now);
			}
			if !Send(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))) {
				return;
			}
			Due += Delay;
		}
		if !Any {
			return;
		}
	}

}

fn installed_exe() -> Option<PathBuf> {
	exe_from_args(std::env::args()).or_else(|| Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("foldwick").join("current").join("foldwick.exe")))
}

fn exe_from_args(Args: impl IntoIterator<Item = String>) -> Option<PathBuf> {
	Args.into_iter().find_map(|A| A.strip_prefix("--exe=").map(PathBuf::from)).filter(|P| !P.as_os_str().is_empty())
}

fn installed_windows() -> Vec<u32> {

	let Some(Exe) = installed_exe() else { return Vec::new() };
	fw_win::tasklist::processes_with_task_windows(&Exe)

}

pub fn run() {

	let Before = installed_windows();
	gpui_platform::application().run(move |Cx| {
		let Options = WindowOptions {
			window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(520.0f32), px(300.0f32)), Cx))),
			titlebar: None,
			focus: false,
			show: true,
			kind: WindowKind::PopUp,
			is_movable: false,
			is_resizable: false,
			is_minimizable: false,
			..Default::default()
		};
		let View = match Cx.open_window_sync(Options, |_, Cx| Cx.new(|_| Splash { frame: None, old: Vec::new() })) {
			Ok(w) => w,
			Err(E) => {
				log::warn!("update splash: {E:#}");
				Cx.quit();
				return;
			}
		};
		let (Tx, mut Rx) = futures::channel::mpsc::channel::<Arc<RenderImage>>(2);
		std::thread::Builder::new()
			.name("fw-update-splash".into())
			.spawn(move || {
				let Tx = std::sync::Mutex::new(Tx);
				play(|F| {
					let mut Tx = Tx.lock().unwrap_or_else(|E| E.into_inner());
					match Tx.try_send(F) {
						Ok(()) => true,
						Err(E) => !E.is_disconnected(),
					}
				})
			})
			.ok();
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some(F) = Rx.next().await {
				let IsOk = View
					.update(Cx, |V, _, Cx| {
						if let Some(Old) = V.frame.replace(F) {
							V.old.push(Old);
						}
						Cx.notify();
					})
					.is_ok();
				if !IsOk {
					break;
				}
			}
		})
		.detach();
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(GIVE_UP).await;
			log::warn!("update splash: no window of the updated app after {} s; closing", GIVE_UP.as_secs());
			let _ = Cx.update(|Cx| Cx.quit());
		})
		.detach();
		Cx.spawn(async move |Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(300)).await;
				let Before = Before.clone();
				let Done = Cx
					.background_executor()
					.spawn(async move { installed_windows().into_iter().any(|Pid| !Before.contains(&Pid)) })
					.await;
				if Done {
					Cx.background_executor().timer(Duration::from_millis(400)).await;
					let _ = Cx.update(|Cx| Cx.quit());
					break;
				}
			}
		})
		.detach();
	});

}

pub fn launch() -> Option<std::process::Child> {

	let Me = std::env::current_exe().ok()?;
	let Dir = std::env::temp_dir().join("foldwick-update");
	let _ = std::fs::create_dir_all(&Dir);
	let Copy = Dir.join("foldwick-update.exe");
	std::fs::copy(&Me, &Copy).ok()?;
	std::process::Command::new(&Copy)
		.arg(ARG)
		.arg(format!("--exe={}", Me.display()))
		.env("FOLDWICK_MULTI_INSTANCE", "1")
		.current_dir(std::env::temp_dir())
		.spawn()
		.ok()

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_splash_waits_for_the_exe_it_was_started_for() {

		let Args = ["x.exe", "--update-splash", r"--exe=D:\Tools\foldwick\current\foldwick.exe"].map(String::from);
		assert_eq!(super::exe_from_args(Args), Some(std::path::PathBuf::from(r"D:\Tools\foldwick\current\foldwick.exe")));
		assert_eq!(super::exe_from_args(["x.exe", "--update-splash"].map(String::from)), None);

	}

	#[test]
	fn animation_decodes() {

		use image::AnimationDecoder as _;
		let Dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(super::ANIMATION)).unwrap();
		let Frames: Vec<_> = Dec.into_frames().collect::<Result<_, _>>().unwrap();
		assert!(Frames.len() > 60, "{} frames", Frames.len());
		let F = &Frames[0];
		assert_eq!((F.buffer().width(), F.buffer().height()), (1040, 600));
		let Ms = std::time::Duration::from(F.delay()).as_millis();
		assert!((25..=40).contains(&Ms), "{Ms} ms a frame");

	}
}
