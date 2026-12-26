use std::path::Path;

use super::model::IconSource;
use crate::thumbs::{Bgra, Kind};

pub fn request_size(Px: u32) -> u32 {
	[32u32, 48, 64, 96, 128, 256].into_iter().find(|&S| S >= Px).unwrap_or(256)
}

pub fn icon_bgra(Src: &IconSource, Px: u32) -> anyhow::Result<Bgra> {
	Ok(fit_square(&raw_icon(Src, Px)?, Px))
}

pub(super) fn raw_icon(Src: &IconSource, Px: u32) -> anyhow::Result<Bgra> {
	raw_icon_in(Src, Px, false)
}

fn raw_icon_in(Src: &IconSource, Px: u32, First: bool) -> anyhow::Result<Bgra> {

	anyhow::ensure!((1..=1024).contains(&Px), "icon size {Px} out of range");
	let Shell = |P: &Path| on_shell_thread(P.to_path_buf(), request_size(Px), First);
	let Got = match Src {
		IconSource::File(P) => Shell(P)?,
		IconSource::Shell(Name) => Shell(Path::new(Name))?,
		IconSource::Packaged(Id) => Shell(Path::new(&crate::apps::parsing_of(Id)))?,
		IconSource::Resource { file: File, .. } if crate::folder_custom::icon_on_another_computer(File, None) => {
			anyhow::bail!("the icon file is on another computer")
		}
		IconSource::Resource { file: File, index: Index } => match extract_resource(File, *Index, Px) {
			Some(B) => B,
			None => Shell(File)?,
		},
		IconSource::Window(Hwnd) => window_icon(*Hwnd, Px).ok_or_else(|| anyhow::anyhow!("window {Hwnd:#x} has no icon"))?,
	};
	Ok(Got)

}

pub fn icon_bgra_chain(Srcs: &[IconSource], Px: u32) -> anyhow::Result<Bgra> {

	let mut FirstError = None;
	for Src in Srcs {
		let T = std::time::Instant::now();
		log::debug!("dock icon: asking {Src:?} at {Px} px on tid {}", unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
		if let IconSource::Packaged(Id) = Src
			&& let Some(Logo) = super::iconload::package_logo(Id, Px)
		{
			log::debug!("dock icon: {Src:?} gave its package's logo in {:?}", T.elapsed());
			return Ok(fit_square(&Logo.bgra, Px));
		}
		match raw_icon_in(Src, Px, true).map(|B| fit_square(&B, Px)) {
			Ok(B) => {
				log::debug!("dock icon: {Src:?} gave a picture in {:?}", T.elapsed());
				return Ok(B);
			}
			Err(E) => {
				log::debug!("dock icon: {Src:?} failed in {:?}: {E:#}", T.elapsed());
				FirstError.get_or_insert(E);
			}
		}
	}
	Err(FirstError.unwrap_or_else(|| anyhow::anyhow!("no icon source")))

}

fn shell_icon(P: &Path, Size: u32) -> anyhow::Result<Bgra> {

	const E_PENDING: i32 = 0x8000_000Au32 as i32;
	let mut Tries = 0;
	loop {
		match crate::thumbs::get_image(P, Size, Kind::Icon) {
			Err(E) if Tries < 8 && E.downcast_ref::<windows::core::Error>().is_some_and(|W| W.code().0 == E_PENDING) => {
				Tries += 1;
				std::thread::sleep(std::time::Duration::from_millis(25));
			}
			Other => return Other,
		}
	}

}

const SHELL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);
const SHELL_QUEUE_CAP: std::time::Duration = std::time::Duration::from_secs(60);

fn on_shell_thread(P: std::path::PathBuf, Size: u32, First: bool) -> anyhow::Result<Bgra> {

	let Ask = move || shell_icon(&P, Size);
	let Got = if First { crate::sta::call_first_from_start(SHELL_TIMEOUT, SHELL_QUEUE_CAP, Ask) } else { crate::sta::call_from_start(SHELL_TIMEOUT, SHELL_QUEUE_CAP, Ask) };
	match Got {
		Some(R) => R,
		None => anyhow::bail!("the shell did not give the icon in {SHELL_TIMEOUT:?}"),
	}

}

pub fn to_rgba(B: &Bgra) -> Vec<u8> {

	let mut V = B.data.clone();
	for P in V.as_chunks_mut::<4>().0.iter_mut() {
		P.swap(0, 2);
	}
	V

}

pub fn fit_square(Img: &Bgra, Px: u32) -> Bgra {

	if Img.width == Px && Img.height == Px && Img.data.len() == (Px * Px * 4) as usize {
		return Img.clone();
	}
	let mut Out = Bgra { width: Px, height: Px, data: vec![0; (Px * Px * 4) as usize] };
	if Img.width == 0 || Img.height == 0 || Img.data.len() < (Img.width * Img.height * 4) as usize {
		return Out;
	}
	let K = Px as f32 / Img.width.max(Img.height) as f32;
	let Dw = ((Img.width as f32 * K).round() as u32).clamp(1, Px);
	let Dh = ((Img.height as f32 * K).round() as u32).clamp(1, Px);
	let Scaled = resample(Img, Dw, Dh);
	let (Ox, Oy) = ((Px - Dw) / 2, (Px - Dh) / 2);
	for Y in 0..Dh {
		let From = (Y * Dw * 4) as usize;
		let To = (((Y + Oy) * Px + Ox) * 4) as usize;
		Out.data[To..To + (Dw * 4) as usize].copy_from_slice(&Scaled[From..From + (Dw * 4) as usize]);
	}
	Out

}

fn resample(Src: &Bgra, Dw: u32, Dh: u32) -> Vec<u8> {

	let (Sw, Sh) = (Src.width as usize, Src.height as usize);
	let Pre: Vec<[f32; 4]> = Src
		.data
		.as_chunks::<4>().0.iter()
		.take(Sw * Sh)
		.map(|P| {
			let a = P[3] as f32 / 255.0;
			[P[0] as f32 * a, P[1] as f32 * a, P[2] as f32 * a, a * 255.0]
		})
		.collect();
	let at = |X: isize, Y: isize| Pre[Y.clamp(0, Sh as isize - 1) as usize * Sw + X.clamp(0, Sw as isize - 1) as usize];
	let (Fx, Fy) = (Sw as f32 / Dw as f32, Sh as f32 / Dh as f32);
	let mut Out = vec![0u8; (Dw * Dh * 4) as usize];
	for Dy in 0..Dh as usize {
		for Dx in 0..Dw as usize {
			let mut Acc = [0f32; 4];
			if Fx > 1.0 || Fy > 1.0 {
				let (X0, X1) = (Dx as f32 * Fx, (Dx + 1) as f32 * Fx);
				let (Y0, Y1) = (Dy as f32 * Fy, (Dy + 1) as f32 * Fy);
				let mut Wsum = 0.0;
				let mut Y = Y0.floor() as isize;
				while (Y as f32) < Y1 && (Y as usize) < Sh {
					let Wy = (Y1.min(Y as f32 + 1.0) - Y0.max(Y as f32)).max(0.0);
					let mut X = X0.floor() as isize;
					while (X as f32) < X1 && (X as usize) < Sw {
						let Wx = (X1.min(X as f32 + 1.0) - X0.max(X as f32)).max(0.0);
						let W = Wx * Wy;
						let P = at(X, Y);
						for c in 0..4 {
							Acc[c] += P[c] * W;
						}
						Wsum += W;
						X += 1;
					}
					Y += 1;
				}
				if Wsum > 0.0 {
					for a in &mut Acc {
						*a /= Wsum;
					}
				}
			} else {
				let (Cx, Cy) = ((Dx as f32 + 0.5) * Fx - 0.5, (Dy as f32 + 0.5) * Fy - 0.5);
				let (X0, Y0) = (Cx.floor(), Cy.floor());
				let (Tx, Ty) = (Cx - X0, Cy - Y0);
				let (X0, Y0) = (X0 as isize, Y0 as isize);
				let (P00, P10, P01, P11) = (at(X0, Y0), at(X0 + 1, Y0), at(X0, Y0 + 1), at(X0 + 1, Y0 + 1));
				for c in 0..4 {
					Acc[c] = (P00[c] * (1.0 - Tx) + P10[c] * Tx) * (1.0 - Ty) + (P01[c] * (1.0 - Tx) + P11[c] * Tx) * Ty;
				}
			}
			let a = Acc[3];
			let O = (Dy * Dw as usize + Dx) * 4;
			if a > 0.0 {
				let Un = 255.0 / a;
				Out[O] = (Acc[0] * Un).round().clamp(0.0, 255.0) as u8;
				Out[O + 1] = (Acc[1] * Un).round().clamp(0.0, 255.0) as u8;
				Out[O + 2] = (Acc[2] * Un).round().clamp(0.0, 255.0) as u8;
				Out[O + 3] = a.round().clamp(0.0, 255.0) as u8;
			}
		}
	}
	Out

}

pub(crate) fn extract_resource(File: &Path, Index: i32, Px: u32) -> Option<Bgra> {

	use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};
	let W = crate::wide::wide(File);
	let mut Buf = [0u16; 260];
	let N = W.len().min(Buf.len() - 1);
	Buf[..N].copy_from_slice(&W[..N]);
	let mut Icons = [HICON::default()];
	let Got = unsafe { PrivateExtractIconsW(&Buf, Index, Px as i32, Px as i32, Some(&mut Icons), None, 0) };
	if Got == 0 || Got == u32::MAX || Icons[0].is_invalid() {
		return None;
	}
	let R = hicon_to_bgra(Icons[0]);
	unsafe {
		let _ = DestroyIcon(Icons[0]);
	}
	R

}

fn is_stock_app_icon(Icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
	unsafe { LoadIconW(None, IDI_APPLICATION).is_ok_and(|Stock| Icon.0 == Stock.0) }

}

pub(super) fn asked_icon(Hwnd: isize) -> Option<isize> {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{ICON_BIG, ICON_SMALL2, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_GETICON};
	let Ask = |kind: u32| {
		let mut Out = 0usize;
		let R = unsafe { SendMessageTimeoutW(HWND(Hwnd as *mut _), WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut Out)) };
		(R.0 != 0).then_some(if Out != 0 && is_stock_app_icon(windows::Win32::UI::WindowsAndMessaging::HICON(Out as *mut _)) { 0 } else { Out as isize })
	};
	match Ask(ICON_BIG)? {
		0 => Ask(ICON_SMALL2),
		Icon => Some(Icon),
	}

}

pub(super) fn window_icon(Hwnd: isize, Px: u32) -> Option<Bgra> {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, HICON};
	let H = HWND(Hwnd as *mut _);
	let Asked = asked_icon(Hwnd);
	super::iconwatch::read(Hwnd, Asked);
	let Class = |Idx| {
		let V = unsafe { GetClassLongPtrW(H, Idx) };
		(V != 0).then_some(HICON(V as *mut _)).filter(|&H| !is_stock_app_icon(H))
	};
	let Icon = Asked.filter(|I| *I != 0).map(|I| HICON(I as *mut _)).or_else(|| Class(GCLP_HICON)).or_else(|| Class(GCLP_HICONSM))?;
	let _ = Px;
	hicon_to_bgra(Icon)

}

pub(crate) fn hicon_to_bgra(Icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Bgra> {

	use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HGDIOBJ, ReleaseDC};
	use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
	unsafe {
		let mut Ii = ICONINFO::default();
		GetIconInfo(Icon, &mut Ii).ok()?;
		let Free = |Ii: &ICONINFO| {
			if !Ii.hbmColor.is_invalid() {
				let _ = DeleteObject(HGDIOBJ(Ii.hbmColor.0));
			}
			if !Ii.hbmMask.is_invalid() {
				let _ = DeleteObject(HGDIOBJ(Ii.hbmMask.0));
			}
		};
		if Ii.hbmColor.is_invalid() {
			Free(&Ii);
			return None;
		}
		let mut Bm = BITMAP::default();
		if GetObjectW(HGDIOBJ(Ii.hbmColor.0), size_of::<BITMAP>() as i32, Some(&mut Bm as *mut _ as *mut _)) == 0 || Bm.bmWidth <= 0 || Bm.bmHeight <= 0 {
			Free(&Ii);
			return None;
		}
		let (W, H) = (Bm.bmWidth as u32, Bm.bmHeight as u32);
		let Read = |Bmp: windows::Win32::Graphics::Gdi::HBITMAP| -> Option<Vec<u8>> {
			let mut Data = vec![0u8; crate::thumbs::bgra_bytes(W, H)?];
			let mut Bmi = BITMAPINFO {
				bmiHeader: BITMAPINFOHEADER {
					biSize: size_of::<BITMAPINFOHEADER>() as u32,
					biWidth: W as i32,
					biHeight: -(H as i32),
					biPlanes: 1,
					biBitCount: 32,
					biCompression: BI_RGB.0,
					..Default::default()
				},
				..Default::default()
			};
			let Dc = GetDC(None);
			let Lines = GetDIBits(Dc, Bmp, 0, H, Some(Data.as_mut_ptr() as *mut _), &mut Bmi, DIB_RGB_COLORS);
			ReleaseDC(None, Dc);
			(Lines as u32 == H).then_some(Data)
		};
		let Color = Read(Ii.hbmColor);
		let Mask = if Ii.hbmMask.is_invalid() { None } else { Read(Ii.hbmMask) };
		Free(&Ii);
		let mut Data = Color?;
		if Data.as_chunks::<4>().0.iter().all(|P| P[3] == 0) {
			for (I, P) in Data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
				let Opaque = Mask.as_ref().is_none_or(|M| M[I * 4] == 0);
				P[3] = if Opaque { 255 } else { 0 };
			}
		}
		Some(Bgra { width: W, height: H, data: Data })
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn solid(W: u32, H: u32, Bgra: [u8; 4]) -> Bgra {
		Bgra { width: W, height: H, data: Bgra.iter().copied().cycle().take((W * H * 4) as usize).collect() }
	}

	fn at(B: &Bgra, X: u32, Y: u32) -> [u8; 4] {

		let I = ((Y * B.width + X) * 4) as usize;
		[B.data[I], B.data[I + 1], B.data[I + 2], B.data[I + 3]]

	}

	#[test]
	fn request_sizes_are_the_next_size_up() {

		assert_eq!(request_size(16), 32);
		assert_eq!(request_size(44), 48);
		assert_eq!(request_size(56), 64);
		assert_eq!(request_size(84), 96);
		assert_eq!(request_size(500), 256);

	}

	#[test]
	fn the_exact_size_comes_back_unchanged() {

		let B = solid(44, 44, [10, 20, 30, 255]);
		let F = fit_square(&B, 44);
		assert_eq!((F.width, F.height), (44, 44));
		assert_eq!(F.data, B.data);

	}

	#[test]
	fn scaling_keeps_a_solid_colour_and_its_alpha() {
		for (From, To) in [(64u32, 44u32), (256, 44), (48, 44), (32, 44), (44, 84)] {
			let F = fit_square(&solid(From, From, [10, 200, 90, 255]), To);
			assert_eq!((F.width, F.height), (To, To));
			for (X, Y) in [(0, 0), (To / 2, To / 2), (To - 1, To - 1)] {
				assert_eq!(at(&F, X, Y), [10, 200, 90, 255], "{From} -> {To} at {X},{Y}");
			}
			let T = fit_square(&solid(From, From, [40, 60, 80, 128]), To);
			let P = at(&T, To / 2, To / 2);
			assert_eq!(P[3], 128);
			assert!((P[0] as i32 - 40).abs() <= 1 && (P[1] as i32 - 60).abs() <= 1 && (P[2] as i32 - 80).abs() <= 1, "{P:?}");
		}
	}

	#[test]
	fn a_soft_edge_does_not_pick_up_a_dark_fringe() {

		let mut B = solid(64, 64, [0, 0, 0, 0]);
		for Y in 0..64 {
			for X in 0..30 {
				let I = ((Y * 64 + X) * 4) as usize;
				B.data[I..I + 4].copy_from_slice(&[0, 0, 255, 255]);
			}
		}
		let F = fit_square(&B, 44);
		let Edge = (0..44).map(|X| at(&F, X, 22)).find(|P| P[3] > 0 && P[3] < 255).expect("a partly covered pixel");
		assert!(Edge[2] >= 250 && Edge[0] <= 3, "the boundary is red, not dark red: {Edge:?}");
		assert_eq!(at(&F, 2, 22), [0, 0, 255, 255]);
		assert_eq!(at(&F, 40, 22)[3], 0);

	}

	#[test]
	fn a_wide_picture_is_centred_on_a_transparent_square() {

		let F = fit_square(&solid(64, 32, [1, 2, 3, 255]), 44);
		assert_eq!((F.width, F.height), (44, 44));
		assert_eq!(at(&F, 22, 22), [1, 2, 3, 255]);
		assert_eq!(at(&F, 22, 0)[3], 0, "above the picture");
		assert_eq!(at(&F, 22, 43)[3], 0, "below the picture");
		assert_eq!(at(&F, 0, 22)[3], 255, "the width is used in full");

	}

	#[test]
	fn nonsense_input_gives_a_transparent_square_not_a_panic() {

		let F = fit_square(&Bgra { width: 4, height: 4, data: vec![0; 3] }, 8);
		assert_eq!((F.width, F.height, F.data.len()), (8, 8, 256));
		assert!(F.data.iter().all(|&b| b == 0));
		assert!(icon_bgra(&IconSource::File("x".into()), 0).is_err());
		assert!(icon_bgra(&IconSource::Window(0), 44).is_err());

	}

	#[test]
	fn the_chain_takes_the_first_source_that_gives_a_picture() {

		let Good = IconSource::File(r"C:\Windows\explorer.exe".into());
		let Bad = IconSource::File(r"C:\no\such\program.exe".into());
		let NoWindow = IconSource::Window(0x7fff_0001);
		let Img = icon_bgra_chain(&[Bad.clone(), NoWindow.clone(), Good.clone()], 44).expect("the third source works");
		assert_eq!((Img.width, Img.height), (44, 44));
		assert_eq!(icon_bgra_chain(&[Good.clone(), Bad.clone()], 44).unwrap().data, icon_bgra(&Good, 44).unwrap().data, "the first that works is the one used");
		assert!(icon_bgra_chain(&[Bad, NoWindow], 44).is_err());
		assert!(icon_bgra_chain(&[], 44).is_err());

	}

	#[test]
	fn stock_app_icon_is_recognized() {

		use windows::Win32::UI::WindowsAndMessaging::{HICON, IDI_APPLICATION, LoadIconW};
		let Stock = unsafe { LoadIconW(None, IDI_APPLICATION) }.expect("stock IDI_APPLICATION icon");
		assert!(is_stock_app_icon(Stock));
		assert!(!is_stock_app_icon(HICON::default()));
		assert!(!is_stock_app_icon(HICON(1 as *mut _)));

	}

	#[test]
	fn rgba_swaps_red_and_blue() {

		let B = solid(1, 1, [1, 2, 3, 4]);
		assert_eq!(to_rgba(&B), vec![3, 2, 1, 4]);

	}

	#[test]
	fn a_program_has_an_icon_at_the_exact_size_with_alpha() {

		let Img = icon_bgra(&IconSource::File(r"C:\Windows\explorer.exe".into()), 44).unwrap();
		assert_eq!((Img.width, Img.height), (44, 44));
		assert!(Img.data.as_chunks::<4>().0.iter().any(|p| p[3] == 255), "something opaque");
		assert!(Img.data.as_chunks::<4>().0.iter().any(|p| p[3] < 255), "and something transparent around it");

	}

	#[test]
	fn the_recycle_bin_and_downloads_have_icons() {

		let Rb = icon_bgra(&IconSource::Shell("shell:RecycleBinFolder".into()), 56).unwrap();
		assert_eq!((Rb.width, Rb.height), (56, 56));
		assert!(Rb.data.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
		let Dl = icon_bgra(&super::super::model::Place::Downloads.icon_source(), 56).unwrap();
		assert!(Dl.data.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
		let Tm = icon_bgra(&super::super::model::Place::TaskManager.icon_source(), 56).unwrap();
		assert!(Tm.data.as_chunks::<4>().0.iter().any(|p| p[3] > 0));

	}

	#[test]
	fn an_icon_stored_in_a_file_is_found_by_index() {

		let Img = icon_bgra(&IconSource::Resource { file: r"C:\Windows\System32\shell32.dll".into(), index: 3 }, 44).unwrap();
		assert_eq!((Img.width, Img.height), (44, 44));
		assert!(Img.data.as_chunks::<4>().0.iter().any(|p| p[3] > 0));

	}

	#[test]
	fn a_packaged_app_has_an_icon() {

		let Img = icon_bgra(&IconSource::Packaged("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel".into()), 44);
		if let Ok(Img) = Img {
			assert_eq!((Img.width, Img.height), (44, 44));
		}

	}

	#[test]
	fn the_chain_draws_a_packaged_app_without_its_coloured_plate() {

		let Id = "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
		if super::super::iconload::package_logo(Id, 48).is_none() {
			return;
		}
		let Img = icon_bgra_chain(&[IconSource::Packaged(Id.into())], 48).unwrap();
		assert_eq!((Img.width, Img.height), (48, 48));
		assert!(Img.data.as_chunks::<4>().0.iter().any(|p| p[3] == 0), "transparent around the logo, not a plate");

	}
}
