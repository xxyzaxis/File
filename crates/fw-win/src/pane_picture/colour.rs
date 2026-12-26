fn number(Data: &[u8], At: usize) -> Option<usize> {
	Some(u32::from_be_bytes(Data.get(At..)?.get(..4)?.try_into().ok()?) as usize)
}

pub(super) fn icc_name(Data: &[u8]) -> Option<String> {

	let Data = Data.get(..number(Data, 0)?)?;
	if Data.get(36..40)? != b"acsp" {
		return None;
	}
	let Tags = Data.get(132..)?.chunks_exact(12).take(number(Data, 128)?.min(4096));
	let Desc = Tags.into_iter().find(|Tag| &Tag[..4] == b"desc")?;
	let Value = Data.get(number(Desc, 4)?..)?.get(..number(Desc, 8)?)?;
	let Text = match Value.get(..4)? {
		b"desc" => {
			let Bytes = Value.get(12..)?.get(..number(Value, 8)?)?;
			std::str::from_utf8(Bytes.get(..Bytes.len().min(128))?).ok()?.to_owned()
		}
		b"mluc" if number(Value, 8)? > 0 && number(Value, 12)? == 12 => {
			let Bytes = Value.get(number(Value, 24)?..)?.get(..number(Value, 20)?)?;
			if Bytes.len() % 2 != 0 {
				return None;
			}
			let Words: Vec<_> = Bytes.chunks_exact(2).take(128).map(|P| u16::from_be_bytes([P[0], P[1]])).collect();
			String::from_utf16(&Words).ok()?
		}
		_ => return None,
	};
	let Text = Text.trim_end_matches('\0').trim();
	(!Text.is_empty() && !Text.chars().any(char::is_control)).then(|| format!("{Text} (ICC)"))

}

fn next_box<'a>(Data: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {

	let Len = number(Data, 0)?;
	let (Item, Rest) = Data.split_at_checked(Len)?;
	*Data = Rest;
	Some((Item.get(4..8)?, Item.get(8..)?))

}

fn child<'a>(mut Data: &'a [u8], Kind: &[u8]) -> Option<&'a [u8]> {

	while let Some((Name, Payload)) = next_box(&mut Data) {
		if Name == Kind {
			return Some(Payload);
		}
	}
	None

}

pub(super) fn primary_colour(Data: &[u8]) -> Option<String> {

	let Meta = child(Data, b"meta")?.get(4..)?;
	let Pitm = child(Meta, b"pitm")?;
	let ItemId = |Bytes: &[u8], Version| match Version {
		0 => Some(u16::from_be_bytes(Bytes.get(..2)?.try_into().ok()?) as usize),
		1 => number(Bytes, 0),
		_ => None,
	};
	let Id = ItemId(Pitm.get(4..)?, *Pitm.first()?)?;
	let Iprp = child(Meta, b"iprp")?;
	let mut Props = child(Iprp, b"ipco")?;
	let Ipma = child(Iprp, b"ipma")?;
	let Version = *Ipma.first()?;
	if Version > 1 || number(Ipma, 0)? & 0xffffff > 1 {
		return None;
	}
	let Width = if Ipma[3] == 1 { 2 } else { 1 };
	let mut Entries = Ipma.get(8..)?;
	for _ in 0..number(Ipma, 4)? {
		let Item = ItemId(Entries, Version)?;
		let (Count, Tail) = Entries.get(if Version == 0 { 2.. } else { 4.. })?.split_first()?;
		let (Indices, Rest) = Tail.split_at_checked(*Count as usize * Width)?;
		Entries = Rest;
		if Item != Id {
			continue;
		}
		let mut Colour = None;
		let mut Linked = Indices.chunks_exact(Width).map(|N| match N {
			[V] => u16::from(V & 127),
			[Hi, Lo] => u16::from_be_bytes([Hi & 127, *Lo]),
			_ => 0,
		}).collect::<Vec<_>>();
		Linked.sort_unstable();
		for Index in 1..=Linked.last().copied()? {
			if Props.is_empty() {
				break;
			}
			let (Kind, Value) = next_box(&mut Props)?;
			if Kind != b"colr" || Linked.binary_search(&Index).is_err() {
				continue;
			}
			match Value.get(..4)? {
				b"prof" | b"rICC" => return icc_name(&Value[4..]),
				b"nclx" if Value.len() >= 11 => {
					let P = u16::from_be_bytes([Value[4], Value[5]]);
					let T = u16::from_be_bytes([Value[6], Value[7]]);
					Colour = Some(match (P, T) {
						(12, 13) => "Display P3 (CICP)".to_owned(),
						(1, 13) => "sRGB (CICP)".to_owned(),
						(9, 16) => "BT.2020 / PQ (CICP)".to_owned(),
						(9, 18) => "BT.2020 / HLG (CICP)".to_owned(),
						_ => format!("CICP {P} / {T} / {}", u16::from_be_bytes([Value[8], Value[9]])),
					});
				}
				_ => {}
			}
		}
		return Colour;
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_both_icc_description_types_and_rejects_invalid_offsets() {

		let mut Profile = vec![0u8; 176];
		Profile[0..4].copy_from_slice(&176u32.to_be_bytes());
		Profile[36..40].copy_from_slice(b"acsp");
		Profile[131] = 1;
		Profile[132..136].copy_from_slice(b"desc");
		Profile[139] = 144;
		Profile[143] = 32;
		Profile[144..148].copy_from_slice(b"desc");
		Profile[155] = 3;
		Profile[156..158].copy_from_slice(b"P3");
		assert_eq!(icc_name(&Profile).as_deref(), Some("P3 (ICC)"));
		Profile[144..148].copy_from_slice(b"mluc");
		Profile[155] = 1;
		Profile[156..160].copy_from_slice(&12u32.to_be_bytes());
		Profile[167] = 4;
		Profile[171] = 28;
		Profile[172..].copy_from_slice(b"\0P\x003");
		assert_eq!(icc_name(&Profile).as_deref(), Some("P3 (ICC)"));
		Profile[168] = 255;
		assert_eq!(icc_name(&Profile), None);

	}

	#[test]
	fn only_the_primary_image_supplies_the_colour() {

		fn boxed(Kind: &[u8], Payload: &[u8]) -> Vec<u8> {
			[&((Payload.len() + 8) as u32).to_be_bytes()[..], Kind, Payload].concat()
		}
		let Prop = boxed(b"colr", b"nclx\0\x0c\0\x0d\0\x06\x80");
		let Ipco = boxed(b"ipco", &Prop);
		let Ipma = boxed(b"ipma", &[0,0,0,0, 0,0,0,2, 0,1,1,129, 0,2,0]);
		let Iprp = boxed(b"iprp", &[Ipco, Ipma].concat());
		let Image = |Id| boxed(b"meta", &[vec![0; 4], boxed(b"pitm", &[0,0,0,0,0,Id]), Iprp.clone()].concat());
		assert_eq!(primary_colour(&Image(1)).as_deref(), Some("Display P3 (CICP)"));
		assert_eq!(primary_colour(&Image(2)), None);
		assert_eq!(primary_colour(&Image(1)[..20]), None);
		let mut Properties = boxed(b"free", &[]).repeat(127);
		Properties.extend(Prop);
		let Wide = |Hi| {
			let Ipma = boxed(b"ipma", &[1,0,0,1, 0,0,0,1, 0,Hi,0,1, 1,128,128]);
			let Iprp = boxed(b"iprp", &[boxed(b"ipco", &Properties), Ipma].concat());
			boxed(b"meta", &[vec![0; 4], boxed(b"pitm", &[1,0,0,0,0,1,0,1]), Iprp].concat())
		};
		assert_eq!(primary_colour(&Wide(1)).as_deref(), Some("Display P3 (CICP)"));
		assert_eq!(primary_colour(&Wide(0)), None);

	}
}
