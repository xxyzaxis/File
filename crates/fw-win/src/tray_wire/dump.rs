use super::notify::{nif_names, Nim};
use super::{TrayRequest, WireError, parse_copydata};
use std::fmt::Write;

pub const LOG_HEADER: &str = "# fw-win tray_spy log";

pub fn existing_log_acceptable(Head: &[u8]) -> bool {
	Head.is_empty() || Head.starts_with(LOG_HEADER.as_bytes())
}

pub fn hex_dump(Bytes: &[u8], MaxBytes: usize) -> String {

	let Shown = &Bytes[..Bytes.len().min(MaxBytes)];
	let mut Out = String::new();
	for (I, Chunk) in Shown.chunks(16).enumerate() {
		let _ = write!(Out, "{:04x} ", I * 16);
		for J in 0..16 {
			match Chunk.get(J) {
				Some(b) => {
					let _ = write!(Out, " {b:02x}");
				}
				None => Out.push_str("   "),
			}
			if J == 7 {
				Out.push(' ');
			}
		}
		Out.push_str("  |");
		Out.extend(Chunk.iter().map(|&b| if (0x20..0x7F).contains(&b) { b as char } else { '.' }));
		Out.push_str("|\n");
	}
	if Bytes.len() > Shown.len() {
		let _ = writeln!(Out, "... {} more bytes not shown", Bytes.len() - Shown.len());
	}
	Out

}

fn quoted(S: &str, MaxChars: usize) -> String {

	let mut Out = String::from("\"");
	for (N, C) in S.chars().enumerate() {
		if N >= MaxChars {
			Out.push_str("...");
			break;
		}
		match C {
			'"' => Out.push_str("\\\""),
			'\\' => Out.push_str("\\\\"),
			C if C.is_control() => {
				let _ = write!(Out, "\\u{{{:x}}}", C as u32);
			}
			C => Out.push(C),
		}
	}
	Out.push('"');
	Out

}

pub fn describe(Req: &TrayRequest) -> String {
	match Req {
		TrayRequest::Icon(R) => {
			let D = &R.data;
			let mut S = format!(
				"{} hwnd={:#x} uid={} flags={} eff={} cb={} tier={:?}",
				R.message.name(),
				D.hwnd,
				D.uid,
				nif_names(D.flags),
				nif_names(D.effective_flags()),
				D.cb_size,
				D.tier
			);
			let Layouts = D.sender_layouts();
			if !Layouts.is_empty() {
				let _ = write!(S, " cbSize-implies={}", Layouts.iter().map(|l| format!("{}bit/{:?}", l.bits, l.variant)).collect::<Vec<_>>().join("|"));
			}
			if let Some(Cb) = D.callback() {
				let _ = write!(S, " callback={Cb:#x}");
			}
			if let Some(I) = D.icon_handle() {
				let _ = write!(S, " icon={I:#x}");
			}
			if let Some(T) = D.tip_text() {
				let _ = write!(S, " tip={}", quoted(T, 80));
			}
			if let Some(St) = D.state_update() {
				let _ = write!(S, " state={:#x}/mask={:#x}", St.state, St.mask);
			}
			if let Some(b) = D.balloon() {
				let _ = write!(S, " balloon[{:?} title={} text={}]", b.kind, quoted(&b.title, 40), quoted(&b.text, 80));
			}
			if let super::IconKey::Guid(G) = D.key() {
				let _ = write!(S, " guid={G}");
			}
			if R.message == Nim::SetVersion {
				let _ = write!(S, " version={}", D.timeout_or_version);
			}
			if R.trailing_len > 0 {
				let _ = write!(S, " trailing={}B", R.trailing_len);
				if let Some(W) = R.trailing_word {
					let _ = write!(S, " (first word {W})");
				}
			}
			S
		}
		TrayRequest::AppBar(a) => format!(
			"{} hwnd={:#x} edge={:?} rect=({},{},{},{}) lparam={:#x} callback={:#x} pid={} shared={:#x} layout={:?} cbSize={:#x}",
			a.message.name(),
			a.hwnd,
			a.edge_kind(),
			a.rect.left,
			a.rect.top,
			a.rect.right,
			a.rect.bottom,
			a.lparam,
			a.callback_message,
			a.source_pid,
			a.shared_memory,
			a.layout,
			a.abd_cb_size
		),
		TrayRequest::ServiceObject(R) => format!("service-object clsid={} action={:?}", R.clsid, R.action),
		TrayRequest::IconRect(Q) => format!(
			"icon-rect message={} key={:?} magic={:#x} cbSize={}",
			Q.message,
			Q.key(),
			Q.magic,
			Q.cb_size
		),
	}
}

pub fn describe_block(DwData: usize, Bytes: &[u8]) -> String {
	match parse_copydata(DwData, Bytes) {
		Ok(R) => describe(&R),
		Err(E) => describe_error(DwData, &E),
	}
}

fn describe_error(DwData: usize, E: &WireError) -> String {
	format!("UNPARSED dwData={DwData}: {E}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_empty_or_own_logs_are_appended_to() {

		assert!(existing_log_acceptable(b""));
		assert!(existing_log_acceptable(LOG_HEADER.as_bytes()));
		assert!(existing_log_acceptable(format!("{LOG_HEADER}
[+0.000s] started
").as_bytes()));
		assert!(!existing_log_acceptable(b"Dear all,
"));
		assert!(!existing_log_acceptable(b"PK"));
		assert!(!existing_log_acceptable(&LOG_HEADER.as_bytes()[..LOG_HEADER.len() - 1]), "a prefix of the header is not the header");
		assert!(!existing_log_acceptable(b" # fw-win tray_spy log"));

	}
	use crate::tray_wire::notify::tests_support::golden_full;
	use crate::tray_wire::{appbar, rect, service, XorShift};

	#[test]
	fn hex_dump_format() {

		let D = hex_dump(&[0x23, 0x34, 0x75, 0x34, b'A', b'z', 0x00, 0x7F, 0x80], 100);
		assert_eq!(D, "0000  23 34 75 34 41 7a 00 7f  80                       |#4u4Az...|\n");

	}

	#[test]
	fn hex_dump_wraps_at_16_and_caps() {

		let Bytes: Vec<u8> = (0..40u8).collect();
		let D = hex_dump(&Bytes, 100);
		assert_eq!(D.lines().count(), 3);
		assert!(D.lines().nth(1).unwrap().starts_with("0010  10 11"));
		let Capped = hex_dump(&Bytes, 20);
		assert_eq!(Capped.lines().count(), 3, "two rows and the summary");
		assert!(Capped.ends_with("... 20 more bytes not shown\n"));
		assert_eq!(hex_dump(&[], 10), "");
		assert_eq!(hex_dump(&Bytes, 0), "... 40 more bytes not shown\n");

	}

	#[test]
	fn descriptions_of_each_kind() {

		let D = describe_block(1, &golden_full());
		assert!(D.starts_with("NIM_ADD hwnd=0x10abc uid=7 flags=MESSAGE|ICON|TIP|STATE|INFO|GUID"), "{D}");
		assert!(D.contains("tip=\"Tip text\""), "{D}");
		assert!(D.contains("guid={7820AE73-23E3-4229-82C1-E41CB67D5B9C}"), "{D}");
		assert!(D.contains("cbSize-implies=32bit/Full"), "{D}");
		assert!(D.contains("balloon[Info"), "{D}");
		let D = describe_block(0, &appbar::tests_support::golden_v3());
		assert!(D.starts_with("ABM_SETPOS hwnd=0x10def edge=Bottom rect=(-1920,1392,0,1440)"), "{D}");
		let D = describe_block(2, &service::tests_support::golden());
		assert!(D.contains("{35CEC8A3-2BE6-11D2-8773-92E220524153}") && D.contains("Enable"), "{D}");
		let D = describe_block(3, &rect::tests_support::golden());
		assert!(D.starts_with("icon-rect message=1"), "{D}");

	}

	#[test]
	fn errors_are_described_not_hidden() {

		assert!(describe_block(1, &[1, 2, 3]).starts_with("UNPARSED dwData=1: "));
		assert!(describe_block(9, &[]).contains("unknown dwData 9"));
		assert!(describe_block(1, &[0; 40]).contains("bad signature"));

	}

	#[test]
	fn hostile_text_is_escaped() {

		let mut Raw = golden_full();
		let Evil = "a\"b\\c\nd\u{7}";
		Raw[0x20..0x20 + 256].fill(0);
		crate::tray_wire::notify::tests_support::put_wide(&mut Raw, 0x20, Evil);
		let D = describe_block(1, &Raw);
		assert!(D.contains("tip=\"a\\\"b\\\\c\\u{a}d\\u{7}\""), "{D}");
		assert_eq!(D.lines().count(), 1, "one line per block, whatever the text holds");

	}

	#[test]
	fn long_text_is_cut() {

		let mut Raw = golden_full();
		Raw[0x20..0x20 + 256].fill(0);
		crate::tray_wire::notify::tests_support::put_wide(&mut Raw, 0x20, &"x".repeat(120));
		let D = describe_block(1, &Raw);
		assert!(D.contains(&format!("tip=\"{}...\"", "x".repeat(80))), "{D}");

	}

	#[test]
	fn describing_random_blocks_never_panics_and_stays_one_line() {

		let mut Rng = XorShift(31337);
		for _ in 0..5000 {
			let N = Rng.below(1100) as usize;
			let mut b = 0x3475_3423u32.to_le_bytes().to_vec();
			b.extend_from_slice(&(Rng.below(5) as u32).to_le_bytes());
			b.extend(Rng.bytes(N));
			let D = describe_block(Rng.below(5) as usize, &b);
			assert_eq!(D.lines().count(), 1, "{D:?}");
			let _ = hex_dump(&b, 64);
		}

	}
}
