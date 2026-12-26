#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestEntry {
	pub number: u32,
	pub pin: Option<u32>,
	pub last_used: u64,
	pub uses: u32,
	pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestList {
	pub version: u32,
	pub declared_entries: u32,
	pub declared_pinned: u32,
	pub entries: Vec<DestEntry>,
}

impl DestList {
	pub fn pinned(&self) -> Vec<&DestEntry> {

		let mut P: Vec<&DestEntry> = self.entries.iter().filter(|E| E.pin.is_some()).collect();
		P.sort_by_key(|E| E.pin);
		P

	}

	pub fn recent(&self) -> Vec<&DestEntry> {

		let mut R: Vec<&DestEntry> = self.entries.iter().filter(|E| E.pin.is_none()).collect();
		R.sort_by_key(|E| std::cmp::Reverse(E.last_used));
		R

	}
}

pub(super) fn utf16_le(Raw: &[u8]) -> String {

	let Units: Vec<u16> = Raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
	String::from_utf16_lossy(&Units)

}

fn u16_at(B: &[u8], At: usize) -> Option<u16> {
	Some(u16::from_le_bytes(B.get(At..At + 2)?.try_into().ok()?))
}
fn u32_at(B: &[u8], At: usize) -> Option<u32> {
	Some(u32::from_le_bytes(B.get(At..At + 4)?.try_into().ok()?))
}
fn u64_at(B: &[u8], At: usize) -> Option<u64> {
	Some(u64::from_le_bytes(B.get(At..At + 8)?.try_into().ok()?))
}

pub fn parse(Bytes: &[u8]) -> Option<DestList> {

	let Version = u32_at(Bytes, 0)?;
	let Declared = u32_at(Bytes, 4)?;
	let DeclaredPinned = u32_at(Bytes, 8)?;
	if !(1..=16).contains(&Version) || Bytes.len() < 32 {
		return None;
	}
	let Cap = (Bytes.len() - 32) / 114;
	let mut Entries = Vec::new();
	let mut At = 32usize;
	for _ in 0..(Declared as usize).min(Cap) {
		let Some(E) = entry(Bytes, At, Version) else { break };
		At = E.1;
		Entries.push(E.0);
	}
	Some(DestList { version: Version, declared_entries: Declared, declared_pinned: DeclaredPinned, entries: Entries })

}

fn entry(B: &[u8], At: usize, Version: u32) -> Option<(DestEntry, usize)> {

	let Number = u32_at(B, At + 88)?;
	let LastUsed = u64_at(B, At + 100)?;
	let PinRaw = u32_at(B, At + 108)? as i32;
	let (Uses, LenAt, PathAt) = if Version == 1 { (0, At + 112, At + 114) } else { (u32_at(B, At + 116)?, At + 128, At + 130) };
	let Chars = u16_at(B, LenAt)? as usize;
	let Raw = B.get(PathAt..PathAt + Chars * 2)?;
	let Path = utf16_le(Raw);
	let PathEnd = PathAt + Chars * 2;
	let Next = if Version == 1 {
		PathEnd
	} else {
		let Extra = u32_at(B, PathEnd).map_or(0, |N| N as usize);
		let End = PathEnd + 4 + Extra;
		if End > B.len() && Extra != 0 {
			return None;
		}
		End.min(B.len())
	};
	Some((DestEntry { number: Number, pin: (PinRaw >= 0).then_some(PinRaw as u32), last_used: LastUsed, uses: Uses, path: Path }, Next))

}

#[cfg(test)]
pub fn build(Version: u32, Entries: &[DestEntry]) -> Vec<u8> {
	build_with_extra(Version, Entries, &[])
}

#[cfg(test)]
pub fn build_with_extra(Version: u32, Entries: &[DestEntry], Extra: &[usize]) -> Vec<u8> {

	let mut Out = vec![0u8; 32];
	Out[0..4].copy_from_slice(&Version.to_le_bytes());
	Out[4..8].copy_from_slice(&(Entries.len() as u32).to_le_bytes());
	let Pinned = Entries.iter().filter(|E| E.pin.is_some()).count() as u32;
	Out[8..12].copy_from_slice(&Pinned.to_le_bytes());
	for (I, E) in Entries.iter().enumerate() {
		let Units: Vec<u16> = E.path.encode_utf16().collect();
		let Fixed = if Version == 1 { 114 } else { 130 };
		let mut V = vec![0u8; Fixed];
		for (I, B) in V.iter_mut().enumerate().take(88) {
			*B = (I as u8).wrapping_mul(7).wrapping_add(1);
		}
		V[88..92].copy_from_slice(&E.number.to_le_bytes());
		V[100..108].copy_from_slice(&E.last_used.to_le_bytes());
		let Pin = E.pin.map_or(-1i32, |P| P as i32);
		V[108..112].copy_from_slice(&Pin.to_le_bytes());
		if Version == 1 {
			V[112..114].copy_from_slice(&(Units.len() as u16).to_le_bytes());
		} else {
			V[112..116].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
			V[116..120].copy_from_slice(&E.uses.to_le_bytes());
			V[128..130].copy_from_slice(&(Units.len() as u16).to_le_bytes());
		}
		for U in &Units {
			V.extend_from_slice(&U.to_le_bytes());
		}
		if Version != 1 {
			let N = Extra.get(I).copied().unwrap_or(0);
			V.extend_from_slice(&(N as u32).to_le_bytes());
			V.extend((0..N).map(|K| 0x31u8.wrapping_add(K as u8)));
		}
		Out.extend(V);
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn e(Number: u32, Pin: Option<u32>, LastUsed: u64, Path: &str) -> DestEntry {
		DestEntry { number: Number, pin: Pin, last_used: LastUsed, uses: Number * 3, path: Path.into() }
	}

	fn sample() -> Vec<DestEntry> {
		vec![
			e(5, None, 1_000, r"C:\docs\old.txt"),
			e(2, Some(1), 500, r"C:\docs\second pin.txt"),
			e(9, None, 3_000, r"C:\docs\newest ünïcode.txt"),
			e(1, Some(0), 200, r"C:\docs\first pin.txt"),
			e(7, None, 2_000, ""),
		]
	}

	#[test]
	fn a_windows_10_list_round_trips_with_its_pins_in_order_and_the_rest_newest_first() {

		let D = parse(&build(3, &sample())).unwrap();
		assert_eq!((D.version, D.declared_pinned, D.entries.len()), (3, 2, 5));
		assert_eq!(D.entries[2], sample()[2], "every field survives, the non-ASCII path too");
		assert_eq!(D.pinned().iter().map(|e| e.number).collect::<Vec<_>>(), vec![1, 2], "pin 0 before pin 1, not file order");
		assert_eq!(D.recent().iter().map(|e| e.number).collect::<Vec<_>>(), vec![9, 7, 5]);

	}

	#[test]
	fn an_entry_with_an_extra_block_after_its_path_does_not_swallow_the_next_entries() {

		let Rows = sample();
		let D = parse(&build_with_extra(6, &Rows, &[2988, 0, 40, 0, 7])).unwrap();
		assert_eq!(D.entries, Rows, "all five entries, with the block sizes 2988, 40 and 7 skipped");
		let mut B = build_with_extra(6, &Rows[..1], &[10]);
		let At = 32 + 130 + Rows[0].path.encode_utf16().count() * 2;
		B[At..At + 4].copy_from_slice(&5_000_000u32.to_le_bytes());
		assert_eq!(parse(&B).unwrap().entries.len(), 0);

	}

	#[test]
	fn a_windows_7_list_has_its_path_two_fields_earlier_and_no_use_count() {

		let D = parse(&build(1, &sample())).unwrap();
		assert_eq!(D.entries.len(), 5);
		assert_eq!(D.entries[0].path, r"C:\docs\old.txt");
		assert_eq!(D.entries[0].uses, 0);
		assert_eq!(D.entries[1].pin, Some(1));
		assert_eq!(D.entries[3].number, 1);

	}

	#[test]
	fn a_pin_status_of_minus_one_is_not_pinned_and_zero_is_the_first_pin() {

		let D = parse(&build(3, &[e(1, None, 1, "a"), e(2, Some(0), 1, "b")])).unwrap();
		assert_eq!(D.entries[0].pin, None);
		assert_eq!(D.entries[1].pin, Some(0));

	}

	#[test]
	fn damaged_input_gives_what_is_whole_or_nothing_and_never_panics() {

		let Full = build(3, &sample());
		let Cut = &Full[..Full.len() - 40];
		let D = parse(Cut).unwrap();
		assert!(D.entries.len() < 5 && !D.entries.is_empty());
		assert_eq!(D.entries[0], sample()[0]);
		let mut Lie = build(3, &sample()[..1]);
		Lie[4..8].copy_from_slice(&9_999_999u32.to_le_bytes());
		assert_eq!(parse(&Lie).unwrap().entries.len(), 1);
		assert_eq!(parse(&[]), None);
		assert_eq!(parse(&[0; 31]), None);
		assert_eq!(parse(&[0xFF; 200]), None, "a version of 0xFFFFFFFF");
		assert_eq!(parse(&[0u8; 200]), None, "version 0");
		for N in 0..Full.len() {
			let _ = parse(&Full[..N]);
		}

	}

	#[test]
	fn a_path_length_that_runs_past_the_end_stops_the_list_there() {

		let mut B = build(3, &[e(1, None, 1, "abc")]);
		B[32 + 128..32 + 130].copy_from_slice(&5000u16.to_le_bytes());
		assert_eq!(parse(&B).unwrap().entries.len(), 0);

	}
}
