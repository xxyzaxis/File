use gpui::*;
use fw_ui::text::Markdown;

use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::t;
use fw_win::docs::{Doc, Kind};

#[derive(Default)]
pub struct DocumentViewer {
	view: Option<Entity<DocView>>,
}

pub(super) struct DocView {
	doc: Option<Result<Markdown, String>>,
}

impl DocView {
	pub(super) fn load(Cx: &mut App, Read: impl FnOnce() -> Result<Markdown, String> + Send + 'static) -> Entity<Self> {
		Cx.new(|Cx| {
			let Task = Cx.background_spawn(async move { Read() });
			Cx.spawn(async move |This, Cx| {
				let Doc = Task.await;
				let _ = This.update(Cx, |V: &mut DocView, Cx| {
					V.doc = Some(Doc);
					Cx.notify();
				});
			}).detach();
			Self { doc: None }
		})
	}
}

impl Render for DocView {
	fn render(&mut self, Window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {

		let P = crate::theme::Palette::for_window(Window);
		let Page = div().id("dl-doc-scroll").size_full().overflow_y_scroll().bg(P.content_bg).text_color(P.text).px_8().py_6();
		match &self.doc {
			Some(Err(E)) => div().size_full().p_4().text_color(P.danger).child(crate::i18n::td(E)).into_any_element(),
			Some(Ok(Text)) => Text.in_pane(Page, Window).into_any_element(),
			_ => div().size_full().p_6().text_sm().text_color(P.text_secondary).child(t!("Açılıyor…")).into_any_element(),
		}

	}
}

fn kind(F: &Probe) -> Option<Kind> {

	if !F.is_file() {
		return None;
	}
	fw_win::docs::kind_of(&F.ext, &F.head)

}

impl Viewer for DocumentViewer {
	fn name(&self) -> &'static str {
		"document"
	}
	fn priority(&self) -> i32 {
		-4
	}
	fn can_handle(&self, F: &Probe) -> bool {
		kind(F).is_some()
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Path = F.path.clone();
		self.view = kind(F).map(|kind| DocView::load(Cx, move || {
			let Doc = fw_win::docs::read(&Path, kind, &|S| crate::i18n::t(S).to_string()).map_err(|E| format!("{E:#}"))?;
			let Source = match Doc {
				Doc::Markdown(Md) => Md,
				Doc::Html(Html) => super::markdown::html_page_as_text(&Html),
			};
			Ok(Markdown::parse(&Source, super::markdown::open_link))
		}));
		Prepared::new((900.0, 760.0), super::file_name(&F.path))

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
