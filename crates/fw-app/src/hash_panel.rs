#![allow(dead_code)]

use crate::t;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::hash::{Cancelled, Hashes};

use crate::theme::{self, Palette};

const ALGOS: [&str; 6] = ["MD5", "SHA-1", "SHA-256", "SHA-384", "SHA-512", "CRC32"];

#[derive(Clone, PartialEq)]
enum Phase {
	Running,
	Done,
	Cancelled,
	Failed(String),
}

enum Ev {
	Progress(u64, u64),
	Done(Result<Hashes, String>, bool),
}

pub struct HashPanel {
	path: PathBuf,
	phase: Phase,
	done: u64,
	total: u64,
	hashes: Option<Hashes>,
	cancel: Arc<AtomicBool>,
	compare: Vec<Entity<InputState>>,
	copied: Option<usize>,
	_subs: Vec<Subscription>,
	_task: Option<Task<()>>,
	_copy_task: Option<Task<()>>,
}

impl Drop for HashPanel {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

impl HashPanel {
	pub fn new(path: PathBuf, Cx: &mut Context<Self>) -> Self {

		let mut This = Self {
			path: PathBuf::new(),
			phase: Phase::Running,
			done: 0,
			total: 0,
			hashes: None,
			cancel: Arc::new(AtomicBool::new(false)),
			compare: Vec::new(),
			copied: None,
			_subs: Vec::new(),
			_task: None,
			_copy_task: None,
		};
		This.set_path(path, Cx);
		This

	}

	pub fn path(&self) -> &Path {
		&self.path
	}

	pub fn set_path(&mut self, path: PathBuf, Cx: &mut Context<Self>) {

		self.cancel.store(true, Ordering::Relaxed);
		let Cancel = Arc::new(AtomicBool::new(false));
		self.cancel = Cancel.clone();
		self.path = path.clone();
		self.phase = Phase::Running;
		self.done = 0;
		self.total = 0;
		self.hashes = None;
		self.copied = None;
		self.compare.clear();
		self._subs.clear();

		let (Tx, mut Rx) = mpsc::unbounded::<Ev>();
		std::thread::Builder::new()
			.name("fw-hash".into())
			.spawn(move || {
				let Last = std::cell::Cell::new(Instant::now() - Duration::from_secs(1));
				let Ptx = Tx.clone();
				let C2 = Cancel.clone();
				let R = fw_win::hash::compute(
					&path,
					&mut |D, T| {
						if Last.get().elapsed() >= Duration::from_millis(80) || D >= T {
							Last.set(Instant::now());
							let _ = Ptx.unbounded_send(Ev::Progress(D, T));
						}
					},
					&move || C2.load(Ordering::Relaxed),
				);
				let (Res, cancelled) = match R {
					Ok(H) => (Ok(H), false),
					Err(E) if E.downcast_ref::<Cancelled>().is_some() => (Err(String::new()), true),
					Err(E) => (Err(format!("{E:#}")), false),
				};
				let _ = Tx.unbounded_send(Ev::Done(Res, cancelled));
			})
			.ok();

		self._task = Some(Cx.spawn(async move |This, Cx| {
			while let Some(First) = Rx.next().await {
				let mut Evs = vec![First];
				while let Ok(E) = Rx.try_recv() {
					Evs.push(E);
				}
				let mut Finished = false;
				let Alive = This
					.update(Cx, |V, Cx| {
						for E in Evs {
							match E {
								Ev::Progress(D, T) => {
									V.done = D;
									V.total = T;
								}
								Ev::Done(R, cancelled) => {
									Finished = true;
									match R {
										Ok(H) => {
											V.done = H.size;
											V.total = H.size;
											V.hashes = Some(H);
											V.phase = Phase::Done;
										}
										Err(_) if cancelled => V.phase = Phase::Cancelled,
										Err(M) => V.phase = Phase::Failed(M),
									}
								}
							}
						}
						Cx.notify();
					})
					.is_ok();
				if Finished || !Alive {
					break;
				}
			}
		}));
		Cx.notify();

	}

	pub fn cancel(&mut self, Cx: &mut Context<Self>) {

		self.cancel.store(true, Ordering::Relaxed);
		Cx.notify();

	}

	fn values(&self) -> Option<[&str; 6]> {
		self.hashes.as_ref().map(|H| [&*H.md5, &*H.sha1, &*H.sha256, &*H.sha384, &*H.sha512, &*H.crc32])
	}

	fn ensure_inputs(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.compare.is_empty() {
			return;
		}
		for _ in 0..ALGOS.len() {
			let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(crate::t!("Karşılaştır: hash yapıştır")));
			self._subs.push(Cx.subscribe_in(&Input, Window, |_, _, Ev: &InputEvent, _, Cx| {
				if matches!(Ev, InputEvent::Change) {
					Cx.notify();
				}
			}));
			self.compare.push(Input);
		}

	}

	fn copy(&mut self, I: usize, Text: String, Cx: &mut Context<Self>) {

		Cx.write_to_clipboard(ClipboardItem::new_string(Text));
		self.copied = Some(I);
		self._copy_task = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(1500)).await;
			let _ = This.update(Cx, |V, Cx| {
				V.copied = None;
				Cx.notify();
			});
		}));
		Cx.notify();

	}
}

fn diff_marks(Computed: &str, Typed: &str) -> Vec<(Option<char>, bool)> {

	let (A, B): (Vec<char>, Vec<char>) = (Computed.chars().collect(), Typed.chars().collect());
	(0..A.len().max(B.len())).map(|I| (B.get(I).copied(), A.get(I) != B.get(I))).collect()

}

fn normalize(S: &str) -> String {

	let T: String = S.chars().filter(|C| !C.is_whitespace()).collect::<String>().to_lowercase();
	T.strip_prefix("0x").map(str::to_string).unwrap_or(T)

}

impl Render for HashPanel {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		self.ensure_inputs(Window, Cx);
		let P = Palette::for_window(Window);
		let Green: Hsla = rgb(0x30D158u32).into();
		let Name = fw_core::history::display_name(&self.path);

		let Frac = if self.total > 0 { (self.done as f32 / self.total as f32).clamp(0., 1.) } else { 0. };
		let Running = self.phase == Phase::Running;

		let Header = v_flex()
			.gap_0p5()
			.child(
				div()
					.text_sm()
					.font_weight(FontWeight::SEMIBOLD)
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.child(Name),
			)
			.child(div().text_xs().text_color(P.text_secondary).child(format::size(self.total)));

		let Status: AnyElement = match &self.phase {
			Phase::Running => v_flex()
				.gap_1()
				.child(
					h_flex()
						.gap_2()
						.items_center()
						.child(
							div()
								.flex_1()
								.h(px(6.))
								.rounded_full()
								.bg(P.hover)
								.overflow_hidden()
								.child(div().h_full().w(relative(Frac)).rounded_full().bg(P.accent)),
						)
						.child(div().w(px(36.)).text_xs().text_color(P.text_secondary).child(crate::i18n::pct(Frac * 100.)))
						.child(
							div()
								.id("hp-cancel")
								.px_2()
								.py_0p5()
								.rounded(theme::RADIUS_SM)
								.text_xs()
								.bg(P.hover)
								.cursor_pointer()
								.hover(|S| S.bg(P.pressed))
								.child(t!("İptal"))
								.on_click(Cx.listener(|This, _, _, Cx| This.cancel(Cx))),
						),
				)
				.child(
					div()
						.text_xs()
						.text_color(P.text_tertiary)
						.child(format!("{} / {}", format::size(self.done), format::size(self.total))),
				)
				.into_any_element(),
			Phase::Cancelled => div()
				.id("hp-retry")
				.text_xs()
				.text_color(P.text_secondary)
				.child(t!("İptal edildi. Yeniden hesaplamak için tıklayın."))
				.cursor_pointer()
				.on_click(Cx.listener(|This, _, _, Cx| {
					let path = This.path.clone();
					This.set_path(path, Cx);
				}))
				.into_any_element(),
			Phase::Failed(M) => h_flex()
				.gap_1()
				.items_start()
				.text_xs()
				.text_color(P.danger)
				.child(Icon::new(L::TriangleAlert).size(px(13.)))
				.child(div().flex_1().min_w_0().child(crate::i18n::td(M)))
				.into_any_element(),
			Phase::Done => div().into_any_element(),
		};

		let Values = self.values();
		let mut Rows = v_flex().gap_2();
		for (I, Algo) in ALGOS.iter().enumerate() {
			let Value = Values.map(|V| V[I].to_string());
			let Typed = normalize(&self.compare[I].read(Cx).value());
			let Verdict: Option<bool> = match (&Value, Typed.is_empty()) {
				(Some(V), false) => Some(*V == Typed),
				_ => None,
			};
			let Copied = self.copied == Some(I);
			let CopyVal = Value.clone();
			Rows = Rows.child(
				v_flex()
					.gap_1()
					.p_2()
					.rounded(theme::RADIUS)
					.bg(P.hover)
					.child(
						h_flex()
							.items_center()
							.gap_1()
							.child(div().flex_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(P.text_secondary).child(*Algo))
							.child(
								div()
									.id(("hp-copy", I))
									.size(px(24.))
									.flex()
									.items_center()
									.justify_center()
									.rounded(theme::RADIUS_SM)
									.when(Value.is_some(), |D| D.cursor_pointer().hover(|S| S.bg(P.pressed)))
									.when(Value.is_none(), |D| D.opacity(0.4))
									.child(if Copied {
										Icon::new(L::Check).size(icon::SM).text_color(Green)
									} else {
										Icon::new(L::Copy).size(icon::SM).text_color(P.text_secondary)
									})
									.on_click(Cx.listener(move |This, _, _, Cx| {
										if let Some(V) = CopyVal.clone() {
											This.copy(I, V, Cx);
										}
									})),
							),
					)
					.child(match &Value {
						Some(V) => div()
							.w_full()
							.text_xs()
							.font_family("Consolas")
							.text_color(P.text)
							.child(V.clone())
							.into_any_element(),
						None => div()
							.text_xs()
							.text_color(P.text_tertiary)
							.child(if Running { t!("Hesaplanıyor…") } else { "—" })
							.into_any_element(),
					})
					.child(
						h_flex()
							.gap_1()
							.items_center()
							.child(div().flex_1().min_w_0().child(crate::text_menu::input(&self.compare[I])))
							.children(Verdict.map(|IsOk| {
								Icon::new(if IsOk { L::CircleCheck } else { L::CircleX })
									.size(icon::LG)
									.text_color(if IsOk { Green } else { P.danger })
							})),
					)
					.when(Verdict == Some(false), |C| {
						let Marks = diff_marks(Value.as_deref().unwrap_or_default(), &Typed);
						C.child(h_flex().flex_wrap().text_xs().font_family("Consolas").children(Marks.into_iter().map(|(Ch, Differs)| {
							let Shown = Ch.map_or_else(|| "·".to_string(), |C| C.to_string());
							div().child(Shown).text_color(match (Ch, Differs) {
								(None, _) => P.text_tertiary,
								(Some(_), true) => P.danger,
								(Some(_), false) => P.text_secondary,
							})
						})))
					}),
			);
		}

		v_flex().w_full().gap_3().p_3().child(Header).child(Status).child(Rows)

	}
}

#[cfg(test)]
mod diff_tests {
	#[test]
	fn the_places_that_differ_are_marked_and_missing_ones_are_empty() {

		let M = super::diff_marks("abcd", "abxd");
		assert_eq!(M, vec![(Some('a'), false), (Some('b'), false), (Some('x'), true), (Some('d'), false)]);
		let Short = super::diff_marks("abcd", "ab");
		assert_eq!(Short, vec![(Some('a'), false), (Some('b'), false), (None, true), (None, true)]);
		let Long = super::diff_marks("ab", "abz");
		assert_eq!(Long, vec![(Some('a'), false), (Some('b'), false), (Some('z'), true)]);

	}
}
