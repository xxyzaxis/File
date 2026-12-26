use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fw_win::shellfolder::{self, ShellChild};
use fw_win::thumbs::{self, Kind, Request, ThumbPool};

fn children(Parsing: &str) -> Vec<ShellChild> {

	let mut Got = Vec::new();
	if let Err(E) = shellfolder::list(Parsing, &|| false, &mut |B| Got.extend(B)) {
		println!("  could not list {Parsing}: {E:#}");
	}
	Got

}

fn child_named<'a>(Kids: &'a [ShellChild], Names: &[&str]) -> Option<&'a ShellChild> {
	Names.iter().find_map(|N| Kids.iter().find(|C| C.is_folder && C.name.eq_ignore_ascii_case(N)))
}

fn by_name_binds(Parsing: &str) -> bool {

	use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
	use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
	let W: Vec<u16> = Parsing.encode_utf16().chain(std::iter::once(0)).collect();
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::PCWSTR(W.as_ptr()), None).is_ok()
	}

}

fn child(Item: &windows::Win32::UI::Shell::IShellItem, Name: &str) -> Option<windows::Win32::UI::Shell::IShellItem> {

	use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SIGDN_NORMALDISPLAY};
	let En: IEnumShellItems = unsafe { Item.BindToHandler(None, &BHID_EnumItems).ok()? };
	loop {
		let mut Buf: [Option<IShellItem>; 1] = Default::default();
		let mut Got = 0u32;
		let _ = unsafe { En.Next(&mut Buf, Some(&mut Got)) };
		let C = Buf[0].take().filter(|_| Got == 1)?;
		let Shown = unsafe { C.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(|P| P.to_string().ok()) };
		if Shown.is_some_and(|s| s.eq_ignore_ascii_case(Name)) {
			return Some(C);
		}
	}

}

fn raw(Device: &str, Names: &[String]) {

	use windows::Win32::Foundation::SIZE;
	use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
	use windows::Win32::UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY};
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
	}
	let Pc: Vec<u16> = shellfolder::THIS_PC.encode_utf16().chain(std::iter::once(0)).collect();
	let Pc: IShellItem = unsafe { SHCreateItemFromParsingName(windows::core::PCWSTR(Pc.as_ptr()), None) }.expect("This PC");
	let Name = shellfolder::devices().into_iter().find(|D| D.name.to_lowercase().contains(Device)).expect("the device").name;
	let Phone = child(&Pc, &Name).expect("the device under This PC");
	let En: windows::Win32::UI::Shell::IEnumShellItems = unsafe { Phone.BindToHandler(None, &windows::Win32::UI::Shell::BHID_EnumItems) }.expect("storages");
	let mut Buf: [Option<IShellItem>; 1] = Default::default();
	let _ = unsafe { En.Next(&mut Buf, None) };
	let Storage = Buf[0].take().expect("a storage");
	let Camera = child(&Storage, "DCIM").and_then(|D| child(&D, "Camera")).expect("DCIM\\Camera");
	for N in Names {
		let Some(Item) = child(&Camera, N) else {
			println!("- {N}: not found");
			continue;
		};
		let F: IShellItemImageFactory = windows::core::Interface::cast(&Item).expect("an image factory");
		let T = Instant::now();
		let R = unsafe { F.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_RESIZETOFIT.0)) };
		println!("- {N}: {} after {} ms", if R.is_ok() { "a thumbnail" } else { "no thumbnail" }, T.elapsed().as_millis());
	}

}

fn main() {

	if std::env::args().nth(1).as_deref() == Some("raw") {
		let Args: Vec<String> = std::env::args().skip(2).collect();
		return raw(&Args[0].to_lowercase(), &Args[1..]);
	}
	let Arg = |I: usize| std::env::args().nth(I).unwrap_or_default();
	let Want = Arg(1).to_lowercase();
	let Count: usize = Arg(2).parse().unwrap_or(5);
	let Skip: usize = Arg(3).parse().unwrap_or(0);
	let Filter = if Arg(4).is_empty() { "pics".to_string() } else { Arg(4) };
	let Workers: usize = Arg(5).parse().unwrap_or(0);
	let Px: u32 = Arg(6).parse().unwrap_or(256);
	let Devices = shellfolder::devices();
	println!("devices: {:?}", Devices.iter().map(|D| &D.name).collect::<Vec<_>>());
	let Some(Device) = Devices.iter().find(|D| Want.is_empty() || D.name.to_lowercase().contains(&Want)) else {
		println!("no portable device under This PC (is the phone connected, unlocked and in file transfer mode?)");
		std::process::exit(2);
	};
	println!("device: {} = {}", Device.name, Device.parsing);
	let Storages = children(&Device.parsing);
	println!("storages: {:?}", Storages.iter().map(|s| &s.name).collect::<Vec<_>>());
	let Some(Camera) = Storages.iter().find_map(|s| {
		let Dcim = children(&s.parsing);
		let Dcim = child_named(&Dcim, &["DCIM"])?;
		let Kids = children(&Dcim.parsing);
		child_named(&Kids, &["Camera"]).cloned()
	}) else {
		println!("no DCIM\\Camera on the device (a locked phone shows no storage)");
		std::process::exit(3);
	};
	println!("camera: {}", Camera.parsing);
	let T = Instant::now();
	let Items = children(&Camera.parsing);
	let Is = |C: &ShellChild, Exts: &[&str]| Exts.iter().any(|X| C.name.to_lowercase().ends_with(X));
	let (Pics, Vids) = (&[".jpg", ".jpeg", ".heic", ".png", ".dng"][..], &[".mp4", ".mov", ".3gp"][..]);
	println!(
		"{} items listed in {} ms ({} pictures, {} videos)",
		Items.len(),
		T.elapsed().as_millis(),
		Items.iter().filter(|C| Is(C, Pics)).count(),
		Items.iter().filter(|C| Is(C, Vids)).count()
	);
	let Chosen: Vec<&ShellChild> = Items
		.iter()
		.filter(|C| !C.is_folder)
		.filter(|C| match Filter.as_str() {
			"videos" => Is(C, Vids),
			"all" => Is(C, Pics) || Is(C, Vids),
			_ => Is(C, Pics),
		})
		.skip(Skip)
		.take(Count)
		.collect();
	if let Some(First) = Chosen.first() {
		println!("by name, the shell takes the parsing name back: {} (the folder's: {})", by_name_binds(&First.parsing), by_name_binds(&Camera.parsing));
	}
	let Icon = Chosen.first().and_then(|P| thumbs::get_image(Path::new(&P.parsing), 256, Kind::Icon).ok());
	let LooksRight = |B: &thumbs::Bgra| {
		let IsIcon = Icon.as_ref().is_some_and(|I| I.width == B.width && I.height == B.height && I.data == B.data);
		!IsIcon && B.width > 0 && B.height > 0 && B.data.chunks_exact(4).any(|Px| Px[3] > 0)
	};
	let Started = Instant::now();
	let mut Good = 0;
	if Workers == 0 {
		for P in &Chosen {
			let T = Instant::now();
			let R = thumbs::get_image(Path::new(&P.parsing), Px, Kind::Thumbnail);
			let Ms = T.elapsed().as_millis();
			match R {
				Ok(B) => {
					let IsOk = LooksRight(&B);
					Good += usize::from(IsOk);
					println!("- {}: {}x{} in {Ms} ms{}", P.name, B.width, B.height, if IsOk { "" } else { " = THE TYPE'S ICON" });
				}
				Err(E) => println!("- {}: error after {Ms} ms: {E:#}", P.name),
			}
		}
	} else {
		let (Tx, Rx) = crossbeam_channel::unbounded();
		let Pool = ThumbPool::new(Workers, move |R| {
			let _ = Tx.send(R);
		});
		for (I, P) in Chosen.iter().enumerate() {
			Pool.request(Request::new(I as u64, PathBuf::from(&P.parsing), Px, Kind::Thumbnail));
		}
		for _ in 0..Chosen.len() {
			let Ok(R) = Rx.recv_timeout(Duration::from_secs(120)) else {
				println!("no answer within two minutes");
				break;
			};
			let Name = &Chosen[R.key as usize].name;
			match R.image {
				Some(B) => {
					let IsOk = LooksRight(&B);
					Good += usize::from(IsOk);
					println!("- {Name}: {}x{} waited {} ms, took {} ms{}", B.width, B.height, R.waited.as_millis(), R.took.as_millis(), if IsOk { "" } else { " = THE TYPE'S ICON" });
				}
				None => println!("- {Name}: NO PICTURE (dropped {}) waited {} ms, took {} ms", R.dropped, R.waited.as_millis(), R.took.as_millis()),
			}
		}
	}
	println!("{Good} of {} got a thumbnail in {} ms", Chosen.len(), Started.elapsed().as_millis());
	std::process::exit(if !Chosen.is_empty() && Good == Chosen.len() { 0 } else { 1 });

}
