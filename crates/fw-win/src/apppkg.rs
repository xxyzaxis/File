use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

mod vector;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	Msix,
	MsixBundle,
	Apk,
	Ipa,
	Nuget,
}

#[derive(Debug, Clone, Default)]
pub struct AppInfo {
	pub name: Option<String>,
	pub id: Option<String>,
	pub version: Option<String>,
	pub publisher: Option<String>,
	pub arch: Vec<String>,
	pub min_os: Option<String>,
	pub permissions: usize,
	pub description: Option<String>,
	pub icon_png: Option<Vec<u8>>,
}

pub fn icon(Bytes: &[u8], Max: u32) -> Option<crate::thumbs::Bgra> {

	let Img = image::load_from_memory(Bytes).ok()?;
	let Img = if Img.width() > Max || Img.height() > Max { Img.resize(Max, Max, image::imageops::FilterType::Triangle) } else { Img };
	let mut Rgba = Img.into_rgba8();
	for Px in Rgba.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Some(crate::thumbs::Bgra { width: Rgba.width(), height: Rgba.height(), data: Rgba.into_raw() })

}

fn is_picture(V: &[u8]) -> bool {
	V.starts_with(b"\x89PNG") || (V.len() > 12 && &V[..4] == b"RIFF" && &V[8..12] == b"WEBP")
}

pub fn kind_of(path: &Path) -> Option<Kind> {

	let Ext = path.extension()?.to_str()?.to_ascii_lowercase();
	Some(match Ext.as_str() {
		"msix" | "appx" => Kind::Msix,
		"msixbundle" | "appxbundle" => Kind::MsixBundle,
		"apk" => Kind::Apk,
		"ipa" => Kind::Ipa,
		"nupkg" | "snupkg" => Kind::Nuget,
		_ => return None,
	})

}

const MAX_MEMBER: u64 = 8 << 20;

pub fn info(path: &Path) -> Option<(Kind, AppInfo)> {

	let Kind = kind_of(path)?;
	let mut Zip = zip::ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()?;
	let info = match Kind {
		Kind::Msix => msix(&mut Zip),
		Kind::MsixBundle => bundle(&mut Zip),
		Kind::Apk => apk(&mut Zip),
		Kind::Ipa => ipa(&mut Zip),
		Kind::Nuget => nuget(&mut Zip),
	}?;
	Some((Kind, info))

}

type Zip = zip::ZipArchive<BufReader<File>>;

fn member(Zip: &mut Zip, Name: &str) -> Option<Vec<u8>> {
	member_up_to(Zip, Name, MAX_MEMBER)
}

fn member_up_to(Zip: &mut Zip, Name: &str, Max: u64) -> Option<Vec<u8>> {

	let mut F = Zip.by_name(Name).ok()?;
	if F.size() > Max {
		return None;
	}
	let mut V = Vec::with_capacity(F.size() as usize);
	F.read_to_end(&mut V).ok()?;
	Some(V)

}

fn names(Zip: &Zip) -> Vec<String> {
	Zip.file_names().filter_map(|N| N.ok().map(|N| N.into_owned())).collect()
}

fn tag_attrs(Xml: &str, Tag: &str) -> Option<Vec<(String, String)>> {

	let mut From = 0;
	loop {
		let I = From + Xml[From..].find(&format!("<{Tag}"))?;
		let Rest = &Xml[I + 1 + Tag.len()..];
		if Rest.starts_with(|C: char| C.is_whitespace() || C == '/' || C == '>') {
			let End = Rest.find('>')?;
			return Some(attrs(&Rest[..End]));
		}
		From = I + 1;
	}

}

fn attrs(S: &str) -> Vec<(String, String)> {

	let mut Out = Vec::new();
	let b = S.as_bytes();
	let mut I = 0;
	while I < b.len() {
		while I < b.len() && (b[I].is_ascii_whitespace() || b[I] == b'/') {
			I += 1;
		}
		let K0 = I;
		while I < b.len() && b[I] != b'=' && !b[I].is_ascii_whitespace() {
			I += 1;
		}
		let Key = &S[K0..I];
		while I < b.len() && b[I].is_ascii_whitespace() {
			I += 1;
		}
		if I >= b.len() || b[I] != b'=' {
			I += 1;
			continue;
		}
		I += 1;
		while I < b.len() && b[I].is_ascii_whitespace() {
			I += 1;
		}
		let Some(&Q) = b.get(I) else { break };
		if Q != b'"' && Q != b'\'' {
			continue;
		}
		let V0 = I + 1;
		let Some(Len) = S[V0..].find(Q as char) else { break };
		let Key = Key.rsplit(':').next().unwrap_or(Key).to_string();
		Out.push((Key, unescape(&S[V0..V0 + Len])));
		I = V0 + Len + 1;
	}
	Out

}

fn attr<'a>(a: &'a [(String, String)], Key: &str) -> Option<&'a str> {
	a.iter().find(|(K, _)| K == Key).map(|(_, V)| V.as_str()).filter(|V| !V.is_empty())
}

fn tag_text(Xml: &str, Tag: &str) -> Option<String> {

	let Open = format!("<{Tag}");
	let mut From = 0;
	loop {
		let I = From + Xml[From..].find(&Open)?;
		let Rest = &Xml[I + Open.len()..];
		if Rest.starts_with(|C: char| C.is_whitespace() || C == '>') {
			let Start = Rest.find('>')? + 1;
			let End = Rest.find(&format!("</{Tag}>"))?;
			let T = unescape(Rest.get(Start..End)?.trim());
			return (!T.is_empty()).then_some(T);
		}
		From = I + 1;
	}

}

fn unescape(S: &str) -> String {

	if !S.contains('&') {
		return S.to_string();
	}
	let mut Out = String::with_capacity(S.len());
	let mut Rest = S;
	while let Some(I) = Rest.find('&') {
		Out.push_str(&Rest[..I]);
		Rest = &Rest[I..];
		let Some(End) = Rest.find(';').filter(|&E| E < 12) else {
			Out.push('&');
			Rest = &Rest[1..];
			continue;
		};
		let Ent = &Rest[1..End];
		let C = match Ent {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			E if E.starts_with("#x") => u32::from_str_radix(&E[2..], 16).ok().and_then(char::from_u32),
			E if E.starts_with('#') => E[1..].parse().ok().and_then(char::from_u32),
			_ => None,
		};
		match C {
			Some(C) => {
				Out.push(C);
				Rest = &Rest[End + 1..];
			}
			None => {
				Out.push('&');
				Rest = &Rest[1..];
			}
		}
	}
	Out.push_str(Rest);
	Out

}

fn plain(S: Option<String>) -> Option<String> {
	S.filter(|V| !V.starts_with("ms-resource:") && !V.starts_with('@'))
}

fn msix(Zip: &mut Zip) -> Option<AppInfo> {

	let Xml = String::from_utf8(member(Zip, "AppxManifest.xml")?).ok()?;
	let Id = tag_attrs(&Xml, "Identity").unwrap_or_default();
	let mut I = AppInfo {
		id: attr(&Id, "Name").map(str::to_string),
		version: attr(&Id, "Version").map(str::to_string),
		arch: attr(&Id, "ProcessorArchitecture").map(|a| vec![a.to_string()]).unwrap_or_default(),
		name: plain(tag_text(&Xml, "DisplayName")),
		publisher: plain(tag_text(&Xml, "PublisherDisplayName")).or_else(|| attr(&Id, "Publisher").map(publisher_cn)),
		description: plain(tag_text(&Xml, "Description")),
		..Default::default()
	};
	if let Some(Dev) = tag_attrs(&Xml, "TargetDeviceFamily") {
		I.min_os = attr(&Dev, "MinVersion").map(|V| format!("Windows {V}"));
	}
	I.permissions = Xml.matches("<Capability ").count() + Xml.matches("<rescap:Capability ").count() + Xml.matches("<DeviceCapability ").count();
	if let Some(Logo) = tag_text(&Xml, "Logo") {
		let Logo = Logo.replace('\\', "/");
		let (Stem, Ext) = Logo.rsplit_once('.').unwrap_or((&Logo, "png"));
		let All = names(Zip);
		let Best = All
			.iter()
			.filter(|N| N.eq_ignore_ascii_case(&Logo) || (N.to_lowercase().starts_with(&format!("{}.", Stem.to_lowercase())) && N.to_lowercase().ends_with(&format!(".{}", Ext.to_lowercase()))))
			.max_by_key(|N| scale_of(N))
			.cloned();
		if let Some(b) = Best {
			I.icon_png = member(Zip, &b).filter(|V| is_picture(V));
		}
	}
	Some(I)

}

fn scale_of(Name: &str) -> u32 {

	let L = Name.to_lowercase();
	L.find("scale-").and_then(|I| L[I + 6..].split(|C: char| !C.is_ascii_digit()).next()?.parse().ok()).or_else(|| L.find("targetsize-").and_then(|I| L[I + 11..].split(|C: char| !C.is_ascii_digit()).next()?.parse().ok())).unwrap_or(100)

}

fn publisher_cn(P: &str) -> String {
	P.split(',').find_map(|Part| Part.trim().strip_prefix("CN=")).unwrap_or(P).trim_matches('"').to_string()
}

fn bundle(Zip: &mut Zip) -> Option<AppInfo> {

	let Xml = String::from_utf8(member(Zip, "AppxMetadata/AppxBundleManifest.xml")?).ok()?;
	let Id = tag_attrs(&Xml, "Identity").unwrap_or_default();
	let mut I = AppInfo {
		id: attr(&Id, "Name").map(str::to_string),
		version: attr(&Id, "Version").map(str::to_string),
		publisher: attr(&Id, "Publisher").map(publisher_cn),
		..Default::default()
	};
	let mut From = 0;
	while let Some(K) = Xml[From..].find("<Package ") {
		let Start = From + K;
		let End = Start + Xml[Start..].find('>').unwrap_or(0);
		let a = attrs(&Xml[Start + 9..End]);
		if attr(&a, "Type") == Some("application") {
			if let Some(Arch) = attr(&a, "Architecture") {
				if !I.arch.iter().any(|X| X == Arch) {
					I.arch.push(Arch.to_string());
				}
			}
		}
		From = End.max(Start + 1);
	}
	Some(I)

}

fn nuget(Zip: &mut Zip) -> Option<AppInfo> {

	let Spec = names(Zip).into_iter().find(|N| !N.contains('/') && N.to_lowercase().ends_with(".nuspec"))?;
	let Xml = String::from_utf8(member(Zip, &Spec)?).ok()?;
	Some(AppInfo {
		id: tag_text(&Xml, "id"),
		version: tag_text(&Xml, "version"),
		name: tag_text(&Xml, "title"),
		publisher: tag_text(&Xml, "authors"),
		description: tag_text(&Xml, "description").map(|D| D.split_whitespace().collect::<Vec<_>>().join(" ")),
		..Default::default()
	})

}

fn apk(Zip: &mut Zip) -> Option<AppInfo> {

	let M = member(Zip, "AndroidManifest.xml")?;
	let mut I = AppInfo::default();
	let mut MinSdk = None;
	let (mut LabelRef, mut IconRef) = (None, None);
	axml(&M, &mut |Tag, a| match Tag {
		"manifest" => {
			I.id = a.get("package").cloned();
			I.version = match (a.get("versionName"), a.get("versionCode")) {
				(Some(N), Some(C)) => Some(format!("{N} ({C})")),
				(Some(N), None) => Some(N.clone()),
				(None, C) => C.cloned(),
			};
		}
		"uses-sdk" => MinSdk = a.get("minSdkVersion").cloned(),
		"uses-permission" | "uses-permission-sdk-23" => I.permissions += 1,
		"application" => {
			let Label = a.get("label").cloned();
			LabelRef = Label.as_deref().and_then(res_id);
			I.name = plain(Label);
			IconRef = a.get("icon").or(a.get("roundIcon")).and_then(|S| res_id(S));
		}
		_ => {}
	})?;
	let Arsc = (LabelRef.is_some() || IconRef.is_some()).then(|| member_up_to(Zip, "resources.arsc", 64 << 20)).flatten();
	if let (Some(Arsc), Some(Id)) = (&Arsc, LabelRef) {
		if I.name.is_none() {
			I.name = arsc_values(Arsc, Id).into_iter().filter_map(|V| Some((V.language, V.string?))).min_by_key(|(Lang, _)| *Lang != [0, 0]).map(|(_, S)| S);
		}
	}
	if let (Some(Arsc), Some(Id)) = (&Arsc, IconRef) {
		I.icon_png = apk_icon(Zip, Arsc, Id, 0);
	}
	I.min_os = MinSdk.map(|S| match S.parse::<u32>().ok().and_then(android_version) {
		Some(V) => format!("Android {V} (API {S})"),
		None => format!("API {S}"),
	});
	let All = names(Zip);
	for N in &All {
		if let Some(Abi) = N.strip_prefix("lib/").and_then(|R| R.split('/').next()) {
			if !Abi.is_empty() && !I.arch.iter().any(|X| X == Abi) {
				I.arch.push(Abi.to_string());
			}
		}
	}
	let Density = |N: &str| ["xxxhdpi", "xxhdpi", "xhdpi", "hdpi", "mdpi"].iter().position(|D| N.contains(D)).map_or(9, |P| P);
	let Icon = All
		.iter()
		.filter(|N| N.starts_with("res/") && N.ends_with(".png") && N.contains("ic_launcher") && !N.contains("foreground") && !N.contains("background") && !N.contains("monochrome"))
		.min_by_key(|N| (Density(N), N.contains("round")))
		.cloned();
	if I.icon_png.is_none() {
		if let Some(N) = Icon {
			I.icon_png = member(Zip, &N).filter(|V| is_picture(V));
		}
	}
	Some(I)

}

fn res_id(S: &str) -> Option<u32> {
	u32::from_str_radix(S.strip_prefix("@0x")?, 16).ok()
}

fn apk_icon(Zip: &mut Zip, Arsc: &[u8], Id: u32, Depth: u8) -> Option<Vec<u8>> {

	let mut Files: Vec<(u16, String)> = arsc_values(Arsc, Id).into_iter().filter_map(|V| Some((V.density, V.string?))).filter(|(_, F)| F.starts_with("res/")).collect();
	Files.sort_by_key(|(D, F)| (F.ends_with(".xml"), std::cmp::Reverse(if *D >= 0xfffe { 0 } else { *D })));
	for (_, F) in &Files {
		if F.ends_with(".xml") {
			let Some(X) = member(Zip, F) else { continue };
			if let Some(V) = vector::render(Zip, Arsc, &X, 192) {
				return Some(V);
			}
			if Depth > 0 {
				continue;
			}
			let mut Fg = None;
			axml(&X, &mut |Tag, a| {
				if Tag == "foreground" && Fg.is_none() {
					Fg = a.get("drawable").and_then(|S| res_id(S));
				}
			});
			if let Some(Fg) = Fg {
				if let Some(V) = apk_icon(Zip, Arsc, Fg, Depth + 1) {
					return Some(V);
				}
			}
		} else if let Some(V) = member(Zip, F).filter(|V| is_picture(V)) {
			return Some(V);
		}
	}
	None

}

struct ResValue {
	density: u16,
	language: [u8; 2],
	string: Option<String>,
	dtype: u8,
	data: u32,
}

fn arsc_values(b: &[u8], Id: u32) -> Vec<ResValue> {
	arsc_values_inner(b, Id).unwrap_or_default()
}

fn arsc_values_inner(b: &[u8], Id: u32) -> Option<Vec<ResValue>> {

	let U16At = |O: usize| Some(u16::from_le_bytes(b.get(O..O + 2)?.try_into().ok()?));
	let U32At = |O: usize| Some(u32::from_le_bytes(b.get(O..O + 4)?.try_into().ok()?));
	if U16At(0)? != 0x0002 {
		return None;
	}
	let (WantPkg, WantType, WantEntry) = ((Id >> 24) as u32, ((Id >> 16) & 0xff) as u8, (Id & 0xffff) as usize);
	let mut Out = Vec::new();
	let mut Strings: Vec<String> = Vec::new();
	let mut O = U16At(2)? as usize;
	while O + 8 <= b.len() {
		let (Ty, Size) = (U16At(O)?, U32At(O + 4)? as usize);
		if Size < 8 || O + Size > b.len() {
			break;
		}
		match Ty {
			0x0001 => Strings = string_pool(&b[O..O + Size])?,
			0x0200 if U32At(O + 8)? == WantPkg => {
				let mut P = O + U16At(O + 2)? as usize;
				while P + 8 <= O + Size {
					let (Pty, Psize) = (U16At(P)?, U32At(P + 4)? as usize);
					if Psize < 8 || P + Psize > O + Size {
						break;
					}
					if Pty == 0x0201 && *b.get(P + 8)? == WantType {
						let Flags = *b.get(P + 9)?;
						let Count = U32At(P + 12)? as usize;
						let Entries = P + U32At(P + 16)? as usize;
						let Config = P + 20;
						let Density = U16At(Config + 14).unwrap_or(0);
						let Language = [*b.get(Config + 8)?, *b.get(Config + 9)?];
						let Header = P + U16At(P + 2)? as usize;
						let Off = if Flags & 0x01 != 0 {
							(0..Count).find_map(|K| (U16At(Header + K * 4)? as usize == WantEntry).then(|| U16At(Header + K * 4 + 2).map(|V| V as usize * 4)).flatten())
						} else if WantEntry < Count {
							if Flags & 0x02 != 0 {
								U16At(Header + WantEntry * 2).filter(|&V| V != 0xffff).map(|V| V as usize * 4)
							} else {
								U32At(Header + WantEntry * 4).filter(|&V| V != u32::MAX).map(|V| V as usize)
							}
						} else {
							None
						};
						if let Some(Off) = Off {
							let E = Entries + Off;
							let (Esize, Eflags) = (U16At(E)? as usize, U16At(E + 2)?);
							let (Dtype, Data) = if Eflags & 0x0008 != 0 {
								((Eflags >> 8) as u8, U32At(E + 4)?)
							} else if Eflags & 0x0001 == 0 {
								(*b.get(E + Esize + 3)?, U32At(E + Esize + 4)?)
							} else {
								(0, 0)
							};
							let String = (Dtype == 0x03).then(|| Strings.get(Data as usize).cloned()).flatten();
							Out.push(ResValue { density: Density, language: Language, string: String, dtype: Dtype, data: Data });
						}
					}
					P += Psize;
				}
			}
			_ => {}
		}
		O += Size;
	}
	Some(Out)

}

fn android_version(Api: u32) -> Option<&'static str> {
	Some(match Api {
		21 => "5.0",
		22 => "5.1",
		23 => "6.0",
		24 => "7.0",
		25 => "7.1",
		26 => "8.0",
		27 => "8.1",
		28 => "9",
		29 => "10",
		30 => "11",
		31 => "12",
		32 => "12L",
		33 => "13",
		34 => "14",
		35 => "15",
		36 => "16",
		_ => return None,
	})
}

fn axml(b: &[u8], OnTag: &mut dyn FnMut(&str, &std::collections::HashMap<String, String>)) -> Option<()> {
	axml_events(b, &mut |Ev| {
		if let Some((Tag, a)) = Ev {
			OnTag(Tag, a);
		}
	})
}

fn complex(Data: u32) -> f32 {

	const MULT: [f32; 4] = [1.0 / 256.0, 1.0 / 32768.0, 1.0 / 8388608.0, 1.0 / 2147483648.0];
	((Data & 0xffff_ff00) as i32) as f32 * MULT[((Data >> 4) & 3) as usize]

}

fn axml_events(b: &[u8], On: &mut dyn FnMut(Option<(&str, &std::collections::HashMap<String, String>)>)) -> Option<()> {

	let U16At = |O: usize| Some(u16::from_le_bytes(b.get(O..O + 2)?.try_into().ok()?));
	let U32At = |O: usize| Some(u32::from_le_bytes(b.get(O..O + 4)?.try_into().ok()?));
	if U16At(0)? != 0x0003 {
		return None;
	}
	let mut Strings: Vec<String> = Vec::new();
	let mut O = U16At(2)? as usize;
	while O + 8 <= b.len() {
		let Ty = U16At(O)?;
		let Header = U16At(O + 2)? as usize;
		let Size = U32At(O + 4)? as usize;
		if Size < 8 || O + Size > b.len() {
			break;
		}
		match Ty {
			0x0001 => Strings = string_pool(&b[O..O + Size])?,
			0x0102 => {
				let Name = U32At(O + 20)? as usize;
				let AttrStart = U16At(O + 24)? as usize;
				let AttrSize = U16At(O + 26)? as usize;
				let Count = U16At(O + 28)? as usize;
				let mut Attrs = std::collections::HashMap::new();
				for K in 0..Count {
					let a = O + 16 + AttrStart + K * AttrSize.max(20);
					let (An, Raw, Dtype, Data) = (U32At(a + 4)? as usize, U32At(a + 8)?, *b.get(a + 15)?, U32At(a + 16)?);
					let Some(Key) = Strings.get(An) else { continue };
					let Value = match Dtype {
						0x03 => Strings.get(Data as usize).cloned().unwrap_or_default(),
						0x01 => format!("@0x{Data:08x}"),
						0x10 => (Data as i32).to_string(),
						0x11 => format!("0x{Data:x}"),
						0x12 => (Data != 0).to_string(),
						0x04 => f32::from_bits(Data).to_string(),
						0x05 => {
							let Unit = ["px", "dp", "sp", "pt", "in", "mm"].get((Data & 0xf) as usize).copied().unwrap_or("");
							format!("{}{Unit}", complex(Data))
						}
						0x06 => format!("{}%{}", complex(Data) * 100.0, if Data & 0xf == 1 { "p" } else { "" }),
						0x1c | 0x1e => format!("#{Data:08x}"),
						0x1d | 0x1f => format!("#{:08x}", Data | 0xff00_0000),
						0x02 => format!("?0x{Data:08x}"),
						_ if Raw != u32::MAX => Strings.get(Raw as usize).cloned().unwrap_or_default(),
						_ => Data.to_string(),
					};
					Attrs.insert(Key.clone(), Value);
				}
				if let Some(Tag) = Strings.get(Name) {
					On(Some((Tag, &Attrs)));
				}
			}
			0x0103 => On(None),
			_ => {}
		}
		let _ = Header;
		O += Size;
	}
	Some(())

}

fn string_pool(C: &[u8]) -> Option<Vec<String>> {

	let U16At = |O: usize| Some(u16::from_le_bytes(C.get(O..O + 2)?.try_into().ok()?));
	let U32At = |O: usize| Some(u32::from_le_bytes(C.get(O..O + 4)?.try_into().ok()?));
	let Count = U32At(8)? as usize;
	let Flags = U32At(16)?;
	let StringsStart = U32At(20)? as usize;
	let Utf8 = Flags & 0x100 != 0;
	let Header = U16At(2)? as usize;
	let mut Out = Vec::with_capacity(Count.min(1 << 16));
	for K in 0..Count.min(1 << 16) {
		let Off = U32At(Header + K * 4)? as usize;
		let mut P = StringsStart + Off;
		let S = if Utf8 {
			let Skip = |P: &mut usize| -> Option<usize> {
				let a = *C.get(*P)? as usize;
				*P += 1;
				if a & 0x80 != 0 {
					let b = *C.get(*P)? as usize;
					*P += 1;
					Some(((a & 0x7f) << 8) | b)
				} else {
					Some(a)
				}
			};
			Skip(&mut P)?;
			let N = Skip(&mut P)?;
			String::from_utf8_lossy(C.get(P..P + N)?).into_owned()
		} else {
			let mut N = U16At(P)? as usize;
			P += 2;
			if N & 0x8000 != 0 {
				N = ((N & 0x7fff) << 16) | U16At(P)? as usize;
				P += 2;
			}
			let Units: Vec<u16> = (0..N).map(|K| U16At(P + K * 2)).collect::<Option<_>>()?;
			String::from_utf16_lossy(&Units)
		};
		Out.push(S);
	}
	Some(Out)

}

fn ipa(Zip: &mut Zip) -> Option<AppInfo> {

	let PlistName = names(Zip).into_iter().find(|N| {
		let Parts: Vec<&str> = N.split('/').collect();
		Parts.len() == 3 && Parts[0] == "Payload" && Parts[1].ends_with(".app") && Parts[2] == "Info.plist"
	})?;
	let Data = member(Zip, &PlistName)?;
	let D = plist_strings(&Data)?;
	let Get = |K: &str| D.iter().find(|(Key, _)| Key == K).map(|(_, V)| V.clone()).filter(|V| !V.is_empty());
	let Version = match (Get("CFBundleShortVersionString"), Get("CFBundleVersion")) {
		(Some(a), Some(b)) if a != b => Some(format!("{a} ({b})")),
		(a, b) => a.or(b),
	};
	Some(AppInfo {
		name: Get("CFBundleDisplayName").or_else(|| Get("CFBundleName")),
		id: Get("CFBundleIdentifier"),
		version: Version,
		min_os: Get("MinimumOSVersion").map(|V| format!("iOS {V}")),
		..Default::default()
	})

}

fn plist_strings(Data: &[u8]) -> Option<Vec<(String, String)>> {

	if Data.starts_with(b"bplist00") {
		return bplist(Data);
	}
	let Xml = std::str::from_utf8(Data).ok()?;
	let mut Out = Vec::new();
	let mut Rest = Xml.split_once("<dict>")?.1;
	while let Some(K) = Rest.find("<key>") {
		Rest = &Rest[K + 5..];
		let End = Rest.find("</key>")?;
		let Key = unescape(&Rest[..End]);
		Rest = Rest[End + 6..].trim_start();
		let Value = if let Some(R) = Rest.strip_prefix("<string>") {
			R.find("</string>").map(|E| unescape(&R[..E]))
		} else if let Some(R) = Rest.strip_prefix("<integer>") {
			R.find("</integer>").map(|E| R[..E].to_string())
		} else {
			None
		};
		if let Some(V) = Value {
			Out.push((Key, V));
		}
		for (Open, Close) in [("<dict>", "</dict>"), ("<array>", "</array>")] {
			if Rest.starts_with(Open) {
				if let Some(E) = Rest.find(Close) {
					Rest = &Rest[E + Close.len()..];
				}
			}
		}
	}
	Some(Out)

}

fn bplist(b: &[u8]) -> Option<Vec<(String, String)>> {

	let T = b.len().checked_sub(32)?;
	let OffSize = *b.get(T + 6)? as usize;
	let RefSize = *b.get(T + 7)? as usize;
	let Be = |S: &[u8]| S.iter().fold(0u64, |a, &X| (a << 8) | X as u64);
	let Count = Be(b.get(T + 8..T + 16)?) as usize;
	let Top = Be(b.get(T + 16..T + 24)?) as usize;
	let Table = Be(b.get(T + 24..T + 32)?) as usize;
	if OffSize == 0 || RefSize == 0 || Count > 1 << 20 {
		return None;
	}
	let Offset = |Obj: usize| -> Option<usize> { Some(Be(b.get(Table + Obj * OffSize..Table + (Obj + 1) * OffSize)?) as usize) };
	let Head = |O: usize| -> Option<(u8, usize, usize)> {
		let M = *b.get(O)?;
		let (Ty, Low) = (M >> 4, (M & 0x0f) as usize);
		if Low == 0x0f && matches!(Ty, 0x4..=0x6 | 0xa | 0xd) {
			let Im = *b.get(O + 1)?;
			let N = 1usize << (Im & 0x0f);
			Some((Ty, Be(b.get(O + 2..O + 2 + N)?) as usize, O + 2 + N))
		} else {
			Some((Ty, Low, O + 1))
		}
	};
	let String = |Obj: usize| -> Option<String> {
		let (Ty, Len, At) = Head(Offset(Obj)?)?;
		match Ty {
			0x5 => Some(String::from_utf8_lossy(b.get(At..At + Len)?).into_owned()),
			0x6 => {
				let Units: Vec<u16> = (0..Len).map(|K| Some(u16::from_be_bytes(b.get(At + K * 2..At + K * 2 + 2)?.try_into().ok()?))).collect::<Option<_>>()?;
				Some(String::from_utf16_lossy(&Units))
			}
			0x1 => {
				let N = 1usize << Len;
				Some((Be(b.get(At..At + N)?) as i64).to_string())
			}
			_ => None,
		}
	};
	let (Ty, N, At) = Head(Offset(Top)?)?;
	if Ty != 0xd {
		return None;
	}
	let R = |K: usize| -> Option<usize> { Some(Be(b.get(At + K * RefSize..At + (K + 1) * RefSize)?) as usize) };
	let mut Out = Vec::new();
	for K in 0..N.min(4096) {
		let (Some(Kr), Some(Vr)) = (R(K), R(N + K)) else { break };
		if let (Some(Key), Some(V)) = (String(Kr), String(Vr)) {
			Out.push((Key, V));
		}
	}
	Some(Out)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;

	pub(super) fn axml_doc(Elems: &[(&str, &[(&str, u8, u32)])], Text: &str) -> Vec<u8> {

		let mut Strings: Vec<String> = Vec::new();
		let mut Sid = |S: &str| -> u32 {
			if let Some(I) = Strings.iter().position(|X| X == S) {
				return I as u32;
			}
			Strings.push(S.to_string());
			Strings.len() as u32 - 1
		};
		let TextId = Sid(Text);
		let mut Chunks = Vec::new();
		for (Tag, Attrs) in Elems {
			let Name = Sid(Tag);
			let mut C = Vec::new();
			C.extend(0x0102u16.to_le_bytes());
			C.extend(16u16.to_le_bytes());
			C.extend(((36 + 20 * Attrs.len()) as u32).to_le_bytes());
			C.extend([0u8; 8]);
			C.extend(u32::MAX.to_le_bytes());
			C.extend(Name.to_le_bytes());
			C.extend(20u16.to_le_bytes());
			C.extend(20u16.to_le_bytes());
			C.extend((Attrs.len() as u16).to_le_bytes());
			C.extend([0u8; 6]);
			for (An, Ty, Data) in Attrs.iter() {
				let An = Sid(An);
				C.extend(u32::MAX.to_le_bytes());
				C.extend(An.to_le_bytes());
				C.extend(if *Ty == 3 { TextId } else { u32::MAX }.to_le_bytes());
				C.extend(8u16.to_le_bytes());
				C.push(0);
				C.push(*Ty);
				C.extend(if *Ty == 3 { TextId } else { *Data }.to_le_bytes());
			}
			Chunks.push(C);
		}
		for _ in Elems.iter() {
			let mut C = Vec::new();
			C.extend(0x0103u16.to_le_bytes());
			C.extend(16u16.to_le_bytes());
			C.extend(24u32.to_le_bytes());
			C.extend([0u8; 16]);
			Chunks.push(C);
		}
		let mut Data = Vec::new();
		let mut Offs = Vec::new();
		for S in &Strings {
			Offs.push(Data.len() as u32);
			let U: Vec<u16> = S.encode_utf16().collect();
			Data.extend((U.len() as u16).to_le_bytes());
			for X in U {
				Data.extend(X.to_le_bytes());
			}
			Data.extend([0, 0]);
		}
		while Data.len() % 4 != 0 {
			Data.push(0);
		}
		let Start = 28 + 4 * Strings.len();
		let mut Pool = Vec::new();
		Pool.extend(0x0001u16.to_le_bytes());
		Pool.extend(28u16.to_le_bytes());
		Pool.extend(((Start + Data.len()) as u32).to_le_bytes());
		Pool.extend((Strings.len() as u32).to_le_bytes());
		Pool.extend(0u32.to_le_bytes());
		Pool.extend(0u32.to_le_bytes());
		Pool.extend((Start as u32).to_le_bytes());
		Pool.extend(0u32.to_le_bytes());
		for O in Offs {
			Pool.extend(O.to_le_bytes());
		}
		Pool.extend(Data);
		let Body: Vec<u8> = std::iter::once(Pool).chain(Chunks).flatten().collect();
		let mut Out = Vec::new();
		Out.extend(0x0003u16.to_le_bytes());
		Out.extend(8u16.to_le_bytes());
		Out.extend(((8 + Body.len()) as u32).to_le_bytes());
		Out.extend(Body);
		Out

	}

	pub(super) fn zip_of(path: &Path, Members: &[(&str, &[u8])]) {

		let mut Z = zip::ZipWriter::new(File::create(path).unwrap());
		for (Name, Data) in Members {
			Z.start_file(*Name, zip::write::SimpleFileOptions::default()).unwrap();
			Z.write_all(Data).unwrap();
		}
		Z.finish().unwrap();

	}

	#[test]
	fn reads_a_windows_package() {

		let Dir = std::env::temp_dir().join(format!("fw-apppkg-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("app.msix");
		let Manifest = br#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:rescap="x">
  <Identity Name="Contoso.Hesap" Publisher="CN=Contoso &amp; Ortaklar, O=Contoso" Version="1.2.3.0" ProcessorArchitecture="x64" />
  <Properties><DisplayName>Hesap Makinesi</DisplayName><PublisherDisplayName>Contoso</PublisherDisplayName><Logo>Assets\StoreLogo.png</Logo></Properties>
  <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.22621.0" /></Dependencies>
  <Capabilities><rescap:Capability Name="runFullTrust" /><Capability Name="internetClient" /></Capabilities>
</Package>"#;
		zip_of(&P, &[("AppxManifest.xml", Manifest), ("Assets/StoreLogo.scale-100.png", b"\x89PNG small"), ("Assets/StoreLogo.scale-200.png", b"\x89PNG big")]);
		let (K, I) = info(&P).unwrap();
		assert_eq!(K, Kind::Msix);
		assert_eq!(I.name.as_deref(), Some("Hesap Makinesi"));
		assert_eq!(I.id.as_deref(), Some("Contoso.Hesap"));
		assert_eq!(I.version.as_deref(), Some("1.2.3.0"));
		assert_eq!(I.publisher.as_deref(), Some("Contoso"));
		assert_eq!(I.arch, ["x64"]);
		assert_eq!(I.min_os.as_deref(), Some("Windows 10.0.17763.0"));
		assert_eq!(I.permissions, 2);
		assert_eq!(I.icon_png.as_deref(), Some(&b"\x89PNG big"[..]));
		assert_eq!(publisher_cn("CN=Contoso & Ortaklar, O=Contoso"), "Contoso & Ortaklar");
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn reads_plists_binary_and_xml() {

		let Xml = br#"<?xml version="1.0"?><plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.ornek.uygulama</string>
<key>CFBundleIcons</key><dict><key>Ic</key><string>yok</string></dict>
<key>CFBundleShortVersionString</key><string>2.1</string>
<key>MinimumOSVersion</key><string>15.0</string></dict></plist>"#;
		let D = plist_strings(Xml).unwrap();
		assert!(D.contains(&("CFBundleIdentifier".into(), "com.ornek.uygulama".into())));
		assert!(D.contains(&("MinimumOSVersion".into(), "15.0".into())));
		assert!(!D.iter().any(|(k, _)| k == "Ic"));
		let mut b = b"bplist00".to_vec();
		let mut Offs = Vec::new();
		Offs.push(b.len());
		b.extend([0xd2, 1, 2, 3, 4]);
		Offs.push(b.len());
		b.extend([0x5c]);
		b.extend(b"CFBundleName");
		Offs.push(b.len());
		b.extend([0x5f, 0x10, 15]);
		b.extend(b"CFBundleVersion");
		Offs.push(b.len());
		b.extend([0x65]);
		for U in "Örnek".encode_utf16() {
			b.extend(U.to_be_bytes());
		}
		Offs.push(b.len());
		b.extend([0x52]);
		b.extend(b"42");
		let Table = b.len();
		for O in &Offs {
			b.push(*O as u8);
		}
		b.extend([0u8; 6]);
		b.extend([1, 1]);
		b.extend((Offs.len() as u64).to_be_bytes());
		b.extend(0u64.to_be_bytes());
		b.extend((Table as u64).to_be_bytes());
		let D = plist_strings(&b).unwrap();
		assert_eq!(D, [("CFBundleName".into(), "Örnek".into()), ("CFBundleVersion".into(), "42".into())]);

	}

	#[test]
	#[ignore]
	fn real_packages() {
		for P in std::env::var("FW_PACKAGES").unwrap_or_default().split(';').filter(|P| !P.is_empty()) {
			let R = info(Path::new(P)).map(|(K, mut I)| {
				if let (Ok(Dir), Some(Png)) = (std::env::var("FW_ICON_OUT"), &I.icon_png) {
					let Name = Path::new(P).file_stem().unwrap().to_string_lossy().into_owned();
					std::fs::write(Path::new(&Dir).join(format!("{Name}.png")), Png).unwrap();
				}
				let Icon = I.icon_png.take().map(|V| V.len());
				(K, I, Icon)
			});
			println!("{P}
  {R:?}");
		}
	}

	#[test]
	fn unescapes_entities() {
		assert_eq!(unescape("A &amp; B &lt;x&gt; &#252;&#x131; &bogus; &"), "A & B <x> üı &bogus; &");
	}
}
