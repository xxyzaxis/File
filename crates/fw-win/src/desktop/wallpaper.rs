use std::path::{Path, PathBuf};

use anyhow::Context;
use fw_core::desktop::geom::{Rect, Rgb};
use fw_core::desktop::placement::Position;
use fw_core::desktop::registry::RegRead;
use fw_core::desktop::wallpaper::{
	BackgroundKind, FileStamp, KEY_WALLPAPERS, MonitorWallpaper, SlideshowInfo, Source, Stamper, Wallpaper, read_registry, virtual_desktops,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
use windows::core::{PCWSTR, PWSTR};

pub trait DesktopWallpaperApi {
	fn monitor_count(&self) -> anyhow::Result<u32>;
	fn monitor_path(&self, Index: u32) -> anyhow::Result<String>;
	fn monitor_rect(&self, path: &str) -> anyhow::Result<Rect>;
	fn wallpaper(&self, path: &str) -> anyhow::Result<String>;
	fn position(&self) -> anyhow::Result<i32>;
	fn background(&self) -> anyhow::Result<u32>;
	fn slideshow(&self) -> anyhow::Result<(i32, i32, u32)>;
}

pub fn read_from_api(Api: &dyn DesktopWallpaperApi, Registry: &dyn RegRead) -> anyhow::Result<Wallpaper> {

	let n = Api.monitor_count().context("GetMonitorDevicePathCount")?;
	let mut Monitors = Vec::new();
	for I in 0..n {
		let path = Api.monitor_path(I).with_context(|| format!("GetMonitorDevicePathAt({I})"))?;
		let Ok(rect) = Api.monitor_rect(&path) else { continue };
		let Picture = Api.wallpaper(&path).ok().map(|S| S.trim().to_string()).filter(|S| !S.is_empty()).map(PathBuf::from);
		Monitors.push(MonitorWallpaper { device: path, rect, picture: Picture });
	}
	anyhow::ensure!(n == 0 || !Monitors.is_empty(), "GetMonitorRECT failed for all {n} monitor(s)");
	let Fallback = read_registry(Registry, &[]);
	let (Position, PositionAssumed) = match Api.position().ok().and_then(Position::from_dwpos) {
		Some(p) => (p, false),
		None => (Fallback.position, Fallback.position_assumed),
	};
	inherit_span_pictures(&mut Monitors, Position);
	let Slideshow = Api.slideshow().ok().map(|(State, Options, Tick)| SlideshowInfo::from_com(State, Options, Tick));
	let mut Kind = BackgroundKind::from_registry(Registry.dword(fw_core::desktop::registry::Hive::CurrentUser, KEY_WALLPAPERS, "BackgroundType"));
	if Kind == BackgroundKind::Picture && Slideshow.is_some_and(|S| S.running) {
		Kind = BackgroundKind::Slideshow;
	}
	Ok(Wallpaper {
		source: Source::DesktopWallpaperCom,
		monitors: Monitors,
		position: Position,
		position_assumed: PositionAssumed,
		background: Api.background().map(Rgb::from_colorref).unwrap_or(Fallback.background),
		kind: Kind,
		slideshow: Slideshow,
		per_desktop: virtual_desktops(Registry),
	})

}

fn inherit_span_pictures(Monitors: &mut [MonitorWallpaper], Position: Position) {

	if Position != Position::Span {
		return;
	}
	let Some(Shared) = Monitors.iter().find_map(|m| m.picture.clone()) else {
		return;
	};
	for m in Monitors {
		if m.picture.is_none() {
			m.picture = Some(Shared.clone());
		}
	}

}

struct ComApi(IDesktopWallpaper);

fn take_string(p: PWSTR) -> String {

	if p.is_null() {
		return String::new();
	}
	let S = unsafe { p.to_string() }.unwrap_or_default();
	unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
	S

}

impl DesktopWallpaperApi for ComApi {
	fn monitor_count(&self) -> anyhow::Result<u32> {
		Ok(unsafe { self.0.GetMonitorDevicePathCount()? })
	}
	fn monitor_path(&self, Index: u32) -> anyhow::Result<String> {
		Ok(take_string(unsafe { self.0.GetMonitorDevicePathAt(Index)? }))
	}
	fn monitor_rect(&self, path: &str) -> anyhow::Result<Rect> {

		let W = crate::wide::wide(path);
		let R = unsafe { self.0.GetMonitorRECT(PCWSTR(W.as_ptr()))? };
		Ok(Rect::new(R.left, R.top, R.right, R.bottom))

	}
	fn wallpaper(&self, path: &str) -> anyhow::Result<String> {

		let W = crate::wide::wide(path);
		Ok(take_string(unsafe { self.0.GetWallpaper(PCWSTR(W.as_ptr()))? }))

	}
	fn position(&self) -> anyhow::Result<i32> {
		Ok(unsafe { self.0.GetPosition()? }.0)
	}
	fn background(&self) -> anyhow::Result<u32> {
		Ok(unsafe { self.0.GetBackgroundColor()? }.0)
	}
	fn slideshow(&self) -> anyhow::Result<(i32, i32, u32)> {

		let State = unsafe { self.0.GetStatus()? }.0;
		let (mut Options, mut Tick) = (Default::default(), 0u32);
		unsafe { self.0.GetSlideshowOptions(&mut Options, &mut Tick)? };
		Ok((State, Options.0, Tick))

	}
}

pub fn next_slideshow_picture() -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::DSD_FORWARD;
	super::COM_ACTIVATION
		.call(super::SHELL_LIMIT, move || -> anyhow::Result<()> {
			let Obj: IDesktopWallpaper = unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.context("CoCreateInstance(DesktopWallpaper)")?;
			unsafe { Obj.AdvanceSlideshow(windows::core::PCWSTR::null(), DSD_FORWARD) }.context("AdvanceSlideshow")?;
			Ok(())
		})
		.map_err(|E| match E {
			super::GateError::Busy => anyhow::anyhow!("an earlier COM activation has not come back yet"),
			super::GateError::TimedOut => anyhow::anyhow!("the shell thread did not answer in time"),
		})?

}

pub fn read_com(Registry: std::sync::Arc<dyn RegRead + Send + Sync>) -> anyhow::Result<Wallpaper> {
	super::COM_ACTIVATION
		.call(super::SHELL_LIMIT, move || -> anyhow::Result<Wallpaper> {
			let Obj: IDesktopWallpaper = unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.context("CoCreateInstance(DesktopWallpaper)")?;
			read_from_api(&ComApi(Obj), Registry.as_ref())
		})
		.map_err(|E| match E {
			super::GateError::Busy => anyhow::anyhow!("an earlier COM activation has not come back yet"),
			super::GateError::TimedOut => anyhow::anyhow!("the shell thread did not answer in time"),
		})?
}

pub fn current(Registry: std::sync::Arc<dyn RegRead + Send + Sync>, Monitors: &[(String, Rect)]) -> Wallpaper {
	match read_com(Registry.clone()) {
		Ok(W) if !W.monitors.is_empty() => W,
		Ok(_) => read_registry(Registry.as_ref(), Monitors),
		Err(E) => {
			log::debug!("IDesktopWallpaper did not answer ({E:#}); reading the registry");
			read_registry(Registry.as_ref(), Monitors)
		}
	}
}

pub fn current_via(Route: fw_core::desktop::cover::bare::Route, Registry: std::sync::Arc<dyn RegRead + Send + Sync>, Monitors: &[(String, Rect)]) -> Wallpaper {

	use fw_core::desktop::cover::bare::Route;
	match Route {
		Route::ComThenRegistry => current(Registry, Monitors),
		Route::RegistryOnly => read_registry(Registry.as_ref(), Monitors),
	}

}

pub struct DiskStamper;

impl Stamper for DiskStamper {
	fn stamp(&self, path: &Path) -> Option<FileStamp> {

		let Md = std::fs::metadata(path).ok()?;
		let Ms = Md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
		Some(FileStamp { modified_ms: Ms, size: Md.len() })

	}
}

pub fn file_type(path: &Path) -> Option<&'static str> {

	use std::io::Read;
	let mut Head = [0u8; 16];
	let n = std::fs::File::open(path).ok()?.read(&mut Head).ok()?;
	fw_core::desktop::wallpaper::sniff_format(&Head[..n])

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::registry::MemRegistry;

	struct Fake {
		pics: Vec<(&'static str, Rect, Result<&'static str, ()>)>,
		position: Result<i32, ()>,
		color: Result<u32, ()>,
		slideshow: Result<(i32, i32, u32), ()>,
	}
	impl DesktopWallpaperApi for Fake {
		fn monitor_count(&self) -> anyhow::Result<u32> {
			Ok(self.pics.len() as u32)
		}
		fn monitor_path(&self, I: u32) -> anyhow::Result<String> {
			Ok(self.pics[I as usize].0.to_string())
		}
		fn monitor_rect(&self, p: &str) -> anyhow::Result<Rect> {
			Ok(self.pics.iter().find(|X| X.0 == p).unwrap().1)
		}
		fn wallpaper(&self, p: &str) -> anyhow::Result<String> {
			self.pics.iter().find(|X| X.0 == p).unwrap().2.map(|S| S.to_string()).map_err(|_| anyhow::anyhow!("E_FAIL"))
		}
		fn position(&self) -> anyhow::Result<i32> {
			self.position.map_err(|_| anyhow::anyhow!("E_POINTER"))
		}
		fn background(&self) -> anyhow::Result<u32> {
			self.color.map_err(|_| anyhow::anyhow!("E_FAIL"))
		}
		fn slideshow(&self) -> anyhow::Result<(i32, i32, u32)> {
			self.slideshow.map_err(|_| anyhow::anyhow!("E_FAIL"))
		}
	}

	fn reg() -> MemRegistry {
		MemRegistry::new().cu_string(fw_core::desktop::wallpaper::KEY_DESKTOP, "WallpaperStyle", "6").cu_string(fw_core::desktop::wallpaper::KEY_DESKTOP, "TileWallpaper", "0")
	}

	#[test]
	fn per_monitor_pictures_and_the_empty_string_of_s_false() {

		let Api = Fake {
			pics: vec![("\\\\?\\M1", Rect::new(0, 0, 1920, 1080), Ok(r"D:\a.png")), ("\\\\?\\M2", Rect::new(-1440, -560, 0, 2000), Ok("")), ("\\\\?\\M3", Rect::new(1920, 0, 3840, 1080), Err(()))],
			position: Ok(4),
			color: Ok(0x0052_00C3),
			slideshow: Ok((1, 0, 0)),
		};
		let W = read_from_api(&Api, &reg()).unwrap();
		assert_eq!(W.source, Source::DesktopWallpaperCom);
		assert_eq!(W.monitors.len(), 3);
		assert_eq!(W.monitors[0].picture.as_deref(), Some(Path::new(r"D:\a.png")));
		assert_eq!(W.monitors[1].picture, None, "S_FALSE / empty string: no picture on this monitor");
		assert_eq!(W.monitors[2].picture, None, "an error for one monitor does not fail the read");
		assert_eq!(W.monitors[1].rect, Rect::new(-1440, -560, 0, 2000));
		assert_eq!(W.position, Position::Fill, "the COM value wins over the registry's style 6 (fit)");
		assert!(!W.position_assumed);
		assert_eq!(W.background, Rgb(195, 0, 82));
		assert_eq!(W.kind, BackgroundKind::Picture);
		assert!(W.slideshow.is_some_and(|s| s.enabled && !s.running));

	}

	#[test]
	fn failures_fall_back_to_the_registry_values() {

		let Api = Fake { pics: vec![("M", Rect::new(0, 0, 10, 10), Ok(r"D:\a.png"))], position: Err(()), color: Err(()), slideshow: Err(()) };
		let W = read_from_api(&Api, &reg().cu_string(fw_core::desktop::wallpaper::KEY_COLORS, "Background", "1 2 3")).unwrap();
		assert_eq!(W.position, Position::Fit, "GetPosition failed: the registry's 6/0");
		assert_eq!(W.background, Rgb(1, 2, 3));
		assert!(W.slideshow.is_none());
		let Api = Fake { pics: vec![("M", Rect::new(0, 0, 10, 10), Ok(""))], position: Ok(77), color: Ok(0), slideshow: Ok((3, 1, 60_000)) };
		let W = read_from_api(&Api, &reg()).unwrap();
		assert_eq!(W.position, Position::Fit);
		assert_eq!(W.kind, BackgroundKind::Slideshow, "a running slideshow is reported as such");
		assert!(W.slideshow.unwrap().shuffle);

	}

	#[test]
	fn a_dead_object_is_an_error_not_an_empty_wallpaper() {

		struct Dead;
		impl DesktopWallpaperApi for Dead {
			fn monitor_count(&self) -> anyhow::Result<u32> {
				anyhow::bail!("RPC_E_SERVER_UNAVAILABLE")
			}
			fn monitor_path(&self, _: u32) -> anyhow::Result<String> {
				unreachable!()
			}
			fn monitor_rect(&self, _: &str) -> anyhow::Result<Rect> {
				unreachable!()
			}
			fn wallpaper(&self, _: &str) -> anyhow::Result<String> {
				unreachable!()
			}
			fn position(&self) -> anyhow::Result<i32> {
				unreachable!()
			}
			fn background(&self) -> anyhow::Result<u32> {
				unreachable!()
			}
			fn slideshow(&self) -> anyhow::Result<(i32, i32, u32)> {
				unreachable!()
			}
		}
		assert!(read_from_api(&Dead, &reg()).is_err());

	}

	#[test]
	fn file_types_from_bytes_in_a_temp_folder() {

		let Dir = std::env::temp_dir().join(format!("fw-wp-type-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Png = Dir.join("TranscodedWallpaper");
		std::fs::write(&Png, [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0]).unwrap();
		let Jpg = Dir.join("x.dat");
		std::fs::write(&Jpg, [0xFF, 0xD8, 0xFF, 0xE0, 0, 0]).unwrap();
		let Txt = Dir.join("t.png");
		std::fs::write(&Txt, b"hello").unwrap();
		assert_eq!(file_type(&Png), Some("png"));
		assert_eq!(file_type(&Jpg), Some("jpeg"));
		assert_eq!(file_type(&Txt), None);
		assert_eq!(file_type(&Dir.join("missing")), None);
		let St = DiskStamper.stamp(&Png).unwrap();
		assert_eq!(St.size, 10);
		assert!(DiskStamper.stamp(&Dir.join("missing")).is_none());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn span_inherits_shared_picture_for_monitors_with_empty_path() {

		let mut Monitors = vec![
			MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(r"C:\span.jpg")) },
			MonitorWallpaper { device: "B".into(), rect: Rect::new(1920, 0, 3000, 1600), picture: None },
		];
		inherit_span_pictures(&mut Monitors, Position::Span);
		assert_eq!(Monitors[1].picture, Some(PathBuf::from(r"C:\span.jpg")));

		let mut Fill = vec![
			MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(r"C:\a.jpg")) },
			MonitorWallpaper { device: "B".into(), rect: Rect::new(1920, 0, 3000, 1600), picture: None },
		];
		inherit_span_pictures(&mut Fill, Position::Fill);
		assert_eq!(Fill[1].picture, None, "non-Span modes keep per-monitor emptiness");

	}

	#[test]
	fn invalid_monitor_rect_is_skipped_without_dropping_active_monitors_wallpapers() {

		struct WithStaleMonitor;
		impl DesktopWallpaperApi for WithStaleMonitor {
			fn monitor_count(&self) -> anyhow::Result<u32> {
				Ok(3)
			}
			fn monitor_path(&self, I: u32) -> anyhow::Result<String> {
				Ok(["STALE", "PRIMARY", "SECONDARY"][I as usize].into())
			}
			fn monitor_rect(&self, p: &str) -> anyhow::Result<Rect> {
				match p {
					"STALE" => anyhow::bail!("disconnected monitor"),
					"PRIMARY" => Ok(Rect::new(0, 0, 2560, 1440)),
					_ => Ok(Rect::new(2560, 0, 4480, 1080)),
				}
			}
			fn wallpaper(&self, p: &str) -> anyhow::Result<String> {
				Ok(match p {
					"PRIMARY" => r"D:\one.jpg".into(),
					"SECONDARY" => r"D:\two.png".into(),
					_ => String::new(),
				})
			}
			fn position(&self) -> anyhow::Result<i32> {
				Ok(4)
			}
			fn background(&self) -> anyhow::Result<u32> {
				Ok(0)
			}
			fn slideshow(&self) -> anyhow::Result<(i32, i32, u32)> {
				Err(anyhow::anyhow!("none"))
			}
		}
		let W = read_from_api(&WithStaleMonitor, &reg()).unwrap();
		assert_eq!(W.source, Source::DesktopWallpaperCom);
		assert_eq!(W.monitors.len(), 2);
		assert_eq!(W.monitors[0].picture.as_deref(), Some(Path::new(r"D:\one.jpg")));
		assert_eq!(W.monitors[1].picture.as_deref(), Some(Path::new(r"D:\two.png")));

	}
}
