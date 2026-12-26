use super::model::Approval;

pub fn decode(Bytes: &[u8]) -> Approval {

	if Bytes.len() != 12usize {
		return Approval::Unknown;
	}
	let First = u32::from_le_bytes([Bytes[0], Bytes[1], Bytes[2], Bytes[3]]);
	let Ft = u64::from_le_bytes([Bytes[4], Bytes[5], Bytes[6], Bytes[7], Bytes[8], Bytes[9], Bytes[10], Bytes[11]]);
	let Ft = (Ft != 0).then_some(Ft);
	match First {
		2 | 6 => Approval::Enabled { changed: Ft },
		1 | 3 | 7 => Approval::Disabled { since: Ft },
		_ => Approval::Unknown,
	}

}

pub fn encode(Enabled: bool, Now: u64) -> [u8; 12usize] {

	let mut Out = [0u8; 12usize];
	Out[..4].copy_from_slice(&(if Enabled { 2u32 } else { 3u32 }).to_le_bytes());
	if !Enabled {
		Out[4..].copy_from_slice(&Now.to_le_bytes());
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn what_is_written_reads_back_as_asked() {

		assert_eq!(decode(&encode(true, 123)), Approval::Enabled { changed: None });
		assert_eq!(decode(&encode(false, 0x01dc_b048_e34a_99c1)), Approval::Disabled { since: Some(0x01dc_b048_e34a_99c1) });
		assert_eq!(&encode(true, 5)[..4], &[2, 0, 0, 0]);

	}

	fn value(First: u32, Ft: u64) -> Vec<u8> {

		let mut V = First.to_le_bytes().to_vec();
		V.extend_from_slice(&Ft.to_le_bytes());
		V

	}

	#[test]
	fn the_known_forms() {

		assert_eq!(decode(&value(2, 0)), Approval::Enabled { changed: None });
		assert_eq!(decode(&value(6, 0)), Approval::Enabled { changed: None });
		assert_eq!(decode(&value(2, 0x01dd_2918_20f7_f7f1)), Approval::Enabled { changed: Some(0x01dd_2918_20f7_f7f1) });
		assert_eq!(decode(&value(3, 0x01dc_b048_e34a_99c1)), Approval::Disabled { since: Some(0x01dc_b048_e34a_99c1) });
		assert_eq!(decode(&value(3, 0)), Approval::Disabled { since: None });
		assert_eq!(decode(&[0x01, 0, 0, 0, 0xFA, 0xBD, 0xDE, 0x75, 0x26, 0x43, 0xDD, 0x01]), Approval::Disabled { since: Some(0x01dd_4326_75de_bdfa) });
		assert_eq!(decode(&[0x07, 0, 0, 0, 0xC5, 0x0D, 0xD7, 0xDF, 0x96, 0x39, 0xDD, 0x01]), Approval::Disabled { since: Some(0x01dd_3996_dfd7_0dc5) });
		assert_eq!(decode(&value(5, 0)), Approval::Unknown);
		assert_eq!(decode(&value(0, 0)), Approval::Unknown);

	}

	#[test]
	fn the_bytes_of_a_real_value_decode_as_stored() {

		let Raw = [0x03, 0, 0, 0, 0xc1, 0x99, 0x4a, 0xda, 0x48, 0xb0, 0xdc, 0x01];
		assert_eq!(decode(&Raw), Approval::Disabled { since: Some(0x01dc_b048_da4a_99c1) });

	}

	#[test]
	fn unknown_layouts_are_unknown_and_never_guessed() {

		for First in [0u32, 4, 5, 8, 0x0100_0003, u32::MAX] {
			assert_eq!(decode(&value(First, 0)), Approval::Unknown, "first dword {First}");
		}
		assert_eq!(decode(&[]), Approval::Unknown);
		assert_eq!(decode(&[3]), Approval::Unknown);
		assert_eq!(decode(&[3, 0, 0, 0]), Approval::Unknown, "only the DWORD: not a layout we know");
		let mut Longer = value(3, 1);
		Longer.push(0);
		assert_eq!(decode(&Longer), Approval::Unknown);
		assert_eq!(decode(&vec![3u8; 100_000]), Approval::Unknown);

	}
}
