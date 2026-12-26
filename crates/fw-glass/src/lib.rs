#![allow(unsafe_op_in_unsafe_fn)]

mod capture;
#[doc(hidden)]
pub mod check;
mod cover;
mod crossproc;
mod engine;
mod geom;
mod gpu;
mod lens;
mod luma;
mod rest;
mod retry;
mod reveal;
mod spring;
#[cfg(test)]
mod lens_tests;
#[cfg(test)]
mod look_tests;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod tests;
mod watch;
mod wgc;

#[cfg(test)]
pub(crate) static TEST_QUIET: std::sync::Mutex<()> = std::sync::Mutex::new(());

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};

use crossbeam_channel::Sender;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
	GetWindowDisplayAffinity, GetWindowThreadProcessId, IsWindow, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

pub use reveal::{RevealGuard, reveal_for_capture};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlassState {
	Off,
	Starting,
	Running,
	Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
	pub opacity: f32,
	pub dy: f32,
	pub blur: f32,
}

impl Shadow {
	pub const SOFT: Shadow = Shadow { opacity: 0.26, dy: 4.0, blur: 22.0 };

	pub fn sanitized(self) -> Option<Shadow> {

		let IsOk = self.opacity.is_finite() && self.dy.is_finite() && self.blur.is_finite();
		(IsOk && self.opacity > 0.0 && self.blur > 0.0).then_some(Shadow { opacity: self.opacity.min(1.0), ..self })

	}

	pub fn alpha(&self, D: f32) -> f32 {

		let T = (D / self.blur.max(0.01)).clamp(0.0, 1.0);
		self.opacity * (1.0 - T * T * (3.0 - 2.0 * T))

	}

	pub fn reach(&self) -> f32 {
		self.blur + self.dy.abs()
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassOptions {
	pub dark: bool,
	pub radius_px: Option<f32>,
	pub cut_corners: bool,
	pub shape: Option<[f32; 4]>,
	pub shadow: Option<Shadow>,
	pub notch_ear: Option<[f32; 2]>,
}

impl GlassOptions {
	pub const fn window(Dark: bool) -> GlassOptions {
		GlassOptions { dark: Dark, radius_px: None, cut_corners: false, shape: None, shadow: None, notch_ear: None }
	}

	pub fn sanitized(self) -> GlassOptions {

		let RadiusPx = match self.radius_px {
			Some(R) if !R.is_finite() => None,
			Some(R) => Some(R.max(0.0)),
			None => None,
		};
		let Shape = self.shape.map(|S| if S.iter().all(|V| V.is_finite()) { [S[0], S[1], S[2].max(0.0), S[3].max(0.0)] } else { [0.0; 4] });
		let Shadow = self.shadow.and_then(Shadow::sanitized);
		let NotchEar = self.notch_ear.and_then(|E| {
			if E[0].is_finite() && E[1].is_finite() && E[0] > 1.0 { Some([E[0], E[1]]) } else { None }
		});
		GlassOptions { radius_px: RadiusPx, shape: Shape, shadow: Shadow, notch_ear: NotchEar, ..self }

	}

	pub(crate) fn only_the_shape_differs(&self, New: &GlassOptions) -> bool {
		self.dark == New.dark && self.radius_px == New.radius_px && self.cut_corners == New.cut_corners
	}

	pub(crate) fn only_the_shape_and_radius_differ(&self, New: &GlassOptions) -> bool {
		self.dark == New.dark && self.cut_corners == New.cut_corners && self.shape != New.shape && self.radius_px.is_some() && New.radius_px.is_some()
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassEffects {
	pub rim_edges: [f32; 4],
	pub clip_rect: Option<[f32; 4]>,
	pub opacity: f32,
	pub acrylic: f32,
	pub blur_under: f32,
	pub blur_under_dark: f32,
}

impl Default for GlassEffects {
	fn default() -> Self {
		Self { rim_edges: [1.0; 4], clip_rect: None, opacity: 1.0, acrylic: 0.0, blur_under: 0.0, blur_under_dark: 0.0 }
	}
}

impl GlassEffects {
	pub fn sanitized(self) -> Self {

		let RimEdges = self.rim_edges.map(|V| if V.is_finite() { V.clamp(0.0, 1.0) } else { 1.0 });
		let ClipRect = self.clip_rect.filter(|C| C.iter().all(|V| V.is_finite())).map(|C| [C[0].max(0.0), C[1].max(0.0), C[2].max(0.0), C[3].max(0.0)]);
		let Opacity = if self.opacity.is_finite() { self.opacity.clamp(0.0, 1.0) } else { 1.0 };
		let Acrylic = if self.acrylic.is_finite() { self.acrylic.clamp(0.0, 1.0) } else { 0.0 };
		let BlurUnder = if self.blur_under.is_finite() { self.blur_under.clamp(0.0, 1.0) } else { 0.0 };
		let BlurUnderDark = if BlurUnder > 0.0 && self.blur_under_dark.is_finite() {
			self.blur_under_dark.clamp(0.0, 1.0)
		} else {
			0.0
		};
		Self { rim_edges: RimEdges, clip_rect: ClipRect, opacity: Opacity, acrylic: Acrylic, blur_under: BlurUnder, blur_under_dark: BlurUnderDark }

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
	Off,
	Session,
	Affinity,
}

static MODE: AtomicU8 = AtomicU8::new(0);

pub fn capture_mode() -> CaptureMode {
	match MODE.load(Ordering::Acquire) {
		1 => CaptureMode::Session,
		2 => CaptureMode::Affinity,
		_ => CaptureMode::Off,
	}
}

pub(crate) fn set_mode(M: CaptureMode) {
	MODE.store(
		match M {
			CaptureMode::Off => 0,
			CaptureMode::Session => 1,
			CaptureMode::Affinity => 2,
		},
		Ordering::Release,
	);
}

pub const MAX_LENSES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookParams {
	pub frost: f32,
	pub tint: f32,
	pub refraction: f32,
	pub saturation: f32,
}

impl LookParams {
	pub const DEFAULT: LookParams = LookParams { frost: 52.0, tint: 50.0, refraction: 67.0, saturation: 62.0 };

	pub fn clamped(self) -> LookParams {

		let C = |V: f32, D: f32| if V.is_nan() { D } else { V.clamp(0.0, 100.0) };
		LookParams {
			frost: C(self.frost, Self::DEFAULT.frost),
			tint: C(self.tint, Self::DEFAULT.tint),
			refraction: C(self.refraction, Self::DEFAULT.refraction),
			saturation: C(self.saturation, Self::DEFAULT.saturation),
		}

	}
}

impl Default for LookParams {
	fn default() -> LookParams {
		LookParams::DEFAULT
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensSpec {
	pub key: u64,
	pub rect: [f32; 4],
	pub clip: [f32; 4],
	pub radius: f32,
}

pub(crate) enum Cmd {
	Attach { hwnd: isize, opts: GlassOptions },
	SetOptions { hwnd: isize, opts: GlassOptions },
	SetEffects { hwnd: isize, effects: GlassEffects },
	SetDark { hwnd: isize, dark: bool },
	Detach { hwnd: isize },
	ExtrasChanged,
	SetLens { hwnd: isize, slot: u8, lens: Option<LensSpec>, animate: bool },
	LookChanged,
	Shown { hwnd: isize },
	Freezable { hwnd: isize, on: bool },
	CareChanged,
	ScanNow,
	RevealStart,
	RevealEnd,
}

impl Cmd {
	pub(crate) fn name(&self) -> &'static str {
		match self {
			Cmd::Attach { .. } => "attach",
			Cmd::SetOptions { .. } => "set_options",
			Cmd::SetEffects { .. } => "set_effects",
			Cmd::SetDark { .. } => "set_dark",
			Cmd::Detach { .. } => "detach",
			Cmd::ExtrasChanged => "extras",
			Cmd::SetLens { .. } => "set_lens",
			Cmd::LookChanged => "look",
			Cmd::Shown { .. } => "shown",
			Cmd::Freezable { .. } => "freezable",
			Cmd::CareChanged => "care",
			Cmd::ScanNow => "scan",
			Cmd::RevealStart => "reveal_start",
			Cmd::RevealEnd => "reveal_end",
		}
	}
}

static STATES: LazyLock<Mutex<HashMap<isize, GlassState>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static OPENING: Mutex<BTreeSet<isize>> = Mutex::new(BTreeSet::new());

pub fn set_opening(Hwnd: isize, On: bool) {

	let mut S = OPENING.lock().unwrap_or_else(|E| E.into_inner());
	if On {
		S.insert(Hwnd);
	} else {
		S.remove(&Hwnd);
	}

}

pub(crate) fn is_opening(Hwnd: isize) -> bool {
	OPENING.lock().unwrap_or_else(|E| E.into_inner()).contains(&Hwnd)
}
static LUMAS: LazyLock<Mutex<HashMap<isize, f32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static PRESENT_SEQS: Mutex<BTreeMap<isize, u64>> = Mutex::new(BTreeMap::new());
static RIM_CAPS: Mutex<BTreeMap<isize, f32>> = Mutex::new(BTreeMap::new());
static ENGINE: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);
static LENSES_SENT: Mutex<BTreeMap<(isize, u8), LensSpec>> = Mutex::new(BTreeMap::new());
static LOOK: Mutex<LookParams> = Mutex::new(LookParams::DEFAULT);
static REVEALING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn is_revealing() -> bool {
	REVEALING.load(Ordering::Acquire)
}

pub(crate) fn set_revealing(On: bool) {
	REVEALING.store(On, Ordering::Release);
}
static TINT_OPACITY_OVERRIDE: Mutex<Option<f32>> = Mutex::new(None);
static FREEZE_BEHIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static EXTRAS: Mutex<BTreeSet<isize>> = Mutex::new(BTreeSet::new());

fn states() -> std::sync::MutexGuard<'static, HashMap<isize, GlassState>> {
	STATES.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn set_rim_cap(Hwnd: isize, Cap: Option<f32>) {

	let mut M = RIM_CAPS.lock().unwrap_or_else(|P| P.into_inner());
	match Cap {
		Some(C) if C.is_finite() && Hwnd != 0 => {
			M.insert(Hwnd, C);
		}
		_ => {
			M.remove(&Hwnd);
		}
	}

}

pub(crate) fn rim_cap(Hwnd: isize) -> Option<f32> {
	RIM_CAPS.lock().unwrap_or_else(|P| P.into_inner()).get(&Hwnd).copied()
}

fn lumas() -> std::sync::MutexGuard<'static, HashMap<isize, f32>> {
	LUMAS.lock().unwrap_or_else(|P| P.into_inner())
}

fn present_seqs() -> std::sync::MutexGuard<'static, BTreeMap<isize, u64>> {
	PRESENT_SEQS.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn present_seq(Hwnd: isize) -> u64 {
	present_seqs().get(&Hwnd).copied().unwrap_or(0)
}

pub(crate) fn bump_present_seq(Hwnd: isize) {

	let mut Seqs = present_seqs();
	let Seq = Seqs.entry(Hwnd).or_insert(0);
	*Seq = Seq.wrapping_add(1);

}

fn engine() -> std::sync::MutexGuard<'static, Option<Sender<Cmd>>> {
	ENGINE.lock().unwrap_or_else(|P| P.into_inner())
}

fn lenses_sent() -> std::sync::MutexGuard<'static, BTreeMap<(isize, u8), LensSpec>> {
	LENSES_SENT.lock().unwrap_or_else(|P| P.into_inner())
}

fn forget_lenses(Hwnd: isize) {
	lenses_sent().retain(|&(H, _), _| H != Hwnd);
}

fn look_guard() -> std::sync::MutexGuard<'static, LookParams> {
	LOOK.lock().unwrap_or_else(|P| P.into_inner())
}

fn extras() -> std::sync::MutexGuard<'static, BTreeSet<isize>> {
	EXTRAS.lock().unwrap_or_else(|P| P.into_inner())
}

fn prune_extras(E: &mut BTreeSet<isize>) {

	let Mine = unsafe { GetCurrentProcessId() };
	E.retain(|&H| unsafe {
		let W = hwnd_of(H);
		let mut Pid = 0u32;
		IsWindow(Some(W)).as_bool() && GetWindowThreadProcessId(W, Some(&mut Pid)) != 0 && Pid == Mine
	});

}

pub(crate) fn extras_snapshot() -> BTreeSet<isize> {

	let mut E = extras();
	prune_extras(&mut E);
	E.clone()

}

fn apply_extras(Exclude: bool) {
	for H in extras_snapshot() {
		let _ = set_affinity(H, Exclude);
	}
}

pub(crate) fn clear_affinity(Hwnd: isize) {

	let mut A = 0u32;
	if unsafe { GetWindowDisplayAffinity(hwnd_of(Hwnd), &mut A) }.is_ok() && A != WDA_NONE.0 {
		let _ = set_affinity(Hwnd, false);
	}

}

pub fn lift_leftover_exclusion(Hwnd: isize) {
	if Hwnd != 0 && !matches!(state(Hwnd), GlassState::Starting | GlassState::Running) {
		clear_affinity(Hwnd);
	}
}

fn lift_extras_if_idle() {
	if !any_active() {
		apply_extras(false);
	}
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

pub(crate) fn is_active(Hwnd: isize) -> bool {
	matches!(state(Hwnd), GlassState::Starting | GlassState::Running)
}

pub(crate) fn reapply_affinity(Hwnd: isize) -> windows::core::Result<()> {

	let mut A = 0u32;
	if unsafe { GetWindowDisplayAffinity(hwnd_of(Hwnd), &mut A) }.is_ok() && A == WDA_EXCLUDEFROMCAPTURE.0 {
		let _ = set_affinity(Hwnd, false);
	}
	set_affinity(Hwnd, true)

}

fn set_affinity(Hwnd: isize, Exclude: bool) -> windows::core::Result<()> {
	unsafe { SetWindowDisplayAffinity(hwnd_of(Hwnd), if Exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) }
}

fn send(mut Cmd: Cmd) -> bool {

	let mut G = engine();
	if let Some(Tx) = G.as_ref() {
		match Tx.send(Cmd) {
			Ok(()) => return true,
			Err(E) => {
				Cmd = E.into_inner();
				*G = None;
			}
		}
	}
	let (Tx, Rx) = crossbeam_channel::unbounded();
	let Spawned = std::thread::Builder::new().name("fw-glass".into()).spawn(move || {
		let R = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::run(Rx)));
		if R.is_err() {
			log::error!("glass: the engine thread panicked");
			*engine() = None;
			set_mode(CaptureMode::Off);
			fail_everything("the glass engine crashed");
		}
	});
	if let Err(E) = Spawned {
		log::warn!("glass: cannot start the engine thread: {E}");
		return false;
	}
	let IsOk = Tx.send(Cmd).is_ok();
	*G = Some(Tx);
	IsOk

}

fn send_if_running(Cmd: Cmd) -> bool {
	engine().as_ref().is_some_and(|Tx| Tx.send(Cmd).is_ok())
}

pub(crate) fn set_state(Hwnd: isize, St: GlassState) {
	if let Some(S) = states().get_mut(&Hwnd) {
		*S = St;
	}
}

pub(crate) fn forget(Hwnd: isize) {

	states().remove(&Hwnd);
	lumas().remove(&Hwnd);
	present_seqs().remove(&Hwnd);
	forget_lenses(Hwnd);

}

pub(crate) fn set_luma(Hwnd: isize, Luma: f32) {
	if states().contains_key(&Hwnd) {
		lumas().insert(Hwnd, Luma);
	}
}

pub fn backdrop_luma(Hwnd: isize) -> Option<f32> {
	lumas().get(&Hwnd).copied()
}

pub(crate) fn fail(Hwnd: isize, Why: &str) {

	let Present = {
		let mut S = states();
		match S.get_mut(&Hwnd) {
			Some(St) => {
				*St = GlassState::Failed(Why.to_string());
				true
			}
			None => false,
		}
	};
	forget_lenses(Hwnd);
	lumas().remove(&Hwnd);
	crossproc::mark(Hwnd, false);
	if Present {
		let _ = set_affinity(Hwnd, false);
		lift_extras_if_idle();
	}

}

fn fail_everything(Why: &str) {

	let Live: Vec<isize> = states().iter().filter(|(_, S)| matches!(S, GlassState::Starting | GlassState::Running)).map(|(K, _)| *K).collect();
	for K in Live {
		fail(K, Why);
	}

}

pub fn attach(Hwnd: isize, Dark: bool) -> bool {
	attach_with(Hwnd, GlassOptions::window(Dark))
}

pub fn attach_with(Hwnd: isize, Opts: GlassOptions) -> bool {

	let Opts = Opts.sanitized();
	let FailNow = |Why: String| {
		log::warn!("glass: window {Hwnd:#x} cannot be attached: {Why}");
		states().insert(Hwnd, GlassState::Failed(Why));
		false
	};
	if Hwnd == 0 || !unsafe { IsWindow(Some(hwnd_of(Hwnd))) }.as_bool() {
		return FailNow("the handle is not a window".into());
	}
	{
		let S = states();
		if matches!(S.get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
			drop(S);
			set_options(Hwnd, Opts);
			return true;
		}
	}
	let Affinity = capture_mode() == CaptureMode::Affinity && !is_revealing();
	log::debug!("glass: window {Hwnd:#x} attached (hidden from capture: {Affinity})");
	if Affinity && let Err(E) = set_affinity(Hwnd, true) {
		return FailNow(format!("the window cannot be excluded from screen capture: {E}"));
	}
	let First = !any_active();
	forget_lenses(Hwnd);
	lumas().remove(&Hwnd);
	present_seqs().remove(&Hwnd);
	states().insert(Hwnd, GlassState::Starting);
	crossproc::mark(Hwnd, true);
	if !send(Cmd::Attach { hwnd: Hwnd, opts: Opts }) {
		crossproc::mark(Hwnd, false);
		if Affinity {
			let _ = set_affinity(Hwnd, false);
		}
		return FailNow("the glass engine thread could not be started".into());
	}
	if First && Affinity {
		apply_extras(true);
	}
	true

}

pub fn set_dark(Hwnd: isize, Dark: bool) {
	if matches!(states().get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
		send_if_running(Cmd::SetDark { hwnd: Hwnd, dark: Dark });
	}
}

pub fn set_options(Hwnd: isize, Opts: GlassOptions) {
	if matches!(states().get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
		send_if_running(Cmd::SetOptions { hwnd: Hwnd, opts: Opts.sanitized() });
	}
}

pub fn set_effects(Hwnd: isize, Effects: GlassEffects) {
	if matches!(states().get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
		send_if_running(Cmd::SetEffects { hwnd: Hwnd, effects: Effects.sanitized() });
	}
}

pub fn detach(Hwnd: isize) {

	let Had = states().remove(&Hwnd).is_some();
	lumas().remove(&Hwnd);
	present_seqs().remove(&Hwnd);
	crossproc::mark(Hwnd, false);
	set_rim_cap(Hwnd, None);
	forget_lenses(Hwnd);
	if !send_if_running(Cmd::Detach { hwnd: Hwnd }) && Had {
		let _ = set_affinity(Hwnd, false);
	}
	if Had {
		lift_extras_if_idle();
	}

}

pub fn set_lens(Hwnd: isize, Slot: u8, Lens: Option<LensSpec>, Animate: bool) {

	if Slot as usize >= MAX_LENSES || !matches!(states().get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
		return;
	}
	{
		let mut Sent = lenses_sent();
		if Sent.get(&(Hwnd, Slot)).copied() == Lens {
			return;
		}
		match Lens {
			Some(L) => Sent.insert((Hwnd, Slot), L),
			None => Sent.remove(&(Hwnd, Slot)),
		};
	}
	send_if_running(Cmd::SetLens { hwnd: Hwnd, slot: Slot, lens: Lens, animate: Animate });

}

pub fn set_look(Params: LookParams) {

	let Params = Params.clamped();
	{
		let mut Cur = look_guard();
		if *Cur == Params {
			return;
		}
		*Cur = Params;
	}
	send_if_running(Cmd::LookChanged);

}

pub fn shown(Hwnd: isize) {
	send_if_running(Cmd::Shown { hwnd: Hwnd });
}

static FLAT_MAXIMIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_flat_maximized(On: bool) {
	if FLAT_MAXIMIZED.swap(On, Ordering::AcqRel) != On {
		send_if_running(Cmd::LookChanged);
	}
}

pub fn look() -> LookParams {
	*look_guard()
}

pub fn set_tint_opacity_override(Opacity: Option<f32>) {

	let Next = Opacity.filter(|V| V.is_finite()).map(|V| V.clamp(0.0, 1.0));
	{
		let mut Cur = TINT_OPACITY_OVERRIDE.lock().unwrap_or_else(|P| P.into_inner());
		if *Cur == Next {
			return;
		}
		*Cur = Next;
	}
	send_if_running(Cmd::LookChanged);

}

pub(crate) fn tint_opacity_override() -> Option<f32> {
	*TINT_OPACITY_OVERRIDE.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn set_freeze_when_behind(On: bool) {
	if FREEZE_BEHIND.swap(On, Ordering::AcqRel) != On {
		send_if_running(Cmd::CareChanged);
	}
}

pub fn freeze_when_behind() -> bool {
	FREEZE_BEHIND.load(Ordering::Acquire)
}

static NOT_FRONT: Mutex<BTreeSet<isize>> = Mutex::new(BTreeSet::new());

pub(crate) fn set_not_front(Set: BTreeSet<isize>) -> bool {

	let mut G = NOT_FRONT.lock().unwrap_or_else(|P| P.into_inner());
	if *G == Set {
		return false;
	}
	*G = Set;
	true

}

fn is_not_front(Hwnd: isize) -> bool {
	NOT_FRONT.lock().unwrap_or_else(|P| P.into_inner()).contains(&Hwnd)
}

pub fn pointer_over(Hwnd: isize) {
	if is_not_front(Hwnd) {
		send_if_running(Cmd::CareChanged);
	}
}

pub fn set_freezable(Hwnd: isize, On: bool) {
	if matches!(states().get(&Hwnd), Some(GlassState::Starting | GlassState::Running)) {
		send_if_running(Cmd::Freezable { hwnd: Hwnd, on: On });
	}
}

pub fn state(Hwnd: isize) -> GlassState {
	states().get(&Hwnd).cloned().unwrap_or(GlassState::Off)
}

pub fn any_active() -> bool {
	states().values().any(|S| matches!(S, GlassState::Starting | GlassState::Running))
}

pub fn exclude_from_capture(Hwnd: isize, On: bool) {

	if Hwnd == 0 {
		return;
	}
	if On {
		log::debug!("glass: window {Hwnd:#x} kept out of capture while glass runs (a popup of ours)");
		{
			let mut E = extras();
			if E.len() >= 64 {
				prune_extras(&mut E);
			}
			E.insert(Hwnd);
		}
		if !any_active() {
			return;
		}
	} else {
		extras().remove(&Hwnd);
	}
	match capture_mode() {
		CaptureMode::Session => {
			send_if_running(Cmd::ExtrasChanged);
		}
		CaptureMode::Off => {}
		CaptureMode::Affinity => {
			if (!On || !is_revealing()) && let Err(E) = set_affinity(Hwnd, On) {
				log::debug!("glass: display affinity of {Hwnd:#x} not changed: {E}");
			}
		}
	}

}

pub fn render_offscreen(SrcBgra: &[u8], SrcW: u32, SrcH: u32, Rect: (i32, i32, u32, u32), RadiusPx: f32, Scale: f32, Dark: bool) -> Result<Vec<u8>, String> {

	let Look = shot_look(Dark, &LookParams::DEFAULT, true, Rect.2.min(Rect.3), Scale);
	gpu::render(SrcBgra, SrcW, SrcH, Rect, RadiusPx, Scale, &gpu::Opts { look: Look, force_warp: false })

}

fn shot_look(Dark: bool, Params: &LookParams, CalmSmall: bool, ShortSide: u32, Scale: f32) -> gpu::Look {

	let Look = gpu::Look::regular(Dark, Params);
	if CalmSmall { Look.sized(ShortSide as f32 / Scale) } else { Look }

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LensShot {
	pub rect: [f32; 4],
	pub clip: Option<[f32; 4]>,
	pub radius: f32,
	pub opacity: f32,
}

pub fn render_offscreen_frames(
	Src: (&[u8], u32, u32),
	Rect: (i32, i32, u32, u32),
	RadiusPx: f32,
	Scale: f32,
	Dark: bool,
	Frames: &[Vec<LensShot>],
) -> Result<Vec<Vec<u8>>, String> {
	render_offscreen_look(Src, Rect, RadiusPx, Scale, Dark, &LookParams::DEFAULT, true, Frames)
}

#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_look(
	Src: (&[u8], u32, u32),
	Rect: (i32, i32, u32, u32),
	RadiusPx: f32,
	Scale: f32,
	Dark: bool,
	Params: &LookParams,
	CalmSmall: bool,
	Frames: &[Vec<LensShot>],
) -> Result<Vec<Vec<u8>>, String> {

	let (SrcBgra, SrcW, SrcH) = Src;
	let Whole = [0.0, 0.0, Rect.2 as f32, Rect.3 as f32];
	let Lists: Vec<gpu::LensList> = Frames
		.iter()
		.map(|F| gpu::LensList::from_draws(F.iter().map(|L| gpu::LensDraw { rect: L.rect, clip: L.clip.unwrap_or(Whole), radius: L.radius, opacity: L.opacity })))
		.collect();
	let Look = shot_look(Dark, Params, CalmSmall, Rect.2.min(Rect.3), Scale);
	gpu::render_frames(SrcBgra, (SrcW, SrcH), &gpu::free_standing(Rect, RadiusPx, Scale), &gpu::Opts { look: Look, force_warp: false }, &Lists)

}

#[allow(clippy::too_many_arguments)]
pub fn render_offscreen_shape(
	Src: (&[u8], u32, u32),
	Window: (i32, i32, u32, u32),
	Opts: GlassOptions,
	Scale: f32,
	Params: &LookParams,
	CalmSmall: bool,
) -> Result<Vec<u8>, String> {

	let (SrcBgra, SrcW, SrcH) = Src;
	let Opts = Opts.sanitized();
	let mut Geo = gpu::free_standing(Window, Opts.radius_px.unwrap_or(0.0), Scale);
	Geo.shape = Opts.shape;
	Geo.shadow = Opts.shadow;
	Geo.cut_corners = Opts.cut_corners || Opts.shape.is_some();
	let Glass = Geo.glass_rect();
	let Look = shot_look(Opts.dark, Params, CalmSmall, Glass[2].min(Glass[3]) as u32, Scale);
	let mut V = gpu::render_frames(SrcBgra, (SrcW, SrcH), &Geo, &gpu::Opts { look: Look, force_warp: false }, &[gpu::LensList::default()])?;
	V.pop().ok_or_else(|| "no picture".to_string())

}

pub fn simulate_slide(From: [f32; 4], To: [f32; 4], Hz: f32) -> Vec<[f32; 4]> {

	let mut S = spring::RectSpring::at(From);
	S.slide_to(To);
	let mut Out = vec![S.rect()];
	let Dt = 1.0 / Hz.clamp(1.0, 1000.0);
	while !S.settled() && Out.len() < 4000 {
		S.step(Dt);
		Out.push(S.rect());
	}
	Out

}

#[cfg(test)]
fn engine_started() -> bool {
	engine().is_some()
}
