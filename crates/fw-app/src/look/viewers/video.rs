use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_player::{AudioSink, Player, PlayerState};

use super::rd_video;
use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::look::config::LookSettings;
use crate::t;

const HIDE_AFTER: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_millis(8);
const SCRUB_EVERY: Duration = Duration::from_millis(80);
const SEEK_HOLD: Duration = Duration::from_millis(800);

const MUSIC_WINDOW: (f32, f32) = (580.0, 356.0);

fn waveform(Path: &std::path::Path, N: usize) -> Option<Vec<f32>> {

	let Media = fw_player::open(Path).ok()?;
	let Dur = Media.duration();
	if !(Dur > 0.5) {
		return None;
	}
	let Total = (Dur * f64::from(4000u32)) as i64;
	let Step = (Total / N as i64).max(1);
	let Take = (Step as usize).clamp(64, 4000u32 as usize / 2);
	let mut Out = Vec::with_capacity(N);
	for I in 0..N {
		let V = Media.audio(I as i64 * Step, Take, 4000u32).ok()?;
		let Rms = if V.is_empty() { 0.0 } else { (V.iter().map(|X| X * X).sum::<f32>() / V.len() as f32).sqrt() };
		Out.push(Rms);
	}
	let Max = Out.iter().copied().fold(0.0f32, f32::max);
	if Max <= 0.0 {
		return None;
	}
	Some(Out.into_iter().map(|X| (X / Max).powf(0.8)).collect())

}

struct SeekDrag;

struct SeekGhost;

impl Render for SeekGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		Empty
	}
}

#[derive(Default)]
pub struct VideoViewer {
	view: Option<Entity<MediaView>>,
	opened: Option<Opened>,
}

fn video_window(Width: u32, Height: u32, Par: (u32, u32)) -> (f32, f32) {

	let Par = if Par.1 > 0 { Par.0 as f32 / Par.1 as f32 } else { 1.0 };
	((Width as f32 * Par).max(320.0), (Height as f32).max(180.0) + f32::from(crate::theme::TITLEBAR_H) + 48.0)

}

struct Opened(Kind, Prepared);

fn open_media(Path: &std::path::Path) -> Opened {

	if let Some((Url, Name)) = crate::look::stream::parse(Path) {
		let opened = fw_player::open_stream(&Url, &Name);
		let (Kind, Prepared) = match opened {
			Ok(Media) => match Media.info().video.clone() {
				Some(V) => {
					let Par = if V.par.1 > 0 { V.par.0 as f32 / V.par.1 as f32 } else { 1.0 };
					let mut P = Prepared::new(((V.width as f32 * Par).max(160.0), (V.height as f32).max(90.0)), Name);
					P.overlay_titlebar = true;
					P.drag_by_body = false;
					(Kind::Video(Media), P)
				}
				None => {
					let mut P = Prepared::new(MUSIC_WINDOW, Name);
					P.resizable = false;
					(Kind::Audio(Media), P)
				}
			},
			Err(E) => (Kind::Failed(format!("{E:#}")), Prepared::new((520.0, 220.0), Name)),
		};
		return Opened(Kind, Prepared);
	}
	let Name = super::file_name(Path);
	let opened = fw_player::open_abortable(Path, crate::look::window::load_abort(Path));
	let (Kind, Prepared) = match opened {
		Ok(Media) => match Media.info().video.clone() {
			Some(V) if too_heavy(V.width, V.height, V.frame_rate.as_f64()) && fw_win::preview_host::is_playable(Path) && fw_win::preview_host::mf_decodes(&V.codec) => {
				log::info!("look: {}x{} {} at {:.2} fps is past software decoding, Media Foundation (hardware)", V.width, V.height, V.codec, V.frame_rate.as_f64());
				let Par = if V.par.1 > 0 { V.par.0 as f32 / V.par.1 as f32 } else { 1.0 };
				let Dims = ((V.width as f32 * Par).max(1.0), (V.height as f32).max(1.0));
				(Kind::Mf(Some(Dims)), Prepared::new(video_window(V.width, V.height, V.par), Name))
			}
			Some(V) => {
				let Par = if V.par.1 > 0 { V.par.0 as f32 / V.par.1 as f32 } else { 1.0 };
				let Size = ((V.width as f32 * Par).max(160.0), (V.height as f32).max(90.0));
				let mut P = Prepared::new(Size, Name);
				P.overlay_titlebar = true;
				P.drag_by_body = false;
				(Kind::Video(Media), P)
			}
			None => {
				let mut P = Prepared::new(MUSIC_WINDOW, Name);
				P.resizable = false;
				(Kind::Audio(Media), P)
			}
		},
		Err(E) if fw_win::preview_host::is_playable(Path) => {
			log::info!("look: fw-player cannot open {}, Media Foundation: {E:#}", Path.display());
			match rd_video::probe(Path) {
				Some(P) => (Kind::Mf(Some((P.width as f32, P.height as f32))), Prepared::new(video_window(P.width, P.height, (1, 1)), Name)),
				None => (Kind::Mf(None), Prepared::new((960.0, 540.0), Name)),
			}
		}
		Err(E) => (Kind::Failed(format!("{E:#}")), Prepared::new((520.0, 220.0), Name)),
	};
	match Kind {
		Kind::Video(_) | Kind::Mf(_) if rd_video::enabled() => match rd_video::probe(Path) {
			Some(P) => {
				log::info!("look: rustdecoder route for {}: {} {}x{}", Path.display(), P.codec, P.width, P.height);
				let Size = video_window(P.width, P.height, (1, 1));
				Opened(Kind::Rd(Box::new(Kind), P), Prepared::new(Size, super::file_name(Path)))
			}
			None => {
				log::info!("look: rustdecoder does not take {}, current route", Path.display());
				Opened(Kind, Prepared)
			}
		},
		Kind => Opened(Kind, Prepared),
	}

}

impl Viewer for VideoViewer {
	fn name(&self) -> &'static str {
		"video"
	}
	fn priority(&self) -> i32 {
		-3
	}
	fn can_handle(&self, F: &Probe) -> bool {

		if F.ext == "ts" && !is_transport_stream(&F.head) {
			return false;
		}
		F.is_file() && (fw_player::can_open(&F.path) || fw_win::preview_host::is_playable(&F.path))

	}
	fn loader(&self) -> Option<fn(&Probe) -> crate::look::viewer::Loaded> {
		Some(|F| Box::new(open_media(&F.path)))
	}
	fn take_loaded(&mut self, Loaded: crate::look::viewer::Loaded) {
		self.opened = Loaded.downcast::<Opened>().ok().map(|O| *O);
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Opened(Kind, Prepared) = self.opened.take().unwrap_or_else(|| open_media(&F.path));
		let Path = F.path.clone();
		self.view = Some(Cx.new(|Cx| MediaView::new(Path, Kind, Cx)));
		Prepared

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

const SOFTWARE_PIXEL_RATE: f64 = 1920.0 * 1080.0 * 60.0 * 1.05;

fn too_heavy(Width: u32, Height: u32, Fps: f64) -> bool {

	let Fps = if Fps > 0.0 { Fps } else { 30.0 };
	Width as f64 * Height as f64 * Fps > SOFTWARE_PIXEL_RATE

}

#[cfg(test)]
mod heavy_tests {
	#[test]
	fn past_1080p60_goes_to_hardware() {

		assert!(!super::too_heavy(1920, 1080, 60000.0 / 1001.0));
		assert!(!super::too_heavy(1920, 1080, 60.0));
		assert!(super::too_heavy(3840, 2160, 24.0));
		assert!(super::too_heavy(2160, 3840, 60000.0 / 1001.0));
		assert!(super::too_heavy(2560, 1440, 60.0));
		assert!(!super::too_heavy(1280, 720, 0.0));

	}
}

fn windows_may_decode(Codec: &str, PixelFormat: &str) -> bool {
	!(Codec.starts_with("H.264") && PixelFormat.contains("4:4:4"))
}

#[cfg(test)]
mod windows_decode_tests {
	#[test]
	fn h264_444_is_not_handed_to_windows() {

		assert!(!super::windows_may_decode("H.264 (High 4:4:4)", "YUV 4:4:4 8-bit"));
		assert!(super::windows_may_decode("H.264 (High)", "YUV 4:2:0 8-bit"));
		assert!(super::windows_may_decode("H.264 (High 4:2:2)", "YUV 4:2:2 10-bit"));
		assert!(super::windows_may_decode("HEVC", "YUV 4:4:4 8-bit"));
		assert!(super::windows_may_decode("unknown", ""));

	}
}

pub(crate) fn is_transport_stream(Head: &[u8]) -> bool {

	let Synced = |Start: usize, Step: usize| (0..3).all(|K| Head.get(Start + K * Step) == Some(&0x47));
	Synced(0, 188) || Synced(4, 192)

}

enum Kind {
	Video(fw_player::Media),
	Audio(fw_player::Media),
	Mf(Option<(f32, f32)>),
	Rd(Box<Kind>, rd_video::Probe),
	Failed(String),
}

fn sink() -> Box<dyn AudioSink> {

	if std::env::var_os("FOLDWICK_MUTE").is_some() {
		return Box::new(fw_player::NullSink::new(48000, 2));
	}
	fw_player::wasapi_sink().unwrap_or_else(|E| {
		log::warn!("look audio: {E:#}");
		Box::new(fw_player::NullSink::new(48000, 2))
	})

}

fn clock(T: f64) -> String {

	let T = T.max(0.0) as u64;
	if T >= 3600 { format!("{}:{:02}:{:02}", T / 3600, T / 60 % 60, T % 60) } else { format!("{}:{:02}", T / 60, T % 60) }

}

fn bgra_image(W: u32, h: u32, Data: Vec<u8>) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(W, h, Data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub struct MediaView {
	path: PathBuf,
	video: bool,
	mf: bool,
	failed: Option<String>,
	player: Option<Player>,
	state: PlayerState,
	image: Option<Arc<RenderImage>>,
	previous: Option<Arc<RenderImage>>,
	shown_pts: f64,
	converting: bool,
	target: (u32, u32),
	volume: f32,
	muted: bool,
	looping: bool,
	controls: bool,
	hovered_controls: bool,
	bar: Rc<Cell<Option<Bounds<Pixels>>>>,
	area: Rc<Cell<Option<Bounds<Pixels>>>>,
	meta: Vec<(&'static str, String)>,
	cover: Option<Arc<RenderImage>>,
	wave: Arc<Vec<f32>>,
	lyrics: Vec<(f64, String)>,
	opened_at: Instant,
	first_frame_logged: bool,
	mf_rect: Option<[i32; 4]>,
	mf_owner: isize,
	dims: (f32, f32),
	mf_state: Option<fw_win::preview_host::MediaState>,
	rd_mode: bool,
	rd: Option<rd_video::RdVideo>,
	rd_fallback: Option<Kind>,
	rd_opening: bool,
	rd_rect: Option<[i32; 4]>,
	rd_state: Option<rd_video::WindowState>,
	want_fullscreen: bool,
	scrub: Option<f64>,
	scrub_sent: Option<(f64, Instant)>,
	scrub_resume: bool,
	seek_hold: Option<(f64, Instant)>,
	mf_wait: Duration,
	_hide: Option<Task<()>>,
	_tasks: Vec<Task<()>>,
}

impl MediaView {
	fn new(Path: PathBuf, Kind: Kind, Cx: &mut Context<Self>) -> Self {

		let S = Cx.global::<LookSettings>();
		let (Volume, Looping, Muted) = (S.look_volume.clamp(0.0, 1.0), S.look_loop, S.look_muted);
		let mut V = Self {
			path: Path.clone(),
			video: false,
			mf: false,
			failed: None,
			player: None,
			state: PlayerState::default(),
			image: None,
			previous: None,
			shown_pts: f64::NAN,
			converting: false,
			target: (0, 0),
			volume: Volume,
			muted: Muted,
			looping: Looping,
			controls: true,
			hovered_controls: false,
			bar: Default::default(),
			area: Default::default(),
			meta: Vec::new(),
			cover: None,
			wave: Arc::new(Vec::new()),
			lyrics: Vec::new(),
			opened_at: Instant::now(),
			first_frame_logged: false,
			mf_rect: None,
			mf_owner: 0,
			dims: (16.0, 9.0),
			mf_state: None,
			rd_mode: false,
			rd: None,
			rd_fallback: None,
			rd_opening: false,
			rd_rect: None,
			rd_state: None,
			want_fullscreen: false,
			scrub: None,
			scrub_sent: None,
			scrub_resume: false,
			seek_hold: None,
			mf_wait: if fw_win::drives::slow_to_read(&Path) { Duration::from_secs(20) } else { Duration::from_secs(2) },
			_hide: None,
			_tasks: Vec::new(),
		};
		V.start_kind(Kind, Cx);
		if !V.video && V.failed.is_none() {
			V.load_audio_info(Cx);
		}
		Cx.on_release(|V: &mut Self, Cx| {
			V.player = None;
			V.rd = None;
			if V.mf {
				fw_win::preview_host::detach_for_hide();
				fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
			}
			for Img in [V.image.take(), V.previous.take(), V.cover.take()].into_iter().flatten() {
				Cx.drop_image(Img, None);
			}
		})
		.detach();
		V.arm_hide(Cx);
		V

	}

	fn start_kind(&mut self, Kind: Kind, Cx: &mut Context<Self>) {
		match Kind {
			Kind::Video(Media) | Kind::Audio(Media) => {
				self.video = Media.info().has_video();
				if let Some(I) = Media.info().video.as_ref() {
					let Par = if I.par.1 > 0 { I.par.0 as f32 / I.par.1 as f32 } else { 1.0 };
					self.dims = ((I.width as f32 * Par).max(1.0), (I.height as f32).max(1.0));
				}
				if self.video {
					self.probe_first_frame(Media.clone(), Cx);
				}
				let (Volume, Looping) = (self.volume, self.looping);
				let mut P = Player::new(Media, sink());
				P.set_volume(Volume);
				P.set_mute(self.muted);
				P.set_loop(Looping);
				P.play();
				self.player = Some(P);
				self.tick(Cx);
			}
			Kind::Mf(Dims) => {
				if let Some(Dims) = Dims {
					self.dims = Dims;
				}
				self.video = true;
				self.start_mf(Cx);
			}
			Kind::Rd(Fallback, probe) => {
				self.rd_mode = true;
				self.video = true;
				self.controls = true;
				self.dims = (probe.width.max(1) as f32, probe.height.max(1) as f32);
				self.rd_fallback = Some(*Fallback);
			}
			Kind::Failed(E) => self.failed = Some(E),
		}
	}

	fn rd_open(&mut self, Owner: isize, Rect: [i32; 4], Cx: &mut Context<Self>) {

		self.rd_opening = true;
		let Path = self.path.clone();
		let S = rd_video::Settings { volume: self.volume, muted: self.muted, looping: self.looping };
		let Job = Cx.background_spawn(async move { rd_video::RdVideo::open(&Path, Owner, Rect, &S) });
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let R = Job.await;
			let _ = This.update(Cx, |V, Cx| V.rd_opened(R, Cx));
		}));

	}

	fn rd_opened(&mut self, R: Result<rd_video::RdVideo, String>, Cx: &mut Context<Self>) {

		self.rd_opening = false;
		match R {
			Ok(Rd) => {
				log::info!("look: rustdecoder opened {}", self.path.display());
				if let Some(Rect) = self.rd_rect {
					Rd.reposition(Rect);
				}
				self.rd = Some(Rd);
				self.poll_rd(Cx);
			}
			Err(E) => {
				log::info!("look: rustdecoder cannot play {}: {E}; falling back", self.path.display());
				self.rd_mode = false;
				self.rd_rect = None;
				if let Some(Kind) = self.rd_fallback.take() {
					self.opened_at = Instant::now();
					self.start_kind(Kind, Cx);
				}
			}
		}
		Cx.notify();

	}

	fn poll_rd(&mut self, Cx: &mut Context<Self>) {
		self._tasks.push(Cx.spawn(async move |This, Cx| loop {
			Cx.background_executor().timer(Duration::from_millis(80)).await;
			let Alive = This.update(Cx, |V, Cx| {
				let Some(Rd) = V.rd.as_ref() else { return false };
				let St = Rd.state();
				let Events = Rd.take_events();
				let Coarse = |S: &rd_video::WindowState| ((S.position * 10.0) as i64, S.playing, S.ended, (S.duration * 10.0) as i64);
				if V.rd_state.as_ref().is_none_or(|O| Coarse(O) != Coarse(&St)) {
					Cx.notify();
				}
				if St.video_size.0 > 0 && St.video_size.1 > 0 {
					let Shown = (St.video_size.0 as f32, St.video_size.1 as f32);
					if Shown != V.dims {
						V.dims = Shown;
						Cx.notify();
					}
				}
				V.rd_state = Some(St);
				for E in Events {
					match E {
						rd_video::WindowEvent::Click => V.toggle_play(Cx),
						rd_video::WindowEvent::DoubleClick => {
							V.toggle_play(Cx);
							V.want_fullscreen = true;
							Cx.notify();
						}
						rd_video::WindowEvent::Wheel(D) => {
							V.set_volume(V.volume + 0.04 * D as f32 / 120.0, Cx);
							V.show_controls(Cx);
						}
						rd_video::WindowEvent::MouseMove => V.show_controls(Cx),
						rd_video::WindowEvent::Leave => V.arm_hide(Cx),
						rd_video::WindowEvent::Closed => {}
					}
				}
				true
			});
			if !Alive.unwrap_or(false) {
				break;
			}
		}));
	}

	fn probe_first_frame(&mut self, Media: fw_player::Media, Cx: &mut Context<Self>) {

		let WindowsMay = Media.info().video.as_ref().is_none_or(|I| windows_may_decode(&I.codec, &I.pixel_format));
		let probe = Cx.background_spawn(async move { Media.frame_at(0.0).err().map(|E| format!("{E:#}")) });
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let Some(Failure) = probe.await else { return };
			let _ = This.update(Cx, |V, Cx| {
				V.player = None;
				if !WindowsMay {
					log::info!("look: neither FilmCraft nor Windows decodes {}: {Failure}", V.path.display());
					V.failed = Some(t!("Bu biçim desteklenmiyor (ne FilmCraft ne de Windows çözebildi)").to_string());
				} else if fw_win::preview_host::is_playable(&V.path) {
					log::info!("look: fw-player cannot decode {}, Media Foundation: {Failure}", V.path.display());
					V.opened_at = Instant::now();
					V.start_mf(Cx);
				} else {
					V.failed = Some(Failure);
				}
				Cx.notify();
			});
		}));

	}

	fn load_audio_info(&mut self, Cx: &mut Context<Self>) {

		let P = self.path.clone();
		let Work = Cx.background_spawn(async move {
			let Meta = fw_win::props::media_props(&P);
			let Lyrics = crate::look::lyrics::sidecar(&P).unwrap_or_default();
			(Meta, Lyrics)
		});
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let (Meta, Lyrics) = Work.await;
			if std::env::var_os("FOLDWICK_LOOK_TRACE").is_some() {
				eprintln!("look: ses bilgisi {Meta:?}, {} söz satırı", Lyrics.len());
			}
			let _ = This.update(Cx, |V, Cx| {
				V.meta = Meta;
				V.lyrics = Lyrics;
				Cx.notify();
			});
		}));
		let P = self.path.clone();
		let Art = Cx.background_spawn(async move {
			let Cover = fw_win::thumbs::picture_only(&P, 400);
			let Wave = waveform(&P, 150usize);
			(Cover, Wave)
		});
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let (Cover, Wave) = Art.await;
			let _ = This.update(Cx, |V, Cx| {
				if let Some(C) = Cover.as_ref().and_then(crate::image_cache::to_render_image) {
					V.cover = Some(C);
				}
				if let Some(W) = Wave {
					V.wave = Arc::new(W);
				}
				Cx.notify();
			});
		}));

	}

	fn tick(&mut self, Cx: &mut Context<Self>) {
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let mut Wait = TICK;
			loop {
				Cx.background_executor().timer(Wait).await;
				let Job = This.update(Cx, |V, Cx| {
					let P = V.player.as_ref()?;
					let St = P.state();
					Wait = if St.playing { TICK } else { std::time::Duration::from_millis(33) };
					let Coarse = |S: &PlayerState| ((S.position * 10.0) as i64, S.playing, S.ended, (S.duration * 10.0) as i64);
					if Coarse(&St) != Coarse(&V.state) {
						Cx.notify();
					}
					V.state = St;
					if !V.video || V.converting || V.target.0 == 0 {
						return None;
					}
					let F = P.current_frame()?;
					if F.pts == V.shown_pts {
						return None;
					}
					V.converting = true;
					Some((F, V.target))
				});
				let Ok(Job) = Job else { break };
				let Some((Frame, (W, h))) = Job else { continue };
				let Pts = Frame.pts;
				let Data = Cx.background_spawn(async move { fw_player::to_bgra(&Frame, W, h) }).await;
				let Img = bgra_image(W, h, Data);
				if This
					.update(Cx, |V, Cx| {
						V.converting = false;
						V.shown_pts = Pts;
						if let Some(Old) = V.previous.take() {
							Cx.drop_image(Old, None);
						}
						V.previous = std::mem::replace(&mut V.image, Img);
						if !V.first_frame_logged {
							V.first_frame_logged = true;
							crate::look::trace::mark("ilk video karesi");
						}
						Cx.notify();
					})
					.is_err()
				{
					break;
				}
			}
		}));
	}

	fn start_mf(&mut self, Cx: &mut Context<Self>) {

		self.mf = true;
		self.controls = true;
		self.push_mf_sound();
		let (Tx, mut Rx) = futures::channel::mpsc::unbounded();
		fw_win::preview_host::set_media_events(move |E| {
			let _ = Tx.unbounded_send(E);
		});
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			use fw_win::preview_host::MediaEvent;
			while let Some(E) = Rx.next().await {
				let Alive = This.update(Cx, |V, Cx| {
					match E {
						MediaEvent::Playing(Playing) => {
							if let Some(S) = &mut V.mf_state {
								S.playing = Playing;
							}
						}
						MediaEvent::DoubleClick => V.want_fullscreen = true,
					}
					Cx.notify();
				});
				if Alive.is_err() {
					break;
				}
			}
		}));
		self.poll_mf(Cx);

	}

	fn poll_mf(&mut self, Cx: &mut Context<Self>) {
		self._tasks.push(Cx.spawn(async move |This, Cx| loop {
			Cx.background_executor().timer(Duration::from_millis(250)).await;
			let (Tx, Rx) = futures::channel::oneshot::channel();
			fw_win::sta::run_preview(move |_| {
				let _ = Tx.send(fw_win::preview_host::media_state());
			});
			let St = Rx.await.ok().flatten();
			let Gone = This.update(Cx, |V, Cx| {
				V.mf_state = St;
				if V.failed.is_none() && V.opened_at.elapsed() > V.mf_wait && St.is_none_or(|S| S.duration <= 0.0) {
					V.failed = Some(t!("Bu biçim desteklenmiyor (ne FilmCraft ne de Windows çözebildi)").to_string());
					V.mf = false;
					V.video = false;
					fw_win::preview_host::detach_for_hide();
					fw_win::sta::run_preview(|_| fw_win::preview_host::hide());
				}
				Cx.notify();
				V.failed.is_some()
			});
			if Gone.unwrap_or(true) {
				break;
			}
		}));
	}

	fn arm_hide(&mut self, Cx: &mut Context<Self>) {
		self._hide = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(HIDE_AFTER).await;
			let _ = This.update(Cx, |V, Cx| {
				if !V.hovered_controls && V.scrub.is_none() && V.video && !V.mf {
					V.controls = false;
					Cx.notify();
				}
			});
		}));
	}

	fn show_controls(&mut self, Cx: &mut Context<Self>) {

		if !self.controls {
			self.controls = true;
			Cx.notify();
		}
		self.arm_hide(Cx);

	}

	fn toggle_play(&mut self, Cx: &mut Context<Self>) {

		if self.rd_mode {
			if let Some(Rd) = &self.rd {
				Rd.toggle();
			}
			return;
		}
		if self.mf {
			fw_win::sta::run_preview(|_| {
				fw_win::preview_host::media_toggle();
			});
			return;
		}
		if let Some(P) = &mut self.player {
			if P.state().playing {
				P.pause();
			} else {
				P.play();
			}
		}
		Cx.notify();

	}

	fn scrub_to(&mut self, F: f64, Cx: &mut Context<Self>) {

		let F = F.clamp(0.0, 1.0);
		if self.scrub.is_none() {
			self.scrub_sent = None;
			self.scrub_resume = false;
			if let Some(P) = self.player.as_mut().filter(|P| P.state().playing) {
				P.pause();
				self.scrub_resume = true;
			}
		}
		self.scrub = Some(F);
		if self.scrub_sent.is_none_or(|(_, At)| At.elapsed() >= SCRUB_EVERY) {
			self.scrub_sent = Some((F, Instant::now()));
			self.seek_fraction(F);
		}
		self.show_controls(Cx);
		Cx.notify();

	}

	fn end_scrub(&mut self, Cx: &mut Context<Self>) {

		let Some(F) = self.scrub.take() else { return };
		if self.scrub_sent.take().is_none_or(|(Sent, _)| Sent != F) {
			self.seek_fraction(F);
		}
		if std::mem::take(&mut self.scrub_resume) {
			if let Some(P) = &mut self.player {
				P.play();
			}
		}
		self.arm_hide(Cx);
		Cx.notify();

	}

	fn seek_fraction(&mut self, F: f64) {

		let F = F.clamp(0.0, 1.0);
		self.seek_hold = Some((F, Instant::now()));
		if self.rd_mode {
			if let Some(Rd) = &self.rd {
				Rd.seek_fraction(F);
			}
		} else if self.mf {
			fw_win::sta::run_preview(move |_| fw_win::preview_host::media_seek(F));
		} else if let Some(P) = &mut self.player {
			let D = P.state().duration;
			P.seek(F * D);
		}

	}

	fn push_mf_sound(&self) {
		if self.mf {
			let (V, M) = (self.volume, self.muted);
			fw_win::sta::run_preview(move |_| fw_win::preview_host::media_set_sound(V, M));
		}
	}

	fn set_volume(&mut self, V: f32, Cx: &mut Context<Self>) {

		self.volume = V.clamp(0.0, 1.0);
		if let Some(P) = &mut self.player {
			P.set_volume(self.volume);
		}
		if let Some(Rd) = &self.rd {
			Rd.set_volume(self.volume);
		}
		self.push_mf_sound();
		crate::look::config::update(Cx, |S| S.look_volume = self.volume);
		Cx.notify();

	}

	fn render_controls(&self, LightText: bool, Cx: &mut Context<Self>) -> AnyElement {

		let (Playing, Pos, Dur) = if self.rd_mode {
			self.rd_state.as_ref().map_or((false, 0.0, 0.0), |S| (S.playing, S.position, S.duration))
		} else if self.mf {
			self.mf_state.map_or((false, 0.0, 0.0), |S| (S.playing, S.position, S.duration))
		} else {
			(self.state.playing, self.state.position, self.state.duration)
		};
		let Reported = if Dur > 0.0 { (Pos / Dur).clamp(0.0, 1.0) } else { 0.0 };
		let Held = self.seek_hold.filter(|(F, At)| At.elapsed() < SEEK_HOLD && (Reported - F).abs() > 0.01).map(|(F, _)| F);
		let Shown = self.scrub.or(Held).unwrap_or(Reported);
		let Pos = if self.scrub.is_some() || Held.is_some() { Shown * Dur } else { Pos };
		let Frac = Shown as f32;
		let Scrubbing = self.scrub.is_some();
		let Playing = Playing || self.scrub_resume;
		let Fg: Hsla = if LightText { white().into() } else { rgb(0x1a1a1a).into() };
		let Track: Hsla = if LightText { hsla(0., 0., 1., 0.3) } else { hsla(0., 0., 0., 0.2) };
		let Accent = Cx.global::<fw_ui::Theme>().accent;
		let Bar = self.bar.clone();
		let Btn = |Id: &'static str, icon: L, Active: bool| {
			div()
				.id(Id)
				.size(px(30.))
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(6.))
				.when(Active, |D| D.bg(hsla(0., 0., 1., 0.18)))
				.hover(|S| S.bg(hsla(0., 0., 1., 0.12)))
				.child(Icon::new(icon).size(icon::MD).text_color(Fg))
		};
		h_flex()
			.id("look-media-controls")
			.w_full()
			.gap_2()
			.px_3()
			.py_2()
			.items_center()
			.text_color(Fg)
			.text_xs()
			.on_hover(Cx.listener(|V, h: &bool, _, _| V.hovered_controls = *h))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.child(Btn("media-play", if Playing { L::Pause } else { L::Play }, false).on_click(Cx.listener(|V, _, _, Cx| V.toggle_play(Cx))))
			.child(div().w(px(84.)).flex_shrink_0().child(format!("{} / {}", clock(Pos), clock(Dur))))
			.child(
				div()
					.id("media-seek")
					.flex_1()
					.h(px(18.))
					.flex()
					.items_center()
					.cursor_pointer()
					.child({
						let Bar = Bar.clone();
						canvas(move |B, _, _| Bar.set(Some(B)), |_, _, _, _| {}).absolute().size_full()
					})
					.group("media-seek")
					.child(
						div()
							.relative()
							.w_full()
							.h(px(4.))
							.rounded(px(2.))
							.bg(Track)
							.child(div().h_full().w(relative(Frac)).rounded(px(2.)).bg(Accent))
							.child(
								div()
									.absolute()
									.top(px(-4.))
									.left(relative(Frac))
									.ml(px(-6.))
									.size(px(12.))
									.rounded_full()
									.bg(Fg)
									.when(!Scrubbing, |D| D.opacity(0.).group_hover("media-seek", |S| S.opacity(1.))),
							),
					)
					.on_mouse_down(MouseButton::Left, Cx.listener(move |V, Ev: &MouseDownEvent, _, Cx| {
						if let Some(B) = Bar.get() {
							V.scrub_to((f32::from(Ev.position.x - B.origin.x) / f32::from(B.size.width).max(1.0)) as f64, Cx);
						}
						Cx.stop_propagation();
					}))
					.on_drag(SeekDrag, |_, _, _, Cx| Cx.new(|_| SeekGhost))
					.on_drag_move(Cx.listener(|V, Ev: &DragMoveEvent<SeekDrag>, _, Cx| {
						if V.scrub.is_none() {
							return;
						}
						if Ev.event.pressed_button != Some(MouseButton::Left) {
							V.end_scrub(Cx);
							return;
						}
						let B = Ev.bounds;
						V.scrub_to((f32::from(Ev.event.position.x - B.origin.x) / f32::from(B.size.width).max(1.0)) as f64, Cx);
					}))
					.on_mouse_up(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, Cx| V.end_scrub(Cx)))
					.on_mouse_up_out(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, Cx| V.end_scrub(Cx))),
			)
			.when(!self.mf, |D| {
				D.child(Btn("media-loop", L::RotateCw, self.looping).on_click(Cx.listener(|V, _, _, Cx| {
					V.looping = !V.looping;
					if let Some(P) = &mut V.player {
						P.set_loop(V.looping);
					}
					if let Some(Rd) = &V.rd {
						Rd.set_looping(V.looping);
					}
					let On = V.looping;
					crate::look::config::update(Cx, |S| S.look_loop = On);
					Cx.notify();
				})))
			})
			.child(Btn("media-mute", if self.muted { L::Minus } else { L::Music }, self.muted).on_click(Cx.listener(|V, _, _, Cx| {
				V.muted = !V.muted;
				let M = V.muted;
				if let Some(P) = &mut V.player {
					P.set_mute(M);
				}
				if let Some(Rd) = &V.rd {
					Rd.set_muted(M);
				}
				V.push_mf_sound();
				Cx.notify();
			})))
			.child(div().w(px(34.)).text_right().child(format!("{:.0}%", self.volume * 100.0)))
			.into_any_element()

	}
}

impl Render for MediaView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = crate::theme::Palette::for_window(Window);
		if let Some(E) = &self.failed {
			return v_flex()
				.size_full()
				.items_center()
				.justify_center()
				.gap_2()
				.p_4()
				.child(div().text_color(P.text).child(t!("Bu dosya oynatılamıyor")))
				.child(div().text_xs().text_color(P.text_secondary).child(E.clone()))
				.into_any_element();
		}
		if !self.video {
			return self.render_audio(Window, Cx);
		}
		let (Ox, Oy, Aw, Ah) = match self.area.get() {
			Some(B) => (f32::from(B.origin.x), f32::from(B.origin.y), f32::from(B.size.width), f32::from(B.size.height)),
			None => {
				let V = Window.viewport_size();
				(0.0, 0.0, f32::from(V.width), f32::from(V.height))
			}
		};
		let (Vw, Vh) = self.dims;
		let S = (Aw / Vw).min(Ah / Vh);
		let (Dw, Dh) = ((Vw * S).floor(), (Vh * S).floor());
		let Scale = Window.scale_factor();
		let K = ((Vw / (Dw * Scale)).min(Vh / (Dh * Scale))).min(1.0);
		self.target = (((Dw * Scale * K) as u32).max(2), ((Dh * Scale * K) as u32).max(2));
		let Controls = self.controls || self.mf;
		if std::mem::take(&mut self.want_fullscreen) {
			Window.toggle_fullscreen();
		}
		let mut Root = div()
			.id("look-media")
			.relative()
			.size_full()
			.bg(black())
			.on_mouse_move(Cx.listener(|V, Ev: &MouseMoveEvent, _, Cx| {
				if V.scrub.is_some() && Ev.pressed_button != Some(MouseButton::Left) {
					V.end_scrub(Cx);
				}
				V.show_controls(Cx);
			}))
			.on_scroll(Cx.listener(|V, Ev: &ScrollEvent, _, Cx| {
				let Dy = match Ev.delta {
					ScrollDelta::Pixels(P) => f32::from(P.y) / 100.0,
					ScrollDelta::Lines(L) => L.y / 3.0,
				};
				V.set_volume(V.volume + 0.04 * Dy, Cx);
				V.show_controls(Cx);
			}))
			.on_mouse_down(MouseButton::Left, Cx.listener(|V, Ev: &MouseDownEvent, Window, Cx| {
				V.toggle_play(Cx);
				if Ev.click_count % 2 == 0 {
					Window.toggle_fullscreen();
				}
			}));
		let (Wx, Wy) = (f32::from(Window.bounds().origin.x) + Ox, f32::from(Window.bounds().origin.y) + Oy);
		let Rect = [
			((Wx + (Aw - Dw) / 2.0) * Scale) as i32,
			((Wy + (Ah - 48.0 - Dh.min(Ah - 48.0)) / 2.0) * Scale) as i32,
			((Wx + (Aw + Dw) / 2.0) * Scale) as i32,
			((Wy + (Ah - 48.0 + Dh.min(Ah - 48.0)) / 2.0) * Scale) as i32,
		];
		let Area = self.area.clone();
		Root = Root.child(
			canvas(
				move |B, Window, _| {
					if Area.get() != Some(B) {
						Area.set(Some(B));
						Window.refresh();
					}
				},
				|_, _, _, _| {},
			)
			.absolute()
			.size_full(),
		);
		if self.rd_mode {
			if self.rd_rect != Some(Rect) {
				self.rd_rect = Some(Rect);
				if let Some(Rd) = &self.rd {
					Rd.reposition(Rect);
				} else if !self.rd_opening && self.rd_fallback.is_some() {
					let Owner = crate::look::window::hwnd_of(Window);
					self.rd_open(Owner, Rect, Cx);
				}
			}
		} else if self.mf {
			if self.mf_rect != Some(Rect) {
				let First = self.mf_rect.is_none();
				self.mf_rect = Some(Rect);
				let Owner = crate::look::window::hwnd_of(Window);
				self.mf_owner = Owner;
				let Path = self.path.clone();
				#[cfg(windows)]
				let R = windows::Win32::Foundation::RECT { left: Rect[0], top: Rect[1], right: Rect[2], bottom: Rect[3] };
				#[cfg(not(windows))]
				let R = Rect;
				if First {
					fw_win::preview_host::begin_show(Owner);
				}
				fw_win::sta::run_preview(move |_| {
					if First {
						fw_win::preview_host::media_play(Owner, &Path, Some(R));
					} else {
						fw_win::preview_host::media_reposition(R);
					}
				});
			}
		} else if let Some(Img) = self.image.clone() {
			Root = Root.child(
				gpui::img(Img)
					.absolute()
					.left(px(((Aw - Dw) / 2.0).floor()))
					.top(px(((Ah - Dh) / 2.0).floor()))
					.w(px(Dw))
					.h(px(Dh))
					.object_fit(ObjectFit::Fill),
			);
		}
		if Controls {
			Root = Root.child(
				div()
					.absolute()
					.left_0()
					.right_0()
					.bottom_0()
					.bg(linear_gradient(0., linear_color_stop(hsla(0., 0., 0., 0.7), 0.), linear_color_stop(hsla(0., 0., 0., 0.0), 1.)))
					.pt_6()
					.child(self.render_controls(true, Cx)),
			);
		}
		Root.into_any_element()

	}
}

impl MediaView {
	fn render_audio(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let Lyric = crate::look::lyrics::line_at(&self.lyrics, self.state.position).map(str::to_string);
		let Cover = self.cover.clone();
		self.render_audio_inner(Cover, Window, Cx, Lyric)

	}

	fn render_audio_inner(&mut self, Cover: Option<Arc<RenderImage>>, Window: &mut Window, Cx: &mut Context<Self>, Lyric: Option<String>) -> AnyElement {

		let P = crate::theme::Palette::for_window(Window);
		let Accent = P.accent;
		let Field = |K: &str| self.meta.iter().find(|(L, _)| *L == K).map(|(_, V)| V.clone()).filter(|V| !V.trim().is_empty());
		let Title = Field("Başlık").unwrap_or_else(|| {
			let N = super::file_name(&self.path);
			std::path::Path::new(&N).file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or(N)
		});
		let Artist = Field("Sanatçı");
		let Album = Field("Albüm");
		let Art = div()
			.size(px(132.))
			.flex_shrink_0()
			.rounded(px(10.))
			.overflow_hidden()
			.flex()
			.items_center()
			.justify_center()
			.map(|D| match Cover {
				Some(C) => D.child(gpui::img(C).size_full().object_fit(ObjectFit::Cover)).into_any_element(),
				None => D
					.bg(Accent.opacity(0.16))
					.border_1()
					.border_color(Accent.opacity(0.28))
					.child(Icon::new(L::Music).size(px(48.)).text_color(Accent))
					.into_any_element(),
			});
		let Head = h_flex()
			.gap_4()
			.items_center()
			.child(Art)
			.child(
				v_flex()
					.flex_1()
					.min_w_0()
					.gap_1()
					.map(|D| {
						let T = div().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(P.text).overflow_hidden();
						if Title.contains(char::is_whitespace) { D.child(T.line_clamp(2).child(Title)) } else { D.child(T.truncate().child(Title)) }
					})
					.when_some(Artist, |D, A| D.child(div().text_sm().text_color(P.text_secondary).truncate().child(A)))
					.when_some(Album, |D, A| D.child(div().text_xs().text_color(P.text_tertiary).truncate().child(A)))
					.when_some(Lyric, |D, L| D.child(div().pt_2().text_sm().text_color(Accent).child(L))),
			);
		v_flex().size_full().px_5().pt_4().pb_3().gap_3().child(Head).child(div().flex_1()).child(self.render_music_transport(&P, Accent, Cx)).into_any_element()

	}

	fn play_state(&self) -> (bool, f64, f64) {
		if self.rd_mode {
			self.rd_state.as_ref().map_or((false, 0.0, 0.0), |S| (S.playing, S.position, S.duration))
		} else if self.mf {
			self.mf_state.map_or((false, 0.0, 0.0), |S| (S.playing, S.position, S.duration))
		} else {
			(self.state.playing, self.state.position, self.state.duration)
		}
	}

	fn render_music_transport(&self, P: &crate::theme::Palette, Accent: Hsla, Cx: &mut Context<Self>) -> AnyElement {

		let (Playing, Pos, Dur) = self.play_state();
		let Reported = if Dur > 0.0 { (Pos / Dur).clamp(0.0, 1.0) } else { 0.0 };
		let Held = self.seek_hold.filter(|(F, At)| At.elapsed() < SEEK_HOLD && (Reported - F).abs() > 0.01).map(|(F, _)| F);
		let Shown = self.scrub.or(Held).unwrap_or(Reported);
		let Pos = if self.scrub.is_some() || Held.is_some() { Shown * Dur } else { Pos };
		let Playing = Playing || self.scrub_resume;
		let Bar = self.bar.clone();
		let Rest = P.text.opacity(0.22);
		let Line: AnyElement = if self.wave.is_empty() {
			div().w_full().h(px(4.)).rounded_full().bg(Rest).child(div().h_full().w(relative(Shown as f32)).rounded_full().bg(Accent)).into_any_element()
		} else {
			let N = self.wave.len();
			let mut Row = h_flex().size_full().items_center().gap(px(2.));
			for (I, &A) in self.wave.iter().enumerate() {
				let Played = (I as f64 + 0.5) / N as f64 <= Shown;
				Row = Row.child(div().flex_1().h(relative(0.12 + 0.88 * A)).rounded_full().bg(if Played { Accent } else { Rest }));
			}
			Row.into_any_element()
		};
		let Timeline = div()
			.id("music-seek")
			.w_full()
			.h(px(44.))
			.flex()
			.items_center()
			.cursor_pointer()
			.child({
				let Bar = Bar.clone();
				canvas(move |B, _, _| Bar.set(Some(B)), |_, _, _, _| {}).absolute().size_full()
			})
			.child(Line)
			.on_mouse_down(MouseButton::Left, Cx.listener(move |V, Ev: &MouseDownEvent, _, Cx| {
				if let Some(B) = Bar.get() {
					V.scrub_to((f32::from(Ev.position.x - B.origin.x) / f32::from(B.size.width).max(1.0)) as f64, Cx);
				}
				Cx.stop_propagation();
			}))
			.on_drag(SeekDrag, |_, _, _, Cx| Cx.new(|_| SeekGhost))
			.on_drag_move(Cx.listener(|V, Ev: &DragMoveEvent<SeekDrag>, _, Cx| {
				if V.scrub.is_none() {
					return;
				}
				if Ev.event.pressed_button != Some(MouseButton::Left) {
					V.end_scrub(Cx);
					return;
				}
				let B = Ev.bounds;
				V.scrub_to((f32::from(Ev.event.position.x - B.origin.x) / f32::from(B.size.width).max(1.0)) as f64, Cx);
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, Cx| V.end_scrub(Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, Cx| V.end_scrub(Cx)));
		let Hover = P.hover;
		let Quiet = P.text_secondary;
		let Small = move |Id: &'static str, icon: L, On: bool| {
			div()
				.id(Id)
				.size(px(32.))
				.flex()
				.items_center()
				.justify_center()
				.rounded_full()
				.cursor_pointer()
				.when(On, |D| D.bg(Accent.opacity(0.16)))
				.hover(move |S| S.bg(Hover))
				.child(Icon::new(icon).size(icon::MD).text_color(if On { Accent } else { Quiet }))
		};
		let Play = div()
			.id("music-play")
			.size(px(46.))
			.flex()
			.items_center()
			.justify_center()
			.rounded_full()
			.cursor_pointer()
			.bg(Accent)
			.hover(|S| S.opacity(0.9))
			.child(Icon::new(if Playing { L::Pause } else { L::Play }).size(icon::XL).text_color(white()))
			.on_click(Cx.listener(|V, _, _, Cx| V.toggle_play(Cx)));
		let Volume = self.volume;
		let VolBar: Rc<Cell<Option<Bounds<Pixels>>>> = Default::default();
		let Vb = VolBar.clone();
		let VolumeRow = h_flex()
			.gap_2()
			.items_center()
			.child(Small("music-mute", if self.muted || Volume == 0.0 { L::VolumeX } else { L::Volume2 }, self.muted).on_click(Cx.listener(|V, _, _, Cx| {
				V.muted = !V.muted;
				let M = V.muted;
				if let Some(P) = &mut V.player {
					P.set_mute(M);
				}
				if let Some(Rd) = &V.rd {
					Rd.set_muted(M);
				}
				Cx.notify();
			})))
			.child(
				div()
					.id("music-volume")
					.relative()
					.w(px(84.))
					.h(px(20.))
					.flex()
					.items_center()
					.cursor_pointer()
					.child(canvas(move |B, _, _| Vb.set(Some(B)), |_, _, _, _| {}).absolute().size_full())
					.child(div().w_full().h(px(4.)).rounded_full().bg(Rest).child(div().h_full().w(relative(Volume)).rounded_full().bg(if self.muted { P.text_tertiary } else { Quiet })))
					.on_mouse_down(MouseButton::Left, Cx.listener(move |V, Ev: &MouseDownEvent, _, Cx| {
						if let Some(B) = VolBar.get() {
							V.set_volume(f32::from(Ev.position.x - B.origin.x) / f32::from(B.size.width).max(1.0), Cx);
						}
						Cx.stop_propagation();
					})),
			);
		v_flex()
			.id("look-music-transport")
			.w_full()
			.gap_1()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.child(Timeline)
			.child(h_flex().text_xs().text_color(P.text_tertiary).child(clock(Pos)).child(div().flex_1()).child(clock(Dur)))
			.child(
				h_flex()
					.pt_1()
					.items_center()
					.child(h_flex().flex_1().child(Small("music-loop", L::Repeat, self.looping).on_click(Cx.listener(|V, _, _, Cx| {
						V.looping = !V.looping;
						if let Some(P) = &mut V.player {
							P.set_loop(V.looping);
						}
						if let Some(Rd) = &V.rd {
							Rd.set_looping(V.looping);
						}
						let On = V.looping;
						crate::look::config::update(Cx, |S| S.look_loop = On);
						Cx.notify();
					}))))
					.child(
						h_flex()
							.gap_3()
							.items_center()
							.child(Small("music-back", L::RotateCcw, false).on_click(Cx.listener(|V, _, _, Cx| V.jump_by(-10.0, Cx))))
							.child(Play)
							.child(Small("music-fwd", L::RotateCw, false).on_click(Cx.listener(|V, _, _, Cx| V.jump_by(10.0, Cx)))),
					)
					.child(h_flex().flex_1().justify_end().child(VolumeRow)),
			)
			.into_any_element()

	}

	fn jump_by(&mut self, By: f64, Cx: &mut Context<Self>) {

		let (_, Pos, Dur) = self.play_state();
		if Dur > 0.0 {
			self.seek_fraction(((Pos + By) / Dur).clamp(0.0, 1.0));
			Cx.notify();
		}

	}
}
