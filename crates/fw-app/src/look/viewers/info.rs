use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_core::{Entry, EntryKind, format};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::image_cache::ImageCache;
use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::t;
use crate::theme::Palette;

#[derive(Default)]
pub struct InfoCard {
	view: Option<Entity<InfoView>>,
}

impl Viewer for InfoCard {
	fn name(&self) -> &'static str {
		"info"
	}
	fn priority(&self) -> i32 {
		i32::MIN
	}
	fn can_handle(&self, _f: &Probe) -> bool {
		true
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Images = crate::look::LookManager::images(Cx);
		let path = F.path.clone();
		let (Exists, IsDir) = (F.exists, F.is_dir);
		self.view = Some(Cx.new(|Cx| InfoView::new(path, Exists, IsDir, Images, Cx)));
		let H = if F.exists && !F.is_dir && fw_win::apppkg::kind_of(&F.path).is_some() {
			380.0
		} else if F.exists && !F.is_dir && F.head.starts_with(b"ELF") {
			300.0
		} else if F.exists && !F.is_dir && (is_pe_ext(&F.path) || has_ext(&F.path, &["cer", "crt", "der", "pem"])) {
			260.0
		} else {
			210.0
		};
		let mut P = Prepared::new((520.0, H), super::file_name(&F.path));
		P.resizable = false;
		P

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		match &self.view {
			Some(V) => V.clone().into_any_element(),
			None => div().into_any_element(),
		}
	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

pub struct InfoView {
	path: PathBuf,
	exists: bool,
	entry: Option<Entry>,
	images: Entity<ImageCache>,
	folder: Option<(u64, u64, u64, bool)>,
	drive: Option<(u64, u64, String)>,
	pe: Option<fw_win::pe::PeInfo>,
	cert: Option<fw_win::cert::CertInfo>,
	app: Option<(fw_win::apppkg::Kind, fw_win::apppkg::AppInfo)>,
	app_icon: Option<Arc<RenderImage>>,
	elf: Option<fw_win::elf::ElfInfo>,
	cancel: Arc<AtomicBool>,
}

impl Drop for InfoView {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

fn ms(T: std::io::Result<std::time::SystemTime>) -> i64 {
	T.ok().and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_millis() as i64)
}

fn has_ext(P: &Path, List: &[&str]) -> bool {
	P.extension().and_then(|E| E.to_str()).is_some_and(|E| List.iter().any(|X| X.eq_ignore_ascii_case(E)))
}

pub(crate) fn is_pe_ext(P: &Path) -> bool {

	const EXT: &[&str] = &["exe", "dll", "sys", "ocx", "cpl", "scr", "drv", "efi", "mui", "ax"];
	P.extension().and_then(|E| E.to_str()).is_some_and(|E| EXT.iter().any(|X| X.eq_ignore_ascii_case(E)))

}

fn maybe_elf(P: &Path) -> bool {
	P.extension().is_none() || has_ext(P, &["so", "o", "ko", "elf", "axf", "out", "bin", "prx", "mod", "dbg"]) || P.to_string_lossy().contains(".so.")
}

fn is_drive_root(P: &Path) -> bool {

	let S = P.to_string_lossy();
	let B = S.as_bytes();
	(B.len() == 2 || (B.len() == 3 && (B[2] == b'\\' || B[2] == b'/'))) && B[1] == b':' && B[0].is_ascii_alphabetic()

}

impl InfoView {
	fn new(path: PathBuf, Exists: bool, IsDir: bool, Images: Entity<ImageCache>, Cx: &mut Context<Self>) -> Self {

		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		let entry = std::fs::metadata(&path).ok().map(|M| {
			let Name = super::file_name(&path);
			let Kind = if M.is_dir() { EntryKind::Dir } else { EntryKind::File };
			Entry::new(&Name, Kind, M.len(), ms(M.modified()), ms(M.created()), 0)
		});
		let mut V = Self { path, exists: Exists, entry, images: Images, folder: None, drive: None, pe: None, cert: None, app: None, app_icon: None, elf: None, cancel: Default::default() };
		if IsDir && is_drive_root(&V.path) {
			let Root = V.path.clone();
			let Task = Cx.background_spawn(async move { fw_win::volume::volume_info(&Root).ok() });
			Cx.spawn(async move |This, Cx| {
				if let Some(I) = Task.await {
					let _ = This.update(Cx, |V, Cx| {
						V.drive = Some((I.free, I.total, I.label));
						Cx.notify();
					});
				}
			})
			.detach();
		} else if IsDir {
			V.count_folder(Cx);
		} else if Exists && has_ext(&V.path, &["cer", "crt", "der", "pem"]) {
			let File = V.path.clone();
			let Task = Cx.background_spawn(async move { fw_win::cert::info(&File) });
			Cx.spawn(async move |This, Cx| {
				if let Some(I) = Task.await {
					let _ = This.update(Cx, |V, Cx| {
						V.cert = Some(I);
						Cx.notify();
					});
				}
			})
			.detach();
		} else if Exists && fw_win::apppkg::kind_of(&V.path).is_some() {
			let File = V.path.clone();
			let Task = Cx.background_spawn(async move {
				let (Kind, mut Info) = fw_win::apppkg::info(&File)?;
				let icon = Info.icon_png.take().and_then(|B| fw_win::apppkg::icon(&B, 256));
				Some((Kind, Info, icon))
			});
			Cx.spawn(async move |This, Cx| {
				if let Some((Kind, Info, icon)) = Task.await {
					let _ = This.update(Cx, |V, Cx| {
						V.app_icon = icon.as_ref().and_then(crate::image_cache::to_render_image);
						V.app = Some((Kind, Info));
						Cx.notify();
					});
				}
			})
			.detach();
		} else if Exists && !IsDir && !is_pe_ext(&V.path) && maybe_elf(&V.path) {
			let File = V.path.clone();
			let Task = Cx.background_spawn(async move { fw_win::elf::is_elf(&File).then(|| fw_win::elf::info(&File)).flatten() });
			Cx.spawn(async move |This, Cx| {
				if let Some(I) = Task.await {
					let _ = This.update(Cx, |V, Cx| {
						V.elf = Some(I);
						Cx.notify();
					});
				}
			})
			.detach();
		} else if Exists && is_pe_ext(&V.path) {
			let File = V.path.clone();
			let Task = Cx.background_spawn(async move { fw_win::pe::info(&File) });
			Cx.spawn(async move |This, Cx| {
				if let Some(I) = Task.await {
					let _ = This.update(Cx, |V, Cx| {
						V.pe = Some(I);
						Cx.notify();
					});
				}
			})
			.detach();
		}
		V

	}

	fn count_folder(&mut self, Cx: &mut Context<Self>) {

		self.folder = Some((0, 0, 0, false));
		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<(u64, u64, u64, bool)>();
		let Dir = self.path.clone();
		let Cancel = self.cancel.clone();
		std::thread::Builder::new()
			.name("look-foldersize".into())
			.spawn(move || {
				let mut Last = std::time::Instant::now();
				let Tx2 = Tx.clone();
				let R = crate::preview::size_cache().get_or_compute(&Dir, &|| Cancel.load(Ordering::Relaxed), &mut |S| {
					if Last.elapsed().as_millis() > 150 {
						Last = std::time::Instant::now();
						let _ = Tx2.unbounded_send((S.files, S.dirs, S.bytes, false));
					}
				});
				if let Ok(S) = R {
					let _ = Tx.unbounded_send((S.files, S.dirs, S.bytes, true));
				}
			})
			.ok();
		Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			while let Some(S) = Rx.next().await {
				if This
					.update(Cx, |V, Cx| {
						V.folder = Some(S);
						Cx.notify();
					})
					.is_err()
				{
					break;
				}
			}
		})
		.detach();

	}
}

fn line(P: &Palette, K: &'static str, V: String) -> AnyElement {
	h_flex().gap_2().text_sm().child(div().text_color(P.text_secondary).child(K)).child(div().text_color(P.text).child(V)).into_any_element()
}

impl Render for InfoView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Name = super::file_name(&self.path);
		let Thumb = match (&self.entry, self.path.parent()) {
			_ if self.app_icon.is_some() => self.app_icon.clone(),
			(Some(E), Some(Dir)) => {
				let (E, Dir) = (E.clone(), Dir.to_path_buf());
				self.images.update(Cx, |C, Cx| C.thumbnail(&Dir, &E, 128, Cx))
			}
			_ => None,
		};
		let mut Lines: Vec<AnyElement> = Vec::new();
		if !self.exists && !self.path.to_string_lossy().starts_with("::") {
			Lines.push(div().text_sm().text_color(P.danger).child(t!("Dosya bulunamadı")).into_any_element());
		}
		if let Some((Free, Total, Label)) = &self.drive {
			if !Label.is_empty() {
				Lines.push(line(&P, t!("Etiket"), Label.clone()));
			}
			Lines.push(line(&P, t!("Boş"), format!("{} / {}", format::size(*Free), format::size(*Total))));
		} else if let Some((Files, Dirs, Bytes, Done)) = self.folder {
			let More = if Done { String::new() } else { format!(" — {}", t!("hesaplanıyor…")) };
			Lines.push(line(&P, t!("Boyut"), format!("{}{More}", format::size(Bytes))));
			Lines.push(line(&P, t!("İçerik"), format!("{Files} {}, {Dirs} {}", t!("dosya"), t!("klasör"))));
		} else if let Some(E) = self.entry.as_ref().filter(|E| !E.is_dir()) {
			Lines.push(line(&P, t!("Boyut"), format::size(E.size)));
		}
		if let Some(C) = &self.cert {
			Lines.push(line(&P, t!("Verilen"), C.subject.clone()));
			Lines.push(line(&P, t!("Veren"), C.issuer.clone()));
			let Now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64);
			let State = if Now > C.not_after {
				format!(" ({})", t!("süresi dolmuş"))
			} else if Now < C.not_before {
				format!(" ({})", t!("henüz geçerli değil"))
			} else {
				String::new()
			};
			Lines.push(line(&P, t!("Geçerlilik"), format!("{} – {}{State}", day(C.not_before), day(C.not_after))));
		}
		if let Some(Pe) = &self.pe {
			if let Some(D) = Pe.description.as_ref().or(Pe.product.as_ref()) {
				Lines.push(line(&P, t!("Açıklama"), D.clone()));
			}
			if let Some(C) = &Pe.company {
				Lines.push(line(&P, t!("Şirket"), C.clone()));
			}
			let Ver = Pe.version.clone().map_or_else(|| Pe.arch.to_string(), |V| format!("{V} · {}", Pe.arch));
			Lines.push(line(&P, t!("Sürüm"), Ver));
		}
		if let Some((Kind, A)) = &self.app {
			let Kind = match Kind {
				fw_win::apppkg::Kind::Msix => t!("Windows uygulama paketi"),
				fw_win::apppkg::Kind::MsixBundle => t!("Windows uygulama paketi grubu"),
				fw_win::apppkg::Kind::Apk => t!("Android uygulaması"),
				fw_win::apppkg::Kind::Ipa => t!("iOS uygulaması"),
				fw_win::apppkg::Kind::Nuget => t!("NuGet paketi"),
			};
			Lines.push(line(&P, t!("Tür"), Kind.to_string()));
			if let Some(N) = &A.name {
				Lines.push(line(&P, t!("Uygulama"), N.clone()));
			}
			if let Some(Id) = &A.id {
				Lines.push(line(&P, t!("Kimlik"), Id.clone()));
			}
			if let Some(V) = &A.version {
				Lines.push(line(&P, t!("Sürüm"), V.clone()));
			}
			if let Some(V) = &A.publisher {
				Lines.push(line(&P, t!("Yayıncı"), V.clone()));
			}
			if !A.arch.is_empty() {
				Lines.push(line(&P, t!("İşlemci"), A.arch.join(", ")));
			}
			if let Some(V) = &A.min_os {
				Lines.push(line(&P, t!("En düşük sistem"), V.clone()));
			}
			if A.permissions > 0 {
				Lines.push(line(&P, t!("İzinler"), A.permissions.to_string()));
			}
			if let Some(D) = &A.description {
				let Short: String = D.chars().take(140).collect();
				Lines.push(line(&P, t!("Açıklama"), if Short.len() < D.len() { format!("{Short}…") } else { Short }));
			}
		}
		if let Some(E) = &self.elf {
			use fw_win::elf::Kind as K;
			let Kind = match E.kind {
				K::Executable => t!("program"),
				K::Shared => t!("paylaşılan kitaplık"),
				K::Relocatable => t!("nesne dosyası"),
				K::Core => t!("bellek dökümü"),
				K::Unknown => "",
			};
			Lines.push(line(&P, t!("Tür"), format!("ELF {} bit {Kind}", E.bits).trim_end().to_string()));
			let Os = E.os.map(|O| format!(" · {O}")).unwrap_or_default();
			Lines.push(line(&P, t!("İşlemci"), format!("{}{Os}", E.machine)));
			if let Some(I) = &E.interpreter {
				Lines.push(line(&P, t!("Yükleyici"), I.clone()));
			}
			if let Some(S) = &E.soname {
				Lines.push(line(&P, t!("Kitaplık adı"), S.clone()));
			}
			if !E.needed.is_empty() {
				let More = E.needed.len().saturating_sub(4);
				let mut S = E.needed.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
				if More > 0 {
					S.push_str(&format!(" +{More}"));
				}
				Lines.push(line(&P, t!("Gerekli kitaplıklar"), S));
			}
		}
		if let Some(E) = &self.entry {
			if E.modified_ms != 0 {
				Lines.push(line(&P, t!("Değiştirme"), format::datetime(E.modified_ms)));
			}
		}
		h_flex()
			.size_full()
			.p_5()
			.gap_5()
			.items_center()
			.child(
				div()
					.size(px(128.))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.map(|D| match Thumb {
						Some(Img) => D.child(img_element(Img)).into_any_element(),
						None => {
							let icon = if self.drive.is_some() || is_drive_root(&self.path) { L::HardDrive } else { L::File };
							D.child(Icon::new(icon).size(px(72.)).text_color(P.text_secondary)).into_any_element()
						}
					}),
			)
			.child(
				v_flex()
					.min_w_0()
					.gap_1p5()
					.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(P.text).truncate().child(crate::rtl::display_text(&Name)))
					.children(Lines),
			)

	}
}

fn img_element(Img: Arc<RenderImage>) -> impl IntoElement {
	gpui::img(Img).max_w(px(128.)).max_h(px(128.)).object_fit(ObjectFit::Contain)
}

fn day(Ms: i64) -> String {
	format::date(Ms)
}
