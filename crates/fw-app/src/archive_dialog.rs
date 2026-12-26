use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_archive::Format;

use crate::prompt::{Body, Button, Kind, segmented, text_box};
use crate::select_box::{Choice, select_box_fill};
use crate::settings::{ArchiveChoices, Settings};
use crate::t;
use crate::theme::{self, Palette};

fn split_sizes() -> [(&'static str, u64); 5] {
	[(t!("25 MB (e-posta)"), 25 << 20), ("100 MB", 100 << 20), ("700 MB (CD)", 700 << 20), ("1 GB", 1 << 30), ("4 GB (FAT32)", (4 << 30) - (1 << 20))]
}
const OWN: usize = 5;
const PART_FIRST: usize = 1;
const DICT_SIZES: [(&str, u64); 4] = [("1 MB", 1 << 20), ("16 MB", 16 << 20), ("64 MB", 64 << 20), ("256 MB", 256 << 20)];
const LEVELS: [u32; 4] = [0, 1, 5, 9];
const LEVEL_FIRST: usize = 2;

pub(crate) fn show(Items: Vec<PathBuf>, Dir: PathBuf, Stem: String, Window: &mut Window, Cx: &mut App) {

	let Message = format!("{} — {}: {}", crate::i18n::items(Items.len()), t!("Kayıt yeri"), fw_core::history::display_name(&Dir));
	let Form: Rc<RefCell<Option<WeakEntity<Form>>>> = Rc::default();
	let Made = Form.clone();
	let body: crate::prompt::MakeBody = Box::new(move |Submit, Window, Cx| {
		let View = Cx.new(|Cx| Form::new(Stem, Submit, Window, Cx));
		*Made.borrow_mut() = Some(View.downgrade());
		let (Keys, Enter) = (View.clone(), View.clone());
		Body {
			view: View.into(),
			has_keys: Rc::new(move |Window: &Window, Cx: &App| Keys.read(Cx).has_keys(Window, Cx)),
			enter: Rc::new(move |First: bool, Window: &mut Window, Cx: &mut App| Enter.update(Cx, |F, Cx| F.enter(First, Window, Cx))),
		}
	});
	let Create = Button::new(t!("Oluştur"), Kind::Primary, move |_, _, Cx| {
		let Some(View) = Form.borrow().as_ref().and_then(WeakEntity::upgrade) else { return Ok(()) };
		let Some((plan, Keep)) = View.update(Cx, |F, Cx| {
			let plan = F.plan(Cx)?;
			let Keep = remembered(Cx.global::<Settings>().archive_choices.clone(), &plan, F.part, &F.own.read(Cx).value());
			Some((plan, Keep))
		}) else {
			return Err(String::new());
		};
		if Keep != Cx.global::<Settings>().archive_choices {
			crate::settings::update(Cx, move |S| S.archive_choices = Keep);
		}
		plan.start(Items.clone(), &Dir, Cx);
		Ok(())
	});
	crate::prompt::show_form(t!("Arşiv oluştur"), Some(Message), body, vec![Create, Button::cancel()], Window, Cx);

}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
	Name,
	Password,
	Repeat,
	Size,
}

struct Answers<'a> {
	name: &'a str,
	format: Option<Format>,
	level: usize,
	protect: bool,
	password: &'a str,
	repeat: &'a str,
	split: bool,
	part: usize,
	own: &'a str,
	dict: usize,
}

#[derive(Debug, PartialEq)]
struct Plan {
	name: String,
	format: Option<Format>,
	level: u32,
	password: Option<String>,
	volume: Option<u64>,
	dict: Option<u64>,
}

impl Plan {
	fn start(self, Items: Vec<PathBuf>, Dir: &Path, Cx: &mut App) {
		match self.format {
			None => crate::status_center::compress_rar(Cx, Items, Dir.join(format!("{}.rar", self.name)), self.level, self.password),
			Some(F) => {
				let Dest = Dir.join(format!("{}.{}", self.name, F.extension()));
				let Opts = fw_archive::CompressOptions { password: self.password, dict_size: self.dict, volume_size: self.volume };
				crate::status_center::compress_opts(Cx, Items, Dest, F, self.level, Opts)
			}
		}
	}
}

fn protects(F: Option<Format>) -> bool {
	F.is_none_or(Format::encrypts)
}

fn splits(F: Option<Format>) -> bool {
	F.is_some()
}

fn compresses(F: Option<Format>) -> bool {
	F != Some(Format::Tar)
}

fn extension(F: Option<Format>) -> &'static str {
	F.map_or("rar", Format::extension)
}

fn strip_extension<'a>(Name: &'a str, Ext: &str) -> &'a str {

	let Cut = Name.len().saturating_sub(Ext.len() + 1);
	match Name.get(Cut..) {
		Some(End) if Cut > 0 && End.starts_with('.') && End[1..].eq_ignore_ascii_case(Ext) => Name[..Cut].trim_end(),
		_ => Name,
	}

}

fn check(A: &Answers) -> Result<Plan, (Field, &'static str)> {

	let Name = strip_extension(A.name.trim(), extension(A.format));
	if Name.is_empty() {
		return Err((Field::Name, t!("Bir ad girin")));
	}
	if Name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
		return Err((Field::Name, t!("Ad şu karakterleri içeremez: \\ / : * ? \" < > |")));
	}
	let Password = if A.protect && protects(A.format) {
		if A.password.is_empty() {
			return Err((Field::Password, t!("Parola boş olamaz")));
		}
		if A.repeat != A.password {
			return Err((Field::Repeat, if A.repeat.is_empty() { t!("Parolayı tekrar girin") } else { t!("Parolalar eşleşmiyor") }));
		}
		Some(A.password.to_string())
	} else {
		None
	};
	let Volume = match split_sizes().get(A.part) {
		_ if !(A.split && splits(A.format)) => None,
		Some(&(_, Size)) => Some(Size),
		None => Some(part_size(A.own).ok_or((Field::Size, t!("Bir boyut girin: en az 64 KB, örneğin 250 MB ya da 1,5 GB")))?),
	};
	let Level = if compresses(A.format) { LEVELS[A.level.min(LEVELS.len() - 1)] } else { 0 };
	let Dict = A.dict.checked_sub(1).and_then(|I| DICT_SIZES.get(I)).map(|D| D.1).filter(|_| A.format == Some(Format::SevenZ));
	Ok(Plan { name: Name.to_string(), format: A.format, level: Level, password: Password, volume: Volume, dict: Dict })

}

fn start(Last: &ArchiveChoices, Formats: &[(&str, Option<Format>)]) -> (usize, usize, usize, String) {

	let Format = Formats.iter().position(|(_, F)| extension(*F) == Last.format).unwrap_or(0);
	let Level = LEVELS.iter().position(|L| Some(*L) == Last.level).unwrap_or(LEVEL_FIRST);
	let (Part, Own) = match split_sizes().iter().position(|S| S.1 == Last.part) {
		_ if !Last.own.is_empty() && part_size(&Last.own) == Some(Last.part) => (OWN, Last.own.clone()),
		Some(I) => (I, String::new()),
		None => (PART_FIRST, String::new()),
	};
	(Format, Level, Part, Own)

}

fn remembered(mut Last: ArchiveChoices, plan: &Plan, Part: usize, Own: &str) -> ArchiveChoices {

	Last.format = extension(plan.format).to_string();
	if compresses(plan.format) {
		Last.level = Some(plan.level);
	}
	if let Some(Size) = plan.volume {
		Last.part = Size;
		Last.own = if Part == OWN { Own.trim().to_string() } else { String::new() };
	}
	Last

}

fn part_size(Text: &str) -> Option<u64> {

	let Text = Text.trim();
	let End = Text.find(|C: char| !(C.is_ascii_digit() || C == '.' || C == ',')).unwrap_or(Text.len());
	let (Number, Unit) = Text.split_at(End);
	if let Some((_, Decimals)) = Number.split_once(['.', ',']) {
		if Decimals.len() > 2 || Decimals.contains(['.', ',']) {
			return None;
		}
	}
	let Number: f64 = Number.replace(',', ".").parse().ok()?;
	let Shift = match Unit.trim().to_ascii_lowercase().as_str() {
		"k" | "kb" | "kib" => 10,
		"" | "m" | "mb" | "mib" => 20,
		"g" | "gb" | "gib" => 30,
		_ => return None,
	};
	let Bytes = (Number * (1u64 << Shift) as f64).round();
	(Bytes >= (64u64 << 10) as f64 && Bytes < (1u64 << 50) as f64).then_some(Bytes as u64)

}

fn format_hint(F: Option<Format>) -> &'static str {
	match F {
		Some(Format::Zip) => t!("Her bilgisayarda ek bir program olmadan açılır."),
		Some(Format::SevenZ) => t!("Çoğu zaman ZIP'ten küçüktür; açmak için 7-Zip gerekebilir."),
		Some(Format::TarZst) => t!("Hızlı ve küçük; Linux'ta yaygındır."),
		Some(Format::TarGz) => t!("Linux ve macOS'ta yaygındır."),
		Some(Format::Tar) => t!("Sıkıştırmaz: dosyaları olduğu gibi tek bir dosyada toplar."),
		None => t!("WinRAR'ın biçimi; WinRAR ile yapılır."),
	}
}

#[derive(Clone, Copy, PartialEq)]
enum Tick {
	Protect,
	Split,
}

enum Stop {
	Text(Entity<InputState>),
	Tick(Tick),
}

struct Form {
	name: Entity<InputState>,
	password: Entity<InputState>,
	repeat: Entity<InputState>,
	own: Entity<InputState>,
	protect_key: FocusHandle,
	split_key: FocusHandle,
	keyed: Option<Tick>,
	formats: Vec<(&'static str, Option<Format>)>,
	format: usize,
	level: usize,
	protect: bool,
	split: bool,
	part: usize,
	dict: usize,
	more: bool,
	error: Option<(Field, &'static str)>,
	submit: Rc<dyn Fn(&mut Window, &mut App)>,
	_subs: Vec<Subscription>,
}

impl Form {
	fn new(Stem: String, Submit: Rc<dyn Fn(&mut Window, &mut App)>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Name = Cx.new(|Cx| {
			let mut S = InputState::new(Window, Cx).placeholder(t!("Arşiv adı"));
			S.set_value(Stem, Window, Cx);
			S.select_all(Window, Cx);
			S
		});
		let Password = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Parola")).masked(true));
		let Repeat = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Parolayı doğrula")).masked(true));
		let Own = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("ör. 250 MB")));
		let Subs = [&Name, &Password, &Repeat, &Own]
			.into_iter()
			.map(|I| {
				Cx.subscribe_in(I, Window, |This: &mut Form, _, Ev: &InputEvent, Window, Cx| match Ev {
					InputEvent::PressEnter { .. } => (This.submit.clone())(Window, Cx),
					InputEvent::Change => {
						if This.error.take().is_some() {
							Cx.notify();
						}
					}
					_ => {}
				})
			})
			.collect();
		let mut Formats = vec![
			("ZIP", Some(Format::Zip)),
			("7z", Some(Format::SevenZ)),
			("tar.zst", Some(Format::TarZst)),
			("tar.gz", Some(Format::TarGz)),
			("tar", Some(Format::Tar)),
		];
		if crate::archive_view::winrar().is_some() {
			Formats.push(("RAR", None));
		}
		let (Format, Level, Part, OwnText) = start(&Cx.global::<Settings>().archive_choices, &Formats);
		if !OwnText.is_empty() {
			Own.update(Cx, |S, Cx| S.set_value(OwnText, Window, Cx));
		}
		Self {
			name: Name,
			password: Password,
			repeat: Repeat,
			own: Own,
			protect_key: Cx.focus_handle(),
			split_key: Cx.focus_handle(),
			keyed: None,
			formats: Formats,
			format: Format,
			level: Level,
			protect: false,
			split: false,
			part: Part,
			dict: 0,
			more: false,
			error: None,
			submit: Submit,
			_subs: Subs,
		}

	}

	fn format(&self) -> Option<Format> {
		self.formats.get(self.format).and_then(|F| F.1)
	}

	fn plan(&mut self, Cx: &mut Context<Self>) -> Option<Plan> {

		let (Name, Password, Repeat, Own) = (self.name.read(Cx).value(), self.password.read(Cx).value(), self.repeat.read(Cx).value(), self.own.read(Cx).value());
		let Answers = Answers {
			name: &Name,
			format: self.format(),
			level: self.level,
			protect: self.protect,
			password: &Password,
			repeat: &Repeat,
			split: self.split,
			part: self.part,
			own: &Own,
			dict: self.dict,
		};
		match check(&Answers) {
			Ok(plan) => Some(plan),
			Err(E) => {
				self.error = Some(E);
				Cx.notify();
				None
			}
		}

	}

	fn tick_key(&self, Tick: Tick) -> &FocusHandle {
		match Tick {
			Tick::Protect => &self.protect_key,
			Tick::Split => &self.split_key,
		}
	}

	fn stops(&self) -> Vec<Stop> {

		let F = self.format();
		let mut V = vec![Stop::Text(self.name.clone())];
		if protects(F) {
			V.push(Stop::Tick(Tick::Protect));
			if self.protect {
				V.extend([Stop::Text(self.password.clone()), Stop::Text(self.repeat.clone())]);
			}
		}
		if splits(F) {
			V.push(Stop::Tick(Tick::Split));
			if self.split && self.part == OWN {
				V.push(Stop::Text(self.own.clone()));
			}
		}
		V

	}

	fn holds(&self, Stop: &Stop, Window: &Window, Cx: &App) -> bool {
		match Stop {
			Stop::Text(I) => I.read(Cx).focus_handle(Cx).is_focused(Window),
			Stop::Tick(T) => self.tick_key(*T).is_focused(Window),
		}
	}

	fn go(&mut self, Stop: &Stop, Window: &mut Window, Cx: &mut Context<Self>) {

		match Stop {
			Stop::Text(I) => {
				self.keyed = None;
				I.update(Cx, |S, Cx| S.focus(Window, Cx));
			}
			Stop::Tick(T) => {
				self.keyed = Some(*T);
				Window.focus(self.tick_key(*T), Cx);
			}
		}
		Cx.notify();

	}

	fn has_keys(&self, Window: &Window, Cx: &App) -> bool {
		[&self.name, &self.password, &self.repeat, &self.own].iter().any(|I| I.read(Cx).focus_handle(Cx).is_focused(Window))
			|| self.protect_key.is_focused(Window)
			|| self.split_key.is_focused(Window)
	}

	fn enter(&mut self, First: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Stops = self.stops();
		if let Some(S) = if First { Stops.first() } else { Stops.last() } {
			self.go(S, Window, Cx);
		}

	}

	fn tab(&mut self, Step: isize, Window: &mut Window, Cx: &mut Context<Self>) {

		let Stops = self.stops();
		let At = Stops.iter().position(|S| self.holds(S, Window, Cx));
		match At.and_then(|I| I.checked_add_signed(Step)).filter(|&N| N < Stops.len()) {
			Some(N) => self.go(&Stops[N], Window, Cx),
			None => Cx.propagate(),
		}

	}

	fn toggle(&mut self, Tick: Tick, Window: &mut Window, Cx: &mut Context<Self>) {

		self.error = None;
		let (On, field) = match Tick {
			Tick::Protect => {
				self.protect = !self.protect;
				(self.protect, Some(self.password.clone()))
			}
			Tick::Split => {
				self.split = !self.split;
				(self.split, (self.part == OWN).then(|| self.own.clone()))
			}
		};
		match (On, field) {
			(true, Some(I)) => {
				self.keyed = None;
				I.update(Cx, |S, Cx| S.focus(Window, Cx));
			}
			_ => Window.focus(self.tick_key(Tick), Cx),
		}
		Cx.notify();

	}

	fn tick_row(&self, Tick: Tick, Label: &'static str, On: bool, Usable: bool, P: &Palette, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let Key = self.tick_key(Tick).clone();
		let Ringed = Usable && self.keyed == Some(Tick) && Key.is_focused(Window);
		let Shown = On && Usable;
		let Mark = div()
			.size(px(16.))
			.flex_shrink_0()
			.rounded(px(4.))
			.border_1()
			.border_color(if Shown { P.accent } else { P.text_tertiary })
			.when(Shown, |D| D.bg(P.accent).flex().items_center().justify_center().child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text)));
		let Row = h_flex()
			.id(match Tick {
				Tick::Protect => "arc-protect",
				Tick::Split => "arc-split",
			})
			.flex_shrink_0()
			.h(px(28.))
			.px_1()
			.gap_2()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.border_1()
			.border_color(if Ringed { P.text } else { hsla(0., 0., 0., 0.) })
			.child(Mark)
			.child(div().text_sm().whitespace_nowrap().child(Label));
		if !Usable {
			return Row.opacity(0.45).into_any_element();
		}
		Row.track_focus(&Key)
			.cursor_pointer()
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, Window, Cx| match Ev {
				ClickEvent::Keyboard(KeyboardClickEvent { button: KeyboardButton::Enter, .. }) => (This.submit.clone())(Window, Cx),
				_ => {
					if !Ev.is_keyboard() {
						This.keyed = None;
					}
					This.toggle(Tick, Window, Cx);
				}
			}))
			.into_any_element()

	}
}

impl Render for Form {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let F = self.format();
		let Ext = extension(F);
		let Me = Cx.entity().downgrade();
		let Wrong = |field: Field| self.error.filter(|(W, _)| *W == field).map(|(_, E)| E);
		let Border = |I: &Entity<InputState>, field: Field, Cx: &App| {
			if Wrong(field).is_some() {
				P.danger
			} else if I.read(Cx).focus_handle(Cx).is_focused(Window) {
				P.accent
			} else {
				P.border
			}
		};
		let Label = |Text: &'static str| div().text_xs().text_color(P.text_secondary).child(Text);
		let Note = |Text: SharedString| div().text_xs().text_color(P.text_secondary).child(Text);
		let Fault = |Text: &'static str| div().text_xs().text_color(P.danger).child(Text);
		let Off = |Text: &'static str| div().pl(px(28.)).text_xs().text_color(P.text_secondary).child(Text);

		let Suffix = div().flex_shrink_0().pl_1().text_sm().text_color(P.text_tertiary).child(format!(".{Ext}")).into_any_element();
		let Name = v_flex()
			.gap_1()
			.child(Label(t!("Arşiv adı")))
			.child(text_box(&self.name, false, Some(Suffix), Border(&self.name, Field::Name, Cx), &P))
			.children(Wrong(Field::Name).map(Fault));

		let Names: Vec<SharedString> = self.formats.iter().map(|(N, _)| SharedString::from(*N)).collect();
		let Pick = Cx.listener(|This, I: &usize, Window, Cx| {
			This.format = *I;
			This.error = None;
			if This.has_keys(Window, Cx) && !This.stops().iter().any(|S| This.holds(S, Window, Cx)) {
				This.keyed = None;
				This.name.update(Cx, |S, Cx| S.focus(Window, Cx));
			}
			Cx.notify();
		});
		let Format = v_flex()
			.gap_1()
			.child(Label(t!("Biçim")))
			.child(segmented("arc-format", &Names, self.format, &P, move |I, Window, Cx| Pick(&I, Window, Cx)))
			.child(Note(format_hint(F).into()));

		let Levels: Vec<SharedString> = [t!("Yok"), t!("Hızlı"), t!("Normal"), t!("En yüksek")].into_iter().map(SharedString::from).collect();
		let SetLevel = Cx.listener(|This, I: &usize, _, Cx| {
			This.level = *I;
			Cx.notify();
		});
		let Seven = F == Some(Format::SevenZ);
		let More = (Seven && !self.more).then(|| {
			div()
				.id("arc-more")
				.text_xs()
				.text_color(P.accent)
				.cursor_pointer()
				.hover(|S| S.underline())
				.child(t!("Diğer seçenekleri göster"))
				.on_click(Cx.listener(|This, _, _, Cx| {
					This.more = true;
					Cx.notify();
				}))
		});
		let Level = v_flex()
			.gap_1()
			.child(h_flex().justify_between().items_center().child(Label(t!("Sıkıştırma düzeyi"))).children(More))
			.child(segmented("arc-level", &Levels, self.level, &P, move |I, Window, Cx| SetLevel(&I, Window, Cx)));

		let DictNames: Vec<&'static str> = std::iter::once(t!("Otomatik")).chain(DICT_SIZES.iter().map(|D| D.0)).collect();
		let (DictNow, DictMe) = (self.dict, Me.clone());
		let DictList = DictNames.clone();
		let Dict = h_flex()
			.gap_3()
			.items_center()
			.justify_between()
			.child(div().text_sm().child(t!("Sözlük boyutu (7z)")))
			.child(div().w(px(150.)).flex_shrink_0().child(select_box_fill("arc-dict", &P, DictNames[self.dict.min(DictNames.len() - 1)], 30., move |_| {
				DictList
					.iter()
					.enumerate()
					.map(|(I, N)| {
						let Me = DictMe.clone();
						Choice::new(*N, I == DictNow, move |_, Cx| {
							let _ = Me.update(Cx, |F, Cx| {
								F.dict = I;
								Cx.notify();
							});
						})
					})
					.collect()
			})));

		let CanProtect = protects(F);
		let ProtectOn = CanProtect && self.protect;
		let Hidden = if F == Some(Format::Zip) { t!("ZIP dosya adlarını gizlemez; 7z gizler.") } else { t!("Dosya adları da gizlenir.") };
		let ProtectNote = format!("{} {Hidden}", t!("Parolayı unutursanız arşiv açılamaz."));
		let NoPassword = if self.formats.iter().any(|(_, F)| F.is_none()) {
			t!("tar biçimleri parola desteklemez; ZIP, 7z ya da RAR seçin")
		} else {
			t!("tar biçimleri parola desteklemez; ZIP ya da 7z seçin")
		};
		let Protect = v_flex()
			.gap_2()
			.child(
				v_flex()
					.child(h_flex().child(self.tick_row(Tick::Protect, t!("Parola ile koru"), self.protect, CanProtect, &P, Window, Cx)))
					.when(!CanProtect, |D| D.child(Off(NoPassword))),
			)
			.when(ProtectOn, |D| {
				D.child(
					h_flex()
						.gap_2()
						.child(div().flex_1().min_w_0().child(text_box(&self.password, true, None, Border(&self.password, Field::Password, Cx), &P)))
						.child(div().flex_1().min_w_0().child(text_box(&self.repeat, true, None, Border(&self.repeat, Field::Repeat, Cx), &P))),
				)
				.child(match Wrong(Field::Password).or(Wrong(Field::Repeat)) {
					Some(E) => Fault(E),
					None => Note(ProtectNote.into()),
				})
			});

		let CanSplit = splits(F);
		let SplitOn = CanSplit && self.split;
		let Sizes = split_sizes();
		let PartNames: Vec<&'static str> = Sizes.iter().map(|S| S.0).chain(std::iter::once(t!("Özel boyut…"))).collect();
		let (PartNow, PartMe) = (self.part, Me);
		let PartList = PartNames.clone();
		let Parts = select_box_fill("arc-part", &P, PartNames[self.part.min(OWN)], 34., move |_| {
			PartList
				.iter()
				.enumerate()
				.map(|(I, N)| {
					let Me = PartMe.clone();
					Choice::new(*N, I == PartNow, move |Window, Cx| {
						let _ = Me.update(Cx, |F, Cx| {
							F.part = I;
							F.error = None;
							if I == OWN {
								F.own.update(Cx, |S, Cx| S.focus(Window, Cx));
							}
							Cx.notify();
						});
					})
				})
				.collect()
		});
		let Typed = self.name.read(Cx).value();
		let Stem = strip_extension(Typed.trim(), Ext);
		let Split = v_flex()
			.gap_2()
			.child(
				v_flex()
					.child(h_flex().child(self.tick_row(Tick::Split, t!("Parçalara böl"), self.split, CanSplit, &P, Window, Cx)))
					.when(!CanSplit, |D| D.child(Off(t!("RAR parçalara bölünemiyor; ZIP, 7z, tar.zst, tar.gz ya da tar seçin")))),
			)
			.when(SplitOn, |D| {
				D.child(
					h_flex()
						.gap_2()
						.child(div().flex_1().min_w_0().child(Parts))
						.child(div().flex_1().min_w_0().when(self.part == OWN, |D| D.child(text_box(&self.own, false, None, Border(&self.own, Field::Size, Cx), &P)))),
				)
				.child(match Wrong(Field::Size) {
					Some(E) => Fault(E),
					None => Note(format!("{}: {Stem}.{Ext}.001, .002, …", t!("Parçalar")).into()),
				})
			});

		v_flex()
			.id("archive-form")
			.gap_4()
			.on_action(Cx.listener(|This, _: &crate::actions::DialogNext, Window, Cx| This.tab(1, Window, Cx)))
			.on_action(Cx.listener(|This, _: &crate::actions::DialogPrev, Window, Cx| This.tab(-1, Window, Cx)))
			.child(Name)
			.child(Format)
			.when(compresses(F), |D| D.child(Level))
			.when(Seven && self.more, |D| D.child(Dict))
			.child(v_flex().gap_2().child(Protect).child(Split))

	}
}

#[cfg(test)]
mod tests {
	use super::{Answers, Field, LEVEL_FIRST, LEVELS, OWN, PART_FIRST, Plan, check, part_size, remembered, split_sizes, start};
	use crate::settings::ArchiveChoices;
	use fw_archive::Format;

	fn answers() -> Answers<'static> {
		Answers { name: "Photos", format: Some(Format::Zip), level: LEVEL_FIRST, protect: false, password: "", repeat: "", split: false, part: PART_FIRST, own: "", dict: 0 }
	}

	#[test]
	fn the_list_of_sizes_ends_where_ones_own_begins() {

		assert_eq!(split_sizes().len(), OWN);
		assert!(PART_FIRST < OWN && LEVEL_FIRST < LEVELS.len());

	}

	#[test]
	fn a_plain_zip_is_named_as_typed() {

		let P = check(&answers()).unwrap();
		assert_eq!(P, Plan { name: "Photos".into(), format: Some(Format::Zip), level: 5, password: None, volume: None, dict: None });

	}

	#[test]
	fn a_name_is_needed_and_its_extension_is_not_doubled() {

		assert_eq!(check(&Answers { name: "  ", ..answers() }).unwrap_err().0, Field::Name);
		assert_eq!(check(&Answers { name: "a/b", ..answers() }).unwrap_err().0, Field::Name);
		assert_eq!(check(&Answers { name: ".zip", ..answers() }).unwrap().name, ".zip", "only an extension is a name");
		assert_eq!(check(&Answers { name: "Photos.ZIP ", ..answers() }).unwrap().name, "Photos");
		assert_eq!(check(&Answers { name: "Photos.zip", format: Some(Format::SevenZ), ..answers() }).unwrap().name, "Photos.zip");
		assert_eq!(check(&Answers { name: "Logs.tar.zst", format: Some(Format::TarZst), ..answers() }).unwrap().name, "Logs");
		assert_eq!(check(&Answers { name: "Şirket.rar", format: None, ..answers() }).unwrap().name, "Şirket");

	}

	#[test]
	fn a_password_is_typed_twice_alike() {

		let With = |Password: &'static str, Repeat: &'static str| check(&Answers { protect: true, password: Password, repeat: Repeat, ..answers() });
		assert_eq!(With("", "").unwrap_err().0, Field::Password);
		assert_eq!(With("gizli", "").unwrap_err().0, Field::Repeat);
		assert_eq!(With("gizli", "gizlı").unwrap_err().0, Field::Repeat);
		assert_eq!(With("gizli", "gizli").unwrap().password.as_deref(), Some("gizli"));
		assert_eq!(check(&Answers { protect: true, password: "x", repeat: "x", format: None, ..answers() }).unwrap().password.as_deref(), Some("x"), "RAR");

	}

	#[test]
	fn what_a_format_cannot_do_is_left_out() {

		let Tar = Answers { format: Some(Format::Tar), protect: true, password: "", repeat: "", split: true, part: 0, dict: 2, ..answers() };
		let P = check(&Tar).unwrap();
		assert_eq!((P.password, P.volume, P.level, P.dict), (None, Some(25 << 20), 0, None), "no password and no compression for tar");
		let Rar = Answers { format: None, split: true, part: OWN, own: "nonsense", ..answers() };
		assert_eq!(check(&Rar).unwrap().volume, None, "RAR is not split here, so its size is not looked at");
		assert_eq!(check(&Answers { format: Some(Format::Zip), dict: 2, ..answers() }).unwrap().dict, None);
		assert_eq!(check(&Answers { format: Some(Format::SevenZ), dict: 2, ..answers() }).unwrap().dict, Some(16 << 20));

	}

	#[test]
	fn parts_are_of_a_listed_size_or_of_ones_own() {

		let Split = |Part: usize, Own: &'static str| check(&Answers { split: true, part: Part, own: Own, ..answers() });
		assert_eq!(Split(4, "").unwrap().volume, Some((4 << 30) - (1 << 20)));
		assert_eq!(Split(OWN, "250 MB").unwrap().volume, Some(250 << 20));
		assert_eq!(Split(OWN, "").unwrap_err().0, Field::Size);
		assert_eq!(Split(OWN, "32 KB").unwrap_err().0, Field::Size);
		assert_eq!(check(&Answers { split: false, part: OWN, own: "", ..answers() }).unwrap().volume, None);

	}

	#[test]
	fn a_part_size_is_a_number_and_a_unit() {

		assert_eq!(part_size("250 MB"), Some(250 << 20));
		assert_eq!(part_size("250mb"), Some(250 << 20));
		assert_eq!(part_size(" 650 "), Some(650 << 20), "no unit: MB");
		assert_eq!(part_size("2 GB"), Some(2 << 30));
		assert_eq!(part_size("1,5 GB"), Some(3 << 29), "a Turkish comma");
		assert_eq!(part_size("1.5G"), Some(3 << 29));
		assert_eq!(part_size("512 KB"), Some(512 << 10));
		assert_eq!(part_size("100 MiB"), Some(100 << 20));
		assert_eq!(part_size("1.44 MB"), Some((1.44 * 1048576.0_f64).round() as u64), "a floppy");

	}

	#[test]
	fn what_is_not_a_part_size_is_refused() {
		for Bad in ["", "MB", "abc", "-5 MB", "5 TB", "5 MB x", "1,000 MB", "1.000.000", "1,5.5 GB", "32 KB", "0"] {
			assert_eq!(part_size(Bad), None, "{Bad:?}");
		}
	}

	#[test]
	fn the_next_dialog_starts_where_the_last_archive_was_made() {

		let Formats = [("ZIP", Some(Format::Zip)), ("7z", Some(Format::SevenZ)), ("tar", Some(Format::Tar))];
		assert_eq!(start(&ArchiveChoices::default(), &Formats), (0, LEVEL_FIRST, PART_FIRST, String::new()), "never made one");
		let Last = ArchiveChoices { format: "7z".into(), level: Some(9), part: 700 << 20, own: String::new() };
		assert_eq!(start(&Last, &Formats), (1, 3, 2, String::new()));
		let Own = ArchiveChoices { part: 250 << 20, own: "250 MB".into(), ..Last.clone() };
		assert_eq!(start(&Own, &Formats), (1, 3, OWN, "250 MB".into()), "a size of one's own, as it was typed");
		let Rar = ArchiveChoices { format: "rar".into(), level: Some(4), part: 12345, own: "12 KB".into() };
		assert_eq!(start(&Rar, &Formats), (0, LEVEL_FIRST, PART_FIRST, String::new()), "RAR with WinRAR gone, and what is not offered");

	}

	#[test]
	fn what_is_kept_is_what_the_archive_had() {

		let plan = |Format, Level, Volume| Plan { name: "a".into(), format: Format, level: Level, password: Some("x".into()), volume: Volume, dict: None };
		let Before = ArchiveChoices { format: "zip".into(), level: Some(5), part: 25 << 20, own: String::new() };
		let Tar = remembered(Before.clone(), &plan(Some(Format::Tar), 0, None), PART_FIRST, "");
		assert_eq!(Tar, ArchiveChoices { format: "tar".into(), ..Before.clone() }, "no level and in one piece: those stay");
		let Own = remembered(Before.clone(), &plan(Some(Format::SevenZ), 9, Some(300 << 10)), OWN, " 300 KB ");
		assert_eq!(Own, ArchiveChoices { format: "7z".into(), level: Some(9), part: 300 << 10, own: "300 KB".into() });
		let Listed = remembered(Own, &plan(None, 1, Some(700 << 20)), 2, "300 KB");
		assert_eq!(Listed, ArchiveChoices { format: "rar".into(), level: Some(1), part: 700 << 20, own: String::new() });

	}
}
