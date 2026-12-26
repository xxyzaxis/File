use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use fw_ui::scrollbar::Scrollbar;
use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::{FluentBuilder as _, v_flex};
use fw_win::look::pdf::{Pdf, PdfError};
use fw_win::thumbs::Bgra;

use crate::look::config::LookSettings;
use crate::look::viewer::{Prepared, Probe, ThemeChoice, Viewer};
use crate::t;

const SETTLE: Duration = Duration::from_millis(150);
const GAP: f32 = 12.0;
const PAD: f32 = 16.0;

fn pdf_margins(Borderless: bool) -> (f32, f32) {
	if Borderless { (0.0, 4.0) } else { (PAD, GAP) }
}

enum Out {
	Page { page: u32, width: u32, img: Bgra },
	Sizes { from: usize, sizes: Vec<(f32, f32)> },
}

fn render_image(B: Bgra) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(B.width, B.height, B.data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

fn page_pixels(Avail: f32, (Pw, Ph): (f32, f32), Scale: f32) -> (u32, u32) {

	let W = (Avail.min(Pw * 2.0) * Scale).round().max(1.0);
	(W as u32, (W * Ph / Pw.max(1.0)).round().max(1.0) as u32)

}

fn asks_for(Want: u32, Have: Option<u32>, Pending: &HashSet<(u32, u32)>, Page: u32, Settled: bool) -> bool {
	Have != Some(Want)
		&& !Pending.contains(&(Page, Want))
		&& (Settled || (Have.is_none() && !Pending.iter().any(|(P, _)| *P == Page)))
}

#[derive(Default)]
pub struct PdfViewer {
	view: Option<Entity<PdfView>>,
	opened: Option<Opened>,
}

pub(crate) struct Opened {
	result: Result<Vec<(f32, f32)>, String>,
	req: mpsc::Sender<(u32, u32)>,
	out: futures::channel::mpsc::UnboundedReceiver<Out>,
}

pub(crate) fn open_pdf(Path: PathBuf, Wait: Duration) -> Opened {

	let (OpenedTx, OpenedRx) = mpsc::channel::<Result<Vec<(f32, f32)>, String>>();
	let (Req, ReqRx) = mpsc::channel::<(u32, u32)>();
	let (OutTx, Out) = futures::channel::mpsc::unbounded::<Out>();
	std::thread::Builder::new()
		.name("directlook-pdf".into())
		.spawn(move || worker(Path, OpenedTx, ReqRx, OutTx))
		.ok();
	let Result = OpenedRx.recv_timeout(Wait).unwrap_or_else(|_| Err(t!("PDF açılamadı.").to_string()));
	Opened { result: Result, req: Req, out: Out }

}

pub(crate) fn pane_view(opened: Opened, Bg: Hsla, Cx: &mut App) -> Option<Entity<PdfView>> {

	let Opened { result: Result, req: Req, out: Out } = opened;
	let Sizes = Result.ok().filter(|S| !S.is_empty())?;
	Some(Cx.new(|Cx| {
		Cx.on_release(|V: &mut PdfView, Cx| V.images.drain().for_each(|(_, (_, Img))| Cx.drop_image(Img, None))).detach();
		PdfView { pane: Some(Bg), ..PdfView::new(Sizes, None, Req, Out, Cx) }
	}))

}

impl Viewer for PdfViewer {
	fn name(&self) -> &'static str {
		"pdf"
	}
	fn priority(&self) -> i32 {
		-1
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && (F.ext == "pdf" || F.head.starts_with(b"%PDF-"))
	}
	fn loader(&self) -> Option<fn(&Probe) -> crate::look::viewer::Loaded> {
		Some(|F| Box::new(open_pdf(F.path.clone(), Duration::from_secs(120))))
	}
	fn take_loaded(&mut self, Loaded: crate::look::viewer::Loaded) {
		self.opened = Loaded.downcast::<Opened>().ok().map(|O| *O);
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Name = super::file_name(&F.path);
		let Opened { result: Result, req: ReqTx, out: OutRx } = self.opened.take().unwrap_or_else(|| open_pdf(F.path.clone(), Duration::from_secs(5)));
		let (Sizes, Error) = match Result {
			Ok(S) if !S.is_empty() => (S, None),
			Ok(_) => (Vec::new(), Some(t!("Bu PDF'te sayfa yok.").to_string())),
			Err(E) => (Vec::new(), Some(E)),
		};
		let Pages = Sizes.len();
		let First = Sizes.first().copied().unwrap_or((794.0, 1123.0));
		self.view = Some(Cx.new(|Cx| PdfView::new(Sizes, Error, ReqTx, OutRx, Cx)));
		let Title = match Pages {
			0 => Name,
			1 => format!("{}: {Name}", t!("1 sayfa")),
			N => format!("{N} {}: {Name}", t!("sayfa")),
		};
		let (Pad, _) = pdf_margins(Cx.global::<LookSettings>().look_pdf_borderless);
		let mut P = Prepared::new((First.0 + 2.0 * Pad, First.1 + 2.0 * Pad), Title);
		P.fit_ratio = 0.85;
		P.theme = Some(ThemeChoice::Dark);
		P.drag_by_body = false;
		P

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

fn worker(Path: PathBuf, opened: mpsc::Sender<Result<Vec<(f32, f32)>, String>>, Req: mpsc::Receiver<(u32, u32)>, Out: futures::channel::mpsc::UnboundedSender<Out>) {

	let pdf = match Pdf::open(&Path, None) {
		Ok(P) => P,
		Err(E) => {
			let Msg = match E.downcast_ref::<PdfError>() {
				Some(PdfError::Password) => t!("Bu PDF parola ile korunuyor; DirectLook parolalı PDF'leri henüz açmıyor."),
				_ => t!("Bu dosya PDF olarak okunamadı; bozuk olabilir."),
			};
			let _ = opened.send(Err(Msg.to_string()));
			return;
		}
	};
	let Count = pdf.page_count() as usize;
	let First = if Count > 0 { pdf.page_size(0).unwrap_or((794.0, 1123.0)) } else { (794.0, 1123.0) };
	if opened.send(Ok(vec![First; Count])).is_err() {
		return;
	}
	let mut NextSize = 1usize;
	loop {
		let First = if NextSize < Count {
			match Req.try_recv() {
				Ok(R) => R,
				Err(mpsc::TryRecvError::Empty) => {
					let To = (NextSize + 64usize).min(Count);
					let Sizes = (NextSize..To).map(|I| pdf.page_size(I as u32).unwrap_or(First)).collect();
					if Out.unbounded_send(Out::Sizes { from: NextSize, sizes: Sizes }).is_err() {
						return;
					}
					NextSize = To;
					continue;
				}
				Err(mpsc::TryRecvError::Disconnected) => return,
			}
		} else {
			match Req.recv() {
				Ok(R) => R,
				Err(_) => return,
			}
		};
		let mut Batch = vec![First];
		Batch.extend(Req.try_iter());
		for (Page, Width) in Batch.into_iter().rev() {
			match pdf.render(Page, Width) {
				Ok(Img) => {
					if Out.unbounded_send(Out::Page { page: Page, width: Width, img: Img }).is_err() {
						return;
					}
				}
				Err(E) => log::warn!("pdf page {Page}: {E:#}"),
			}
		}
	}

}

pub struct PdfView {
	sizes: Vec<(f32, f32)>,
	error: Option<String>,
	list: ListState,
	images: HashMap<u32, (u32, Arc<RenderImage>)>,
	pending: HashSet<(u32, u32)>,
	req: mpsc::Sender<(u32, u32)>,
	window_width: Option<u32>,
	settling: Option<Task<()>>,
	pane: Option<Hsla>,
	width: Rc<Cell<f32>>,
	_task: Task<()>,
}

impl PdfView {
	fn new(
		Sizes: Vec<(f32, f32)>,
		Error: Option<String>,
		Req: mpsc::Sender<(u32, u32)>,
		mut Out: futures::channel::mpsc::UnboundedReceiver<Out>,
		Cx: &mut Context<Self>,
	) -> Self {

		let List = ListState::new(Sizes.len(), ListAlignment::Top, px(800.));
		let Task = Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			while let Some(O) = Out.next().await {
				let (Page, Width, Img) = match O {
					Out::Page { page: Page, width: Width, img: Img } => (Page, Width, Img),
					Out::Sizes { from: From, sizes: Sizes } => {
						if This.update(Cx, |V, Cx| V.set_sizes(From, Sizes, Cx)).is_err() {
							break;
						}
						continue;
					}
				};
				let Some(Ri) = render_image(Img) else { continue };
				let IsOk = This.update(Cx, |V, Cx| {
					V.pending.remove(&(Page, Width));
					if let Some((_, Old)) = V.images.insert(Page, (Width, Ri)) {
						Cx.drop_image(Old, None);
					}
					V.evict(Cx);
					Cx.notify();
				});
				if IsOk.is_err() {
					break;
				}
			}
		});
		Self { sizes: Sizes, error: Error, list: List, images: HashMap::new(), pending: HashSet::new(), req: Req, window_width: None, settling: None, pane: None, width: Rc::default(), _task: Task }

	}

	fn set_sizes(&mut self, From: usize, Sizes: Vec<(f32, f32)>, Cx: &mut Context<Self>) {

		let mut Changed = false;
		for (K, S) in Sizes.into_iter().enumerate() {
			let I = From + K;
			if let Some(Old) = self.sizes.get_mut(I) {
				if *Old != S {
					*Old = S;
					self.list.splice(I..I + 1, 1);
					Changed = true;
				}
			}
		}
		if Changed {
			Cx.notify();
		}

	}

	fn evict(&mut self, Cx: &mut Context<Self>) {

		let Top = self.list.logical_scroll_top().item_ix as i64;
		let Far: Vec<u32> = self.images.keys().copied().filter(|&P| (P as i64 - Top).abs() > 6usize as i64).collect();
		for P in Far {
			if let Some((_, Img)) = self.images.remove(&P) {
				Cx.drop_image(Img, None);
			}
		}

	}

	fn watch_width(&mut self, Window: &Window, Cx: &mut Context<Self>) {

		let Now = (f32::from(Window.bounds().size.width) * Window.scale_factor()).round() as u32;
		if self.window_width.replace(Now).is_none_or(|Before| Before == Now) {
			return;
		}
		self.settling = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(SETTLE).await;
			let _ = This.update(Cx, |V, Cx| {
				V.settling = None;
				Cx.notify();
			});
		}));

	}

	fn render_page(&mut self, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let Some(&(Pw, Ph)) = self.sizes.get(Ix) else { return div().into_any_element() };
		let (Pad, Gap) = if self.pane.is_some() { (GAP, GAP) } else { pdf_margins(Cx.global::<LookSettings>().look_pdf_borderless) };
		let Known = self.width.get();
		let View = if Known > 0.0 { Known } else { f32::from(Window.bounds().size.width) };
		let Avail = (View - 2.0 * Pad).max(100.0);
		let Pane = self.pane.is_some();
		let Scale = Window.scale_factor();
		let (Want, WantH) = page_pixels(Avail, (Pw, Ph), Scale);
		let Page = Ix as u32;
		let Have = self.images.get(&Page).map(|(Width, Img)| (*Width, Img.clone()));
		let Ready = Known > 0.0 || self.pane.is_none();
		if Ready && asks_for(Want, Have.as_ref().map(|(Width, _)| *Width), &self.pending, Page, self.settling.is_none()) {
			self.pending.insert((Page, Want));
			let _ = self.req.send((Page, Want));
		}
		div()
			.w_full()
			.flex()
			.justify_center()
			.px(px(Pad))
			.pt(px(if Ix == 0 { Pad } else { 0. }))
			.pb(px(if Ix + 1 == self.sizes.len() { Pad } else { Gap }))
			.child(
				div()
					.map(|D| if Pane { D.w_full().max_w(px(Pw * 2.0)).aspect_ratio(Pw.max(1.0) / Ph.max(1.0)) } else { D.w(px(Want as f32 / Scale)).h(px(WantH as f32 / Scale)) })
					.bg(gpui::rgb(0xFFFFFF))
					.shadow_md()
					.when_some(Have, |D, (_, Img)| D.child(gpui::img(Img).size_full().object_fit(ObjectFit::Fill))),
			)
			.into_any_element()

	}
}

impl Render for PdfView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		self.watch_width(Window, Cx);
		if let Some(E) = &self.error {
			return v_flex()
				.size_full()
				.items_center()
				.justify_center()
				.gap_2()
				.child(Icon::new(L::File).size(px(40.)))
				.child(div().max_w(px(420.)).text_center().child(E.clone()))
				.into_any_element();
		}
		let (Width, Me) = (self.width.clone(), Cx.entity().downgrade());
		div()
			.relative()
			.size_full()
			.bg(self.pane.unwrap_or(gpui::rgb(0x2B2B2B).into()))
			.child(
				canvas(
					move |Bounds, Window, _| {
						let Now = f32::from(Bounds.size.width);
						if Width.replace(Now) != Now {
							Window.on_next_frame(move |_, Cx| {
								let _ = Me.update(Cx, |_, Cx| Cx.notify());
							});
						}
					},
					|_, _, _, _| {},
				)
				.absolute()
				.size_full(),
			)
			.child(list(self.list.clone(), Cx.processor(|This, Ix, Window, Cx| This.render_page(Ix, Window, Cx))).size_full())
			.when(self.pane.is_some(), |D| D.child(Scrollbar::measured("pdf-scrollbar", &self.list, crate::folder_view::scrollbar_mode())))
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{GAP, PAD, pdf_margins};

	#[test]
	fn pdf_margins_follow_borderless_setting() {

		assert_eq!(pdf_margins(false), (PAD, GAP));
		assert_eq!(pdf_margins(true), (0.0, 4.0));

	}

	use super::{HashSet, asks_for, page_pixels};

	#[test]
	fn a_page_is_rendered_at_the_size_it_is_shown() {

		let A4 = (793.7, 1122.5);
		assert_eq!(page_pixels(928.0, A4, 1.0), (928, 1312));
		assert_eq!(page_pixels(928.0, A4, 1.5), (1392, 1969));
		assert_eq!(page_pixels(5000.0, A4, 1.0).0, 1587, "never larger than twice the page's own size");
		assert_eq!(page_pixels(100.0, (0.0, 0.0), 1.0), (1, 1), "a page without a size");

	}

	#[test]
	fn pages_are_rendered_again_once_the_window_has_its_new_width() {

		let none = HashSet::new();
		assert!(asks_for(900, None, &none, 0, true), "a page just opened");
		assert!(!asks_for(900, Some(900), &none, 0, true), "already sharp");
		assert!(asks_for(901, Some(900), &none, 0, true), "one pixel off is blurred too");
		assert!(!asks_for(901, Some(900), &none, 0, false), "not on every pixel of a resize");
		let Asked = HashSet::from([(0, 900)]);
		assert!(!asks_for(900, None, &Asked, 0, true), "asked for once");
		assert!(!asks_for(901, None, &Asked, 0, false), "nor for every width a new page passes through");
		assert!(asks_for(901, None, &Asked, 1, false), "another page");
		assert!(asks_for(901, None, &Asked, 0, true), "the width it ends at");

	}
}
