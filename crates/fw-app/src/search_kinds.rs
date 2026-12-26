use crate::icons::{Category, KNOWN_EXTS, category_for_ext};

const KEYS: [&str; 14] = ["kind", "type", "tür", "tur", "art", "typ", "tipo", "clase", "genre", "soort", "rodzaj", "вид", "тип", "نوع"];

fn kinds_of(Word: &str) -> &'static [Category] {

	use Category::*;
	match Word {
		"picture" | "pictures" | "image" | "images" | "photo" | "photos" | "pic" | "pics" | "resim" | "resimler" | "fotoğraf" | "fotograf"
		| "görüntü" | "görsel" | "bild" | "bilder" | "foto" | "fotos" | "imagen" | "imagem" | "immagine" | "afbeelding" | "obraz"
		| "изображение" | "фото" | "صورة" | "صور" => &[Image],
		"video" | "videos" | "movie" | "movies" | "film" | "filme" | "vídeo" | "видео" | "wideo" | "فيديو" | "أفلام" | "افلام" => &[Video],
		"music" | "audio" | "song" | "songs" | "sound" | "müzik" | "muzik" | "ses" | "şarkı" | "musik" | "música" | "musica" | "musique"
		| "muziek" | "muzyka" | "музыка" | "صوت" | "صوتيات" | "موسيقى" => &[Audio],
		"document" | "documents" | "doc" | "docs" | "belge" | "belgeler" | "doküman" | "dokument" | "dokumente" | "documento"
		| "documentos" | "документ" | "مستند" | "مستندات" | "وثيقة" | "وثائق" => &[Document, Spreadsheet, Pdf, Text],
		"archive" | "archives" | "zip" | "compressed" | "arşiv" | "arsiv" | "archiv" | "archivo" | "arquivo" | "архив"
		| "أرشيف" | "ارشيف" | "مضغوط" => &[Archive],
		"program" | "programs" | "app" | "apps" | "exe" | "uygulama" | "programm" | "programme" | "programa" | "программа"
		| "تطبيق" | "تطبيقات" | "برنامج" | "برامج" => &[Executable],
		"code" | "kod" | "código" | "codigo" | "код" | "كود" | "برمجة" | "شفرة" => &[Code],
		"text" | "txt" | "metin" | "texto" | "texte" | "текст" | "نص" | "نصوص" => &[Text],
		"spreadsheet" | "spreadsheets" | "sheet" | "table" | "tablo" | "tabelle" | "جدول" | "جداول" => &[Spreadsheet],
		"pdf" => &[Pdf],
		_ => &[],
	}

}

fn kind_word(Word: &str) -> Option<Vec<&'static str>> {

	let (Key, Value) = Word.split_once(':')?;
	let Key = Key.to_lowercase();
	if !KEYS.contains(&Key.as_str()) {
		return None;
	}
	let Value = Value.trim_start_matches('=').to_lowercase();
	let Kinds = kinds_of(&Value);
	if Kinds.is_empty() {
		return None;
	}
	Some(KNOWN_EXTS.iter().copied().filter(|E| Kinds.contains(&category_for_ext(E))).collect())

}

pub fn expand(text: &str) -> String {

	if !text.contains(':') || !text.split_whitespace().any(|W| kind_word(W).is_some()) {
		return text.to_string();
	}
	text.split_whitespace().map(|W| kind_word(W).map_or_else(|| W.to_string(), |Exts| format!("ext:{}", Exts.join(",")))).collect::<Vec<_>>().join(" ")

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_kind_becomes_its_extensions() {

		let F = fw_core::namefilter::parse(&expand("kind:video tatil"));
		assert_eq!(F.name, "tatil");
		assert!(F.ext_ok("a.MP4") && F.ext_ok("b.mkv") && !F.ext_ok("c.jpg") && !F.ext_ok("d.pdf"));
		for Q in ["art:=video", "tür:video", "Kind:=Videos", "TYPE:film"] {
			let F = fw_core::namefilter::parse(&expand(Q));
			assert!(F.name.is_empty() && F.ext_ok("x.mov") && !F.ext_ok("x.png"), "{Q}");
		}
		let Docs = fw_core::namefilter::parse(&expand("kind:document"));
		assert!(Docs.ext_ok("a.docx") && Docs.ext_ok("a.pdf") && Docs.ext_ok("a.xlsx") && Docs.ext_ok("a.txt") && !Docs.ext_ok("a.mp3"));
		let Pics = fw_core::namefilter::parse(&expand("tür:resim"));
		assert!(Pics.ext_ok("a.jpg") && Pics.ext_ok("a.heic") && !Pics.ext_ok("a.mp4"));

	}

	#[test]
	fn other_texts_stay_as_they_are() {
		for Q in ["", "rapor", "C:\\a b", "kind:", "kind:nothing-we-know", "note: video", "tag:video", "ext:pdf", "*.mp4"] {
			assert_eq!(expand(Q), Q, "{Q}");
		}
	}

	#[test]
	fn every_kind_has_extensions_and_every_listed_extension_a_kind() {

		use Category::*;
		for K in [Image, Video, Audio, Archive, Code, Document, Spreadsheet, Pdf, Executable, Text] {
			assert!(KNOWN_EXTS.iter().any(|E| category_for_ext(E) == K), "{K:?}");
		}
		for E in KNOWN_EXTS {
			assert_ne!(category_for_ext(E), Other, "{E} is listed but has no kind");
		}

	}
}
