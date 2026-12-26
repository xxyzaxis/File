use std::time::{Duration, Instant};

use std::ffi::c_void;

use crossbeam_channel::Receiver;
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE, LUID, RECT};
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::{
	DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180,
	DXGI_MODE_ROTATION_ROTATE270,
};
use windows::Win32::Graphics::Dxgi::{
	CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
	DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT, IDXGIAdapter1, IDXGIFactory1,
	IDXGIOutput, IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::System::StationsAndDesktops::{
	CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::core::Interface;

use super::Cmd;
use super::gpu::{Gpu, Rotation, Source};
use super::rest::Pace;
use super::wgc::{Exclusion, Power, SessionMonitor};

type R<T> = windows::core::Result<T>;

const BROKEN_LIMIT: Duration = Duration::from_secs(10);
const BACKOFF_FIRST: Duration = Duration::from_millis(100);
const BACKOFF_MAX: Duration = Duration::from_secs(1);

pub(super) fn is_device_lost(E: &windows::core::Error) -> bool {

	let C = E.code();
	C == DXGI_ERROR_DEVICE_REMOVED || C == DXGI_ERROR_DEVICE_RESET || C == DXGI_ERROR_DEVICE_HUNG || C == DXGI_ERROR_DRIVER_INTERNAL_ERROR

}

pub(super) struct Located {
	pub adapter: IDXGIAdapter1,
	pub output: IDXGIOutput,
	pub rect: RECT,
}

pub(super) unsafe fn locate(Hmon: isize) -> R<Located> {

	let F: IDXGIFactory1 = CreateDXGIFactory1()?;
	let mut A = 0;
	while let Ok(Adapter) = F.EnumAdapters1(A) {
		let mut O = 0;
		while let Ok(Output) = Adapter.EnumOutputs(O) {
			let D = Output.GetDesc()?;
			if D.Monitor.0 as isize == Hmon {
				return Ok(Located { adapter: Adapter, output: Output, rect: D.DesktopCoordinates });
			}
			O += 1;
		}
		A += 1;
	}
	Err(DXGI_ERROR_NOT_FOUND.into())

}

fn rotation_from_dxgi(R: DXGI_MODE_ROTATION) -> Rotation {
	if R == DXGI_MODE_ROTATION_ROTATE90 {
		Rotation::Deg90
	} else if R == DXGI_MODE_ROTATION_ROTATE180 {
		Rotation::Deg180
	} else if R == DXGI_MODE_ROTATION_ROTATE270 {
		Rotation::Deg270
	} else {
		Rotation::Identity
	}
}

pub(super) fn unrotate_rect(R: RECT, Rot: Rotation, TexW: i32, TexH: i32) -> RECT {
	match Rot {
		Rotation::Identity => R,
		Rotation::Deg90 => RECT { left: TexH - R.bottom, top: R.left, right: TexH - R.top, bottom: R.right },
		Rotation::Deg180 => RECT { left: TexW - R.right, top: TexH - R.bottom, right: TexW - R.left, bottom: TexH - R.top },
		Rotation::Deg270 => RECT { left: R.top, top: TexW - R.right, right: R.bottom, bottom: TexW - R.left },
	}
}

pub(super) fn dup_frame_rotation(TexW: u32, TexH: u32, ModeW: u32, ModeH: u32, Rot: Rotation) -> Option<Rotation> {
	if Rot.swaps_axes() {
		if (TexW, TexH) == (ModeH, ModeW) {
			Some(Rot)
		} else if (TexW, TexH) == (ModeW, ModeH) {
			Some(Rotation::Identity)
		} else {
			None
		}
	} else if (TexW, TexH) == (ModeW, ModeH) {
		Some(Rot)
	} else {
		None
	}
}

fn input_desktop_is_ours() -> bool {
	unsafe {
		let Ok(Desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return false };
		let mut Name = [0u16; 64];
		let Got = GetUserObjectInformationW(HANDLE(Desk.0), UOI_NAME, Some(Name.as_mut_ptr() as *mut c_void), size_of_val(&Name) as u32, None);
		let _ = CloseDesktop(Desk);
		Got.is_err() || String::from_utf16_lossy(&Name).trim_end_matches('\0').eq_ignore_ascii_case("Default")
	}
}

fn sdr_white_level(Out: &IDXGIOutput) -> f32 {

	use windows::Win32::Devices::Display::{
		DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
		DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
		QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
	};

	unsafe {
		let Ok(Desc) = Out.GetDesc() else { return 2.5f32 };
		let Device = String::from_utf16_lossy(&Desc.DeviceName);
		let Device = Device.trim_end_matches('\0');
		let (mut Np, mut Nm) = (0u32, 0u32);
		if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut Np, &mut Nm).is_err() {
			return 2.5f32;
		}
		let mut Paths = vec![DISPLAYCONFIG_PATH_INFO::default(); Np as usize];
		let mut Modes = vec![DISPLAYCONFIG_MODE_INFO::default(); Nm as usize];
		if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut Np, Paths.as_mut_ptr(), &mut Nm, Modes.as_mut_ptr(), None).is_err() {
			return 2.5f32;
		}
		for P in Paths.iter().take(Np as usize) {
			let mut Name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
			Name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
				r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
				size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
				adapterId: P.sourceInfo.adapterId,
				id: P.sourceInfo.id,
			};
			if DisplayConfigGetDeviceInfo(&mut Name.header) != 0 {
				continue;
			}
			let Gdi = String::from_utf16_lossy(&Name.viewGdiDeviceName);
			if !Gdi.trim_end_matches('\0').eq_ignore_ascii_case(Device) {
				continue;
			}
			let mut White = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
			White.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
				r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
				size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
				adapterId: P.targetInfo.adapterId,
				id: P.targetInfo.id,
			};
			if DisplayConfigGetDeviceInfo(&mut White.header) == 0 && White.SDRWhiteLevel >= 1000 {
				return White.SDRWhiteLevel as f32 / 1000.0;
			}
			return 2.5f32;
		}
		2.5f32
	}

}

unsafe fn duplicate(G: &Gpu, Out: &IDXGIOutput) -> R<IDXGIOutputDuplication> {

	if let Ok(O5) = Out.cast::<IDXGIOutput5>()
		&& let Ok(D) = O5.DuplicateOutput1(&G.dev, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
	{
		return Ok(D);
	}
	let O1: IDXGIOutput1 = Out.cast()?;
	O1.DuplicateOutput(&G.dev)

}

pub(super) enum MonError {
	Device(String),
	Monitor(String),
	Backend(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Dirty {
	All,
	Rects(Vec<RECT>),
}

impl Dirty {
	pub(super) fn none() -> Dirty {
		Dirty::Rects(Vec::new())
	}

	pub(super) fn merge(&mut self, Other: Dirty) {
		match (&mut *self, Other) {
			(Dirty::All, _) => {}
			(Me, Dirty::All) => *Me = Dirty::All,
			(Dirty::Rects(A), Dirty::Rects(B)) => {
				A.extend(B);
				if A.len() > 64usize {
					*self = Dirty::All;
				}
			}
		}
	}

	pub(super) fn or_all_if_empty(self) -> Dirty {
		match self {
			Dirty::Rects(R) if R.is_empty() => Dirty::All,
			D => D,
		}
	}

	pub(super) fn touches(&self, X: i32, Y: i32, W: u32, H: u32, Pad: u32) -> bool {
		match self {
			Dirty::All => true,
			Dirty::Rects(Rects) => {
				let (L, T) = (X as i64 - Pad as i64, Y as i64 - Pad as i64);
				let (R, B) = (X as i64 + W as i64 + Pad as i64, Y as i64 + H as i64 + Pad as i64);
				Rects.iter().any(|D| (D.left as i64) < R && (D.right as i64) > L && (D.top as i64) < B && (D.bottom as i64) > T)
			}
		}
	}
}

pub(super) enum Pumped {
	NoWait,
	Waited { frame: bool, image: bool, dirty: Dirty },
}

pub(super) enum Monitor {
	Dup(DupMonitor),
	Session(Box<SessionMonitor>),
}

impl Monitor {
	pub(super) unsafe fn open(Hmon: isize, Luid: LUID) -> Result<Monitor, String> {
		DupMonitor::open(Hmon, Luid).map(Monitor::Dup)
	}

	pub(super) unsafe fn open_session(G: &Gpu, Hmon: isize, power: Power) -> Result<Monitor, String> {

		let L = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let Al = L.adapter.GetDesc1().map_err(|E| format!("adapter description: {E}"))?.AdapterLuid;
		let Dl = G.dev.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice>().and_then(|D| D.GetAdapter()).and_then(|A| A.GetDesc());
		if let Ok(D) = Dl {
			if !same_adapter(Al, D.AdapterLuid) {
				return Err("the monitor is attached to another graphics adapter than the one the glass is drawn on".into());
			}
		}
		SessionMonitor::open(G, Hmon, power).map(|S| Monitor::Session(Box::new(S)))

	}

	pub(super) fn rect(&self) -> RECT {
		match self {
			Monitor::Dup(M) => M.rect,
			Monitor::Session(M) => M.rect,
		}
	}

	pub(super) fn mirror(&self) -> Option<&Source> {
		match self {
			Monitor::Dup(M) => M.mirror.as_ref(),
			Monitor::Session(M) => M.mirror.as_ref(),
		}
	}

	pub(super) fn has_image(&self) -> bool {
		match self {
			Monitor::Dup(M) => M.has_image,
			Monitor::Session(M) => M.ready(),
		}
	}

	pub(super) unsafe fn pump(
		&mut self,
		G: &Gpu,
		TimeoutMs: u32,
		Ex: &Exclusion,
		Cmds: Option<&Receiver<Cmd>>,
		Also: &[Receiver<()>],
	) -> Result<Pumped, MonError> {
		match self {
			Monitor::Dup(M) => M.pump(G, TimeoutMs),
			Monitor::Session(M) => M.pump(G, TimeoutMs, Ex, Cmds, Also),
		}
	}

	pub(super) fn resume(&mut self) {
		match self {
			Monitor::Session(M) => M.resume(),
			Monitor::Dup(M) => {
				M.dup = None;
				M.has_image = false;
				M.retry_at = Instant::now();
			}
		}
	}

	pub(super) unsafe fn retune(&mut self, power: Power) {
		if let Monitor::Session(M) = self {
			M.retune(power);
		}
	}

	pub(super) unsafe fn set_pace(&mut self, Pace: Pace, power: Power) -> bool {
		match self {
			Monitor::Session(M) => M.set_pace(Pace, power),
			Monitor::Dup(M) => M.set_pace(Pace),
		}
	}

	pub(super) fn throttled_for(&self) -> Option<Duration> {
		match self {
			Monitor::Dup(M) => M.throttled_for(Instant::now()),
			Monitor::Session(_) => None,
		}
	}

	pub(super) fn wake(&self) -> Option<&Receiver<()>> {
		match self {
			Monitor::Dup(_) => None,
			Monitor::Session(M) => Some(M.wake()),
		}
	}
}

unsafe fn frame_dirty(Dup: &IDXGIOutputDuplication, Info: &DXGI_OUTDUPL_FRAME_INFO) -> Dirty {

	let Total = Info.TotalMetadataBufferSize as usize;
	if Total == 0 {
		return Dirty::All;
	}
	let mut Rects: Vec<RECT> = Vec::new();
	let mut Dirty = vec![RECT::default(); (Total / size_of::<RECT>()).max(1)];
	let mut Needed = 0u32;
	if Dup.GetFrameDirtyRects((Dirty.len() * size_of::<RECT>()) as u32, Dirty.as_mut_ptr(), &mut Needed).is_err() {
		return Dirty::All;
	}
	Dirty.truncate(Needed as usize / size_of::<RECT>());
	Rects.extend(Dirty);
	let mut Moves = vec![DXGI_OUTDUPL_MOVE_RECT::default(); (Total / size_of::<DXGI_OUTDUPL_MOVE_RECT>()).max(1)];
	if Dup.GetFrameMoveRects((Moves.len() * size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32, Moves.as_mut_ptr(), &mut Needed).is_err() {
		return Dirty::All;
	}
	Moves.truncate(Needed as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>());
	Rects.extend(Moves.iter().map(|M| M.DestinationRect));
	if Rects.len() > 64usize { Dirty::All } else { Dirty::Rects(Rects).or_all_if_empty() }

}

pub(super) fn dup_has_desktop_image(LastPresentTime: i64, AccumulatedFrames: u32) -> bool {
	LastPresentTime != 0 || AccumulatedFrames != 0
}

pub(super) fn dup_dirty(Image: bool, Whole: bool, Accumulated: u32, Read: impl FnOnce() -> Dirty) -> Dirty {
	if !Image {
		Dirty::none()
	} else if Whole || Accumulated != 1 {
		Dirty::All
	} else {
		Read()
	}
}

pub(super) struct DupMonitor {
	pub hmon: isize,
	pub rect: RECT,
	output: IDXGIOutput,
	dup: Option<IDXGIOutputDuplication>,
	pub mirror: Option<Source>,
	rotation: Rotation,
	mode_w: u32,
	mode_h: u32,
	pub has_image: bool,
	broken_since: Option<Instant>,
	fresh: bool,
	retry_at: Instant,
	backoff: Duration,
	last_error: String,
	gap: Duration,
	last_taken: Option<Instant>,
}

pub(super) fn same_adapter(A: LUID, B: LUID) -> bool {
	A.LowPart == B.LowPart && A.HighPart == B.HighPart
}

pub(super) fn gap_left(Last: Option<Instant>, Gap: Duration, Now: Instant) -> Option<Duration> {

	let Since = Now.saturating_duration_since(Last?);
	(Since < Gap).then(|| Gap - Since)

}

impl DupMonitor {
	unsafe fn open(Hmon: isize, Luid: LUID) -> Result<DupMonitor, String> {

		let L = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let Al = L.adapter.GetDesc1().map_err(|E| format!("adapter description: {E}"))?.AdapterLuid;
		if !same_adapter(Al, Luid) {
			return Err("the monitor is attached to another graphics adapter than the one the glass is drawn on".into());
		}
		Ok(DupMonitor {
			hmon: Hmon,
			rect: L.rect,
			output: L.output,
			dup: None,
			mirror: None,
			rotation: Rotation::Identity,
			mode_w: 0,
			mode_h: 0,
			has_image: false,
			broken_since: None,
			fresh: false,
			retry_at: Instant::now(),
			backoff: BACKOFF_FIRST,
			last_error: String::new(),
			gap: Duration::ZERO,
			last_taken: None,
		})

	}

	fn set_pace(&mut self, Pace: Pace) -> bool {

		let Gap = match Pace {
			Pace::Full => Duration::ZERO,
			Pace::Slow => super::rest::gap_for(super::rest::behind_fps()),
		};
		let Changed = Gap != self.gap;
		self.gap = Gap;
		Changed

	}

	fn throttled_for(&self, Now: Instant) -> Option<Duration> {

		self.dup.as_ref()?;
		gap_left(self.last_taken, self.gap, Now)

	}

	fn broken(&mut self, Why: String, Now: Instant, AccessRefused: bool) -> Result<Pumped, MonError> {

		self.dup = None;
		if AccessRefused && !input_desktop_is_ours() {
			self.broken_since = None;
			self.last_error = Why;
			self.retry_at = Now + BACKOFF_MAX;
			return Ok(Pumped::NoWait);
		}
		let Since = *self.broken_since.get_or_insert(Now);
		self.last_error = Why;
		if Now.duration_since(Since) > BROKEN_LIMIT {
			return Err(MonError::Monitor(format!("screen capture stayed unavailable for {} s: {}", BROKEN_LIMIT.as_secs(), self.last_error)));
		}
		self.retry_at = Now + self.backoff;
		self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
		Ok(Pumped::NoWait)

	}

	unsafe fn pump(&mut self, G: &Gpu, TimeoutMs: u32) -> Result<Pumped, MonError> {

		let Now = Instant::now();
		if self.dup.is_none() {
			if Now < self.retry_at {
				return Ok(Pumped::NoWait);
			}
			match locate(self.hmon) {
				Ok(L) => {
					self.output = L.output;
					self.rect = L.rect;
				}
				Err(E) => return self.broken(format!("the monitor is gone from the DXGI outputs: {E}"), Now, false),
			}
			let D = match duplicate(G, &self.output) {
				Ok(D) => D,
				Err(E) if is_device_lost(&E) => return Err(MonError::Device(format!("device lost while starting the screen capture: {E}"))),
				Err(E) => {
					let Refused = E.code() == E_ACCESSDENIED || E.code() == DXGI_ERROR_ACCESS_LOST;
					return self.broken(format!("Desktop Duplication is not available: {E}"), Now, Refused);
				}
			};
			let Dd = D.GetDesc();
			if Dd.DesktopImageInSystemMemory.as_bool() {
				return Err(MonError::Monitor("the desktop image is in system memory (a software or remote display), which the glass cannot read".into()));
			}
			let Rot = rotation_from_dxgi(Dd.Rotation);
			self.rotation = Rot;
			self.mode_w = Dd.ModeDesc.Width;
			self.mode_h = Dd.ModeDesc.Height;
			let (Mw, Mh) = if Rot.swaps_axes() { (self.mode_h, self.mode_w) } else { (self.mode_w, self.mode_h) };
			if self.mirror.as_ref().is_none_or(|M| (M.w, M.h, M.rotation) != (Mw, Mh, Rot)) {
				match Source::new(G, Mw, Mh, None) {
					Ok(mut S) => {
						S.rotation = Rot;
						self.mirror = Some(S);
						self.has_image = false;
					}
					Err(E) if is_device_lost(&E) => return Err(MonError::Device(format!("device lost: {E}"))),
					Err(E) => return Err(MonError::Monitor(format!("the mirror texture of {Mw}x{Mh} px could not be made: {E}"))),
				}
			}
			self.dup = Some(D);
			self.fresh = true;
		}
		let Some(Dup) = self.dup.clone() else { return Ok(Pumped::NoWait) };
		if self.throttled_for(Now).is_some() {
			return Ok(Pumped::NoWait);
		}
		let mut WaitedFrame = false;
		let MaxAttempts = if !self.has_image || self.fresh { 4 } else { 1 };
		for Attempt in 0..MaxAttempts {
			let mut Info = DXGI_OUTDUPL_FRAME_INFO::default();
			let mut Res: Option<IDXGIResource> = None;
			let WaitMs = if Attempt == 0 { TimeoutMs } else { TimeoutMs.min(16) };
			match Dup.AcquireNextFrame(WaitMs, &mut Info, &mut Res) {
				Ok(()) => {
					WaitedFrame = true;
					let Want = dup_has_desktop_image(Info.LastPresentTime, Info.AccumulatedFrames);
					let mut Image = false;
					let mut Bad: Option<String> = None;
					let Whole = !self.has_image || self.fresh;
					if Want {
						match Res.take().and_then(|X| X.cast::<ID3D11Texture2D>().ok()) {
							Some(Tex) => {
								let mut Td = D3D11_TEXTURE2D_DESC::default();
								Tex.GetDesc(&mut Td);
								let Hdr = Td.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
								let EffRot = dup_frame_rotation(Td.Width, Td.Height, self.mode_w, self.mode_h, self.rotation);
								if !(Hdr || Td.Format == DXGI_FORMAT_B8G8R8A8_UNORM) || EffRot.is_none() {
									Bad = Some(format!(
										"the duplicated frame is {}x{} {:?}, not {}x{} B8G8R8A8 or FP16",
										Td.Width, Td.Height, Td.Format, self.mode_w, self.mode_h
									));
								} else {
									let EffRot = EffRot.unwrap();
									if self.mirror.as_ref().is_none_or(|M| (M.w, M.h, M.hdr.is_some(), M.rotation) != (Td.Width, Td.Height, Hdr, EffRot)) {
										let Made = if Hdr { Source::new_hdr(G, Td.Width, Td.Height, sdr_white_level(&self.output)) } else { Source::new(G, Td.Width, Td.Height, None) };
										match Made {
											Ok(mut M) => {
												M.rotation = EffRot;
												self.mirror = Some(M);
											}
											Err(E) => Bad = Some(format!("the mirror for this desktop's colour format could not be made: {E}")),
										}
									}
									if Bad.is_none()
										&& let Some(M) = &self.mirror
									{
										G.ctx.CopyResource(&M.tex, &Tex);
										Image = true;
										self.has_image = true;
									}
								}
							}
							None => Bad = Some("Desktop Duplication delivered a frame without a GPU texture".into()),
						}
					}
					drop(Res);
					let MRot = self.mirror.as_ref().map_or(Rotation::Identity, |M| M.rotation);
					let Dirty = match dup_dirty(Image, Whole, Info.AccumulatedFrames, || frame_dirty(&Dup, &Info)) {
						Dirty::Rects(Rs) if MRot != Rotation::Identity => {
							let (Tw, Th) = self.mirror.as_ref().map_or((0, 0), |M| (M.w as i32, M.h as i32));
							Dirty::Rects(Rs.into_iter().map(|R| unrotate_rect(R, MRot, Tw, Th)).collect())
						}
						Other => Other,
					};
					let _ = Dup.ReleaseFrame();
					if let Some(Why) = Bad {
						return Err(MonError::Monitor(Why));
					}
					self.broken_since = None;
					self.backoff = BACKOFF_FIRST;
					if Image {
						self.last_taken = Some(Instant::now());
						self.fresh = false;
						return Ok(Pumped::Waited { frame: true, image: true, dirty: Dirty });
					}
					if !self.has_image || self.fresh {
						continue;
					}
					self.last_taken = Some(Instant::now());
					return Ok(Pumped::Waited { frame: true, image: false, dirty: Dirty::none() });
				}
				Err(E) if E.code() == DXGI_ERROR_WAIT_TIMEOUT => {
					self.broken_since = None;
					self.backoff = BACKOFF_FIRST;
					return Ok(Pumped::Waited { frame: WaitedFrame, image: false, dirty: Dirty::none() });
				}
				Err(E) if is_device_lost(&E) => return Err(MonError::Device(format!("device lost while capturing the screen: {E}"))),
				Err(E) if E.code() == DXGI_ERROR_ACCESS_LOST => return self.broken(format!("the screen capture was lost: {E}"), Instant::now(), true),
				Err(E) => return self.broken(format!("AcquireNextFrame failed: {E}"), Instant::now(), E.code() == E_ACCESSDENIED),
			}
		}
		Ok(Pumped::Waited { frame: WaitedFrame, image: false, dirty: Dirty::none() })

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn adapters_are_the_same_only_when_both_halves_of_the_id_match() {

		let L = |Lo, Hi| LUID { LowPart: Lo, HighPart: Hi };
		assert!(same_adapter(L(1, 0), L(1, 0)));
		assert!(!same_adapter(L(1, 0), L(2, 0)));
		assert!(!same_adapter(L(1, 0), L(1, 1)));

	}

	#[test]
	fn a_duplication_frame_that_stands_for_several_is_taken_as_changed_everywhere() {

		let Rects = || Dirty::Rects(vec![RECT { left: 1, top: 2, right: 3, bottom: 4 }]);
		assert!(matches!(dup_dirty(true, false, 1, Rects), Dirty::Rects(_)));
		assert!(matches!(dup_dirty(true, false, 2, || panic!("not read")), Dirty::All));
		assert!(matches!(dup_dirty(true, false, 7, || panic!("not read")), Dirty::All));
		assert!(matches!(dup_dirty(true, false, 0, || panic!("not read")), Dirty::All));
		assert!(matches!(dup_dirty(true, true, 1, || panic!("not read")), Dirty::All));
		assert!(matches!(dup_dirty(false, false, 5, || panic!("not read")), Dirty::Rects(r) if r.is_empty()));

	}

	#[test]
	fn dirty_rects_unrotate_from_panel_to_desktop_coordinates() {

		let R = RECT { left: 10, top: 20, right: 30, bottom: 50 };
		assert_eq!(unrotate_rect(R, Rotation::Identity, 1920, 1080), R);
		assert_eq!(unrotate_rect(R, Rotation::Deg90, 1920, 1080), RECT { left: 1030, top: 10, right: 1060, bottom: 30 });
		assert_eq!(unrotate_rect(R, Rotation::Deg180, 1920, 1080), RECT { left: 1890, top: 1030, right: 1910, bottom: 1060 });
		assert_eq!(unrotate_rect(R, Rotation::Deg270, 1920, 1080), RECT { left: 20, top: 1890, right: 50, bottom: 1910 });

	}

	#[test]
	fn dup_frame_rotation_accepts_scanout_and_upright_rotated_frames() {

		assert_eq!(dup_frame_rotation(1600, 900, 900, 1600, Rotation::Deg90), Some(Rotation::Deg90));
		assert_eq!(dup_frame_rotation(900, 1600, 900, 1600, Rotation::Deg90), Some(Rotation::Identity));
		assert_eq!(dup_frame_rotation(800, 600, 900, 1600, Rotation::Deg90), None);

		assert_eq!(dup_frame_rotation(1920, 1080, 1080, 1920, Rotation::Deg270), Some(Rotation::Deg270));
		assert_eq!(dup_frame_rotation(1080, 1920, 1080, 1920, Rotation::Deg270), Some(Rotation::Identity));

		assert_eq!(dup_frame_rotation(1920, 1080, 1920, 1080, Rotation::Identity), Some(Rotation::Identity));
		assert_eq!(dup_frame_rotation(1920, 1080, 1920, 1080, Rotation::Deg180), Some(Rotation::Deg180));
		assert_eq!(dup_frame_rotation(1080, 1920, 1920, 1080, Rotation::Identity), None);

	}

	#[test]
	fn dup_ignores_cursor_only_zero_present_frames() {

		assert!(!dup_has_desktop_image(0, 0));
		assert!(dup_has_desktop_image(12345, 0));
		assert!(dup_has_desktop_image(0, 1));
		assert!(dup_has_desktop_image(12345, 2));

	}
}
