use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use gpui::{App, SharedString, Window};
use fw_convert::{DocFormat, PictureFormat, PictureOptions};

use crate::t;

pub fn doc_targets(Items: &[PathBuf]) -> Vec<DocFormat> {

	let Exts: Vec<String> = Items.iter().map(|P| fw_convert::ext_of(P)).collect();
	fw_convert::document_targets(Exts.iter().map(String::as_str))

}

pub fn all_pdf(Items: &[PathBuf]) -> bool {
	!Items.is_empty() && Items.iter().all(|P| fw_convert::ext_of(P) == "pdf")
}

pub const PAGE_FORMATS: [PictureFormat; 2] = [PictureFormat::Png, PictureFormat::Jpeg];

const DPIS: [u32; 6] = [72, 96, 150, 200, 300, 600];
const QUALITIES: [u8; 6] = [60, 75, 85, 90, 95, 100];

fn named(Paths: &[PathBuf]) -> String {

	let Some(First) = Paths.first() else { return crate::i18n::items(0) };
	let Name = fw_core::history::display_name(First);
	let Name: String = if Name.chars().count() > 44 { Name.chars().take(43).chain(std::iter::once('…')).collect() } else { Name };
	match Paths.len() - 1 {
		0 => Name,
		More => t!("{name} ve {n} öğe daha").replace("{name}", &Name).replace("{n}", &More.to_string()),
	}

}

struct Report {
	failed: Vec<(String, String)>,
	notes: Vec<String>,
	complete: bool,
}

impl Report {
	fn new() -> Self {
		Report { failed: Vec::new(), notes: Vec::new(), complete: true }
	}

	fn note(&mut self, File: &str, Many: bool, Notes: &[String]) {
		for N in Notes {
			let Line = if Many { format!("{File}: {N}") } else { N.clone() };
			if !self.notes.contains(&Line) {
				self.notes.push(Line);
			}
		}
	}
}

fn job(Cx: &mut App, Title: String, Dirs: Vec<PathBuf>, Work: impl FnOnce(&Arc<fw_win::fileops::Tracker>) -> anyhow::Result<Report> + Send + 'static) {

	let Touched = Arc::new(Mutex::new(fw_core::touched::Touched::default()));
	let ForWorker = Touched.clone();
	let ForDone = Touched;
	crate::status_center::start_with(
		Cx,
		Title.clone(),
		move |T| {
			*ForWorker.lock().unwrap() = crate::status_center::within(&Dirs);
			let Report = Work(&T)?;
			if !Report.notes.is_empty() {
				if let Some(Retitle) = &T.retitle {
					Retitle(format!("{Title} ({})", Report.notes.join("; ")));
				}
			}
			match Report.failed.first() {
				Some((Name, Why)) => anyhow::bail!(
					"{}",
					t!("{n} dosya dönüştürülemedi. İlki: {name}: {why}").replace("{n}", &Report.failed.len().to_string()).replace("{name}", Name).replace("{why}", Why)
				),
				None => Ok(Report.complete),
			}
		},
		Some(Box::new(move |_, Cx: &mut App| {
			let Touched = std::mem::take(&mut *ForDone.lock().unwrap());
			crate::workspace::reread_touched(&Touched, Cx);
		})),
	);

}

fn dirs_of(Sources: &[PathBuf]) -> Vec<PathBuf> {
	Sources.iter().filter_map(|P| P.parent().map(|D| D.to_path_buf())).collect()
}

pub fn convert_documents(Cx: &mut App, Sources: Vec<PathBuf>, Format: DocFormat) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	let Dirs = dirs_of(&Sources);
	let DocxTemplate = {
		let Path = Cx.global::<crate::settings::Settings>().docx_template.trim().to_string();
		(!Path.is_empty()).then(|| PathBuf::from(Path))
	};
	job(Cx, Title, Dirs, move |T| {
		let mut Report = Report::new();
		let N = Sources.len() as u32;
		for (I, Source) in Sources.iter().enumerate() {
			if T.cancel.load(Ordering::Relaxed) {
				Report.complete = false;
				break;
			}
			let Name = fw_core::history::display_name(Source);
			(T.on_progress)(N, I as u32, Some(Name.clone()));
			let Result = std::panic::catch_unwind(|| fw_convert::convert_document_file_with_template(Source, Format, DocxTemplate.as_deref()))
				.unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read")));
			match Result {
				Ok(Done) => Report.note(&Name, Sources.len() > 1, &Done.notes),
				Err(E) => {
					log::warn!("convert to {}: {}: {E:#}", Format.label(), Source.display());
					Report.failed.push((Name, format!("{E:#}")));
				}
			}
		}
		Ok(Report)
	});

}

pub fn convert_pictures_to_pdf(Cx: &mut App, Sources: Vec<PathBuf>, Options: PictureOptions, OneFile: bool) {

	let Title = format!("{} {} → PDF", t!("Dönüştürülüyor:"), named(&Sources));
	let Dirs = dirs_of(&Sources);
	job(Cx, Title, Dirs, move |T| {
		let mut Report = Report::new();
		let Progress = |Done: u32, Total: u32, Name: &str| (T.on_progress)(Total, Done, Some(Name.to_string()));
		if OneFile {
			match fw_win::convert_documents::pictures_to_pdf(&Sources, &Options, &T.cancel, &Progress) {
				Ok(Some(Made)) => {
					for (Path, Why) in &Made.skipped {
						log::warn!("convert to PDF: {}: {Why}", Path.display());
					}
					if let Some((Path, Why)) = Made.skipped.first() {
						Report.notes.push(
							t!("{n} resim okunamadı ve PDF'e girmedi. İlki: {name}: {why}").replace("{n}", &Made.skipped.len().to_string()).replace("{name}", &fw_core::history::display_name(Path)).replace("{why}", Why),
						);
					}
				}
				Ok(None) => Report.complete = false,
				Err(E) => Report.failed.push((named(&Sources), format!("{E:#}"))),
			}
		} else {
			let Outcomes = fw_win::convert_documents::pictures_to_pdfs(&Sources, &Options, &T.cancel, &Progress);
			Report.complete = Outcomes.len() == Sources.len();
			for O in Outcomes {
				if let Err(E) = O.result {
					log::warn!("convert to PDF: {}: {E:#}", O.source.display());
					Report.failed.push((fw_core::history::display_name(&O.source), format!("{E:#}")));
				}
			}
		}
		Ok(Report)
	});

}

pub fn convert_pdf_pages(Cx: &mut App, Sources: Vec<PathBuf>, Format: PictureFormat, Options: PictureOptions, Dpi: u32) {

	let Title = format!("{} {} → {}", t!("Dönüştürülüyor:"), named(&Sources), Format.label());
	let Dirs = dirs_of(&Sources);
	job(Cx, Title, Dirs, move |T| {
		let mut Report = Report::new();
		let Progress = |Done: u32, Total: u32, Name: &str| (T.on_progress)(Total, Done, Some(Name.to_string()));
		let Outcomes = fw_win::convert_documents::pdf_pages(&Sources, Format, &Options, Dpi, &T.cancel, &Progress);
		Report.complete = Outcomes.len() == Sources.len() && !T.cancel.load(Ordering::Relaxed);
		for O in Outcomes {
			if let Err(E) = O.result {
				log::warn!("convert PDF to {}: {}: {E:#}", Format.label(), O.source.display());
				Report.failed.push((fw_core::history::display_name(&O.source), format!("{E:#}")));
			}
		}
		Ok(Report)
	});

}

pub fn pdf_pages_options_dialog(Items: Vec<PathBuf>, Format: PictureFormat, window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	let Dpi = std::rc::Rc::new(std::cell::Cell::new(2usize));
	let Quality = std::rc::Rc::new(std::cell::Cell::new(3usize));
	let Key = format!("pdfpages:{}", Format.label());
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, &Key, &[&Dpi, &Quality]);
	let mut Choices = vec![Choice { label: t!("Çözünürlük").into(), options: DPIS.iter().map(|d| SharedString::from(format!("{d} dpi"))).collect(), selected: Dpi.clone() }];
	if Format.lossy() {
		Choices.push(Choice { label: t!("Kalite").into(), options: QUALITIES.iter().map(|Q| SharedString::from(Q.to_string())).collect(), selected: Quality.clone() });
	}
	let Title = t!("{format} biçimine dönüştür").replace("{format}", Format.label());
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, &Key, &[&Dpi, &Quality]);
		}
		let (Options, Dpi) = pdf_pages_rows(Dpi.get(), Quality.get());
		convert_pdf_pages(Cx, Items.clone(), Format, Options, Dpi);
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, window, Cx);

}

fn pdf_pages_rows(Dpi: usize, Quality: usize) -> (PictureOptions, u32) {
	(PictureOptions { quality: QUALITIES.get(Quality).copied().unwrap_or(90), ..Default::default() }, DPIS.get(Dpi).copied().unwrap_or(150))
}

pub fn pdf_pages_defaults(Cx: &App, Format: PictureFormat) -> (PictureOptions, u32) {
	crate::convert_defaults::rows(Cx, &format!("pdfpages:{}", Format.label()), 2).map_or((PictureOptions::default(), 150), |V| pdf_pages_rows(V[0], V[1]))
}

pub fn pictures_pdf_defaults(Cx: &App) -> PictureOptions {
	crate::convert_defaults::rows(Cx, "picturespdf", 1)
		.map_or_else(PictureOptions::default, |V| PictureOptions { quality: QUALITIES.get(V[0]).copied().unwrap_or(90), ..Default::default() })
}

pub fn pictures_pdf_options_dialog(Items: Vec<PathBuf>, OneFile: bool, window: &mut Window, Cx: &mut App) {

	use crate::prompt::{Button, Choice, Kind};
	let Quality = std::rc::Rc::new(std::cell::Cell::new(3usize));
	let (Check, Keep, Reset) = crate::convert_defaults::prepare(Cx, "picturespdf", &[&Quality]);
	let Choices = vec![Choice { label: t!("Kalite").into(), options: QUALITIES.iter().map(|q| SharedString::from(q.to_string())).collect(), selected: Quality.clone() }];
	let Title = t!("{format} biçimine dönüştür").replace("{format}", "PDF");
	let Message = format!("{}: {}", t!("Seçili"), crate::i18n::items(Items.len()));
	let Go = Button::new(t!("Dönüştür"), Kind::Primary, move |_, _, Cx| {
		if Keep.get() {
			crate::convert_defaults::save(Cx, "picturespdf", &[&Quality]);
		}
		let Options = PictureOptions { quality: QUALITIES.get(Quality.get()).copied().unwrap_or(90), ..Default::default() };
		convert_pictures_to_pdf(Cx, Items.clone(), Options, OneFile);
		Ok(())
	});
	let Cancel = Button::new(t!("İptal"), Kind::Normal, |_, _, _| Ok(()));
	crate::prompt::show_with_checks(Title, Some(Message), Choices, vec![Check], vec![Go, Cancel], Reset, window, Cx);

}

#[cfg(test)]
mod tests {
	use super::*;

	fn p(S: &str) -> PathBuf {
		PathBuf::from(S)
	}

	#[test]
	fn the_menu_gets_the_targets_that_make_sense() {

		assert_eq!(doc_targets(&[p("a.md"), p("b.txt")]), [DocFormat::Pdf, DocFormat::Docx]);
		assert_eq!(doc_targets(&[p("a.DOCX")]), [DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html]);
		assert_eq!(doc_targets(&[p("a.epub"), p("b.odt")]), [DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html]);
		assert_eq!(doc_targets(&[p("a.md"), p("b.docx")]), [DocFormat::Pdf], "the one thing both can become");
		assert!(doc_targets(&[p("a.png")]).is_empty());
		assert!(doc_targets(&[]).is_empty());
		assert!(all_pdf(&[p("a.pdf"), p("B.PDF")]));
		assert!(!all_pdf(&[p("a.pdf"), p("b.txt")]));
		assert!(!all_pdf(&[]));

	}

	#[test]
	fn what_could_not_be_kept_is_said_once_with_the_file_when_there_are_many() {

		let mut R = Report::new();
		R.note("a.docx", true, &["headers are not carried".to_string()]);
		R.note("b.docx", true, &["headers are not carried".to_string()]);
		R.note("a.docx", true, &["headers are not carried".to_string()]);
		assert_eq!(R.notes, ["a.docx: headers are not carried", "b.docx: headers are not carried"]);
		let mut One = Report::new();
		One.note("a.docx", false, &["x".to_string()]);
		assert_eq!(One.notes, ["x"]);

	}
}
