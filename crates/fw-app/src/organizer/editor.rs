use std::path::PathBuf;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::organize::rule::parse_ext_list;
use fw_core::organize::summary::{SizeUnit, show_path};
use fw_core::organize::{Action, Cmp, Condition, Dest, FileFact, FileKind, Join, NameOp, ProtectedPaths, Rule, RuleProblem, TEMPLATE_VARS, TimeField};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::select_box::{Choice, select_box_fill, select_box_h};
use crate::t;
use crate::theme::{self, Palette};

const FIELD_COL: f32 = 170.0;
const UNIT_COL: f32 = 96.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
	Name,
	Extension,
	Kind,
	Size,
	Modified,
	Created,
}

impl Field {
	const ALL: [Field; 6] = [Field::Name, Field::Extension, Field::Kind, Field::Size, Field::Modified, Field::Created];

	fn label(self) -> &'static str {
		match self {
			Field::Name => t!("Ad"),
			Field::Extension => t!("Uzantı"),
			Field::Kind => t!("Tür"),
			Field::Size => t!("Boyut"),
			Field::Modified => t!("Değiştirme tarihi"),
			Field::Created => t!("Oluşturma tarihi"),
		}
	}
}

fn value_hint(field: Field) -> &'static str {
	match field {
		Field::Name => t!("Aranacak metin"),
		Field::Extension => t!("jpg, png"),
		Field::Size => "5",
		Field::Modified | Field::Created => "30",
		Field::Kind => "",
	}
}

fn name_op_label(Op: NameOp) -> &'static str {
	match Op {
		NameOp::Contains => t!("şunu içerir"),
		NameOp::StartsWith => t!("şununla başlar"),
		NameOp::EndsWith => t!("şununla biter"),
		NameOp::Wildcard => t!("şu desene uyar (* ve ?)"),
	}
}

fn cmp_label(field: Field, Cmp: Cmp) -> &'static str {
	match (field, Cmp) {
		(Field::Size, Cmp::Greater) => t!("şundan büyük"),
		(Field::Size, Cmp::Less) => t!("şundan küçük"),
		(_, Cmp::Greater) => t!("daha eski"),
		(_, Cmp::Less) => t!("daha yeni"),
	}
}

fn kind_label(K: FileKind) -> String {
	fw_core::organize::summary::kind_word(K, &super::tr)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActKind {
	MoveTo,
	MoveToTemplate,
	Rename,
	Recycle,
}

impl ActKind {
	const ALL: [ActKind; 4] = [ActKind::MoveTo, ActKind::MoveToTemplate, ActKind::Rename, ActKind::Recycle];

	fn label(self) -> &'static str {
		match self {
			ActKind::MoveTo => t!("Klasöre taşı"),
			ActKind::MoveToTemplate => t!("Şablonla oluşturulan klasöre taşı"),
			ActKind::Rename => t!("Şablonla yeniden adlandır"),
			ActKind::Recycle => t!("Geri Dönüşüm Kutusu'na gönder"),
		}
	}

	fn placeholder(self) -> &'static str {
		match self {
			ActKind::MoveTo => t!("Hedef klasör, örneğin D:\\Resimler"),
			ActKind::MoveToTemplate => t!("Klasör şablonu, örneğin D:\\Resimler\\{year}\\{month}"),
			ActKind::Rename => t!("Yeni ad şablonu, örneğin {year}-{month}-{day} {name}.{ext}"),
			ActKind::Recycle => "",
		}
	}
}

struct CondRow {
	field: Field,
	name_op: NameOp,
	cmp: Cmp,
	text: Entity<InputState>,
	kinds: Vec<FileKind>,
	unit: SizeUnit,
}

pub struct EditorView {
	id: u32,
	enabled: bool,
	name: Entity<InputState>,
	folder: Option<PathBuf>,
	subfolders: bool,
	join: Join,
	conds: Vec<CondRow>,
	action: ActKind,
	dest: Entity<InputState>,
	auto: bool,
	error: Option<String>,
	samples: Vec<FileFact>,
	pending_dest: Option<String>,
	protected: ProtectedPaths,
	focus: FocusHandle,
	_subs: Vec<Subscription>,
	_tasks: Vec<Task<()>>,
}

fn new_input(Window: &mut Window, Cx: &mut Context<EditorView>, Placeholder: &str, Value: &str) -> Entity<InputState> {

	let (Ph, V) = (Placeholder.to_string(), Value.to_string());
	Cx.new(|Cx| InputState::new(Window, Cx).placeholder(Ph).default_value(V))

}

fn parse_number(S: &str) -> Option<f64> {

	let n: f64 = S.trim().replace(',', ".").parse().ok()?;
	(n.is_finite() && n >= 0.0).then_some(n)

}

pub fn problem_text(P: &RuleProblem) -> String {

	let Base = crate::i18n::td(P.text());
	match P {
		RuleProblem::UnknownVariable(V) => format!("{Base}: {{{V}}}"),
		RuleProblem::EmptyCondition(I) => format!("{}. {}", I + 1, t!("koşul boş: değerini yazın ya da koşulu kaldırın")),
		_ => Base,
	}

}

impl EditorView {
	pub fn new(rule: Option<Rule>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let rule = rule.unwrap_or_else(|| super::blank_rule(PathBuf::new()));
		let Name = new_input(Window, Cx, t!("Kuralın adı"), &rule.name);
		let (action, DestText) = match &rule.action {
			Action::MoveTo { folder } => (ActKind::MoveTo, folder.to_string_lossy().into_owned()),
			Action::MoveToTemplate { template: Template } => (ActKind::MoveToTemplate, Template.clone()),
			Action::Rename { template: Template } => (ActKind::Rename, Template.clone()),
			Action::Recycle => (ActKind::Recycle, String::new()),
		};
		let dest = new_input(Window, Cx, action.placeholder(), &DestText);
		let mut Conds: Vec<CondRow> = rule.conditions.iter().map(|C| Self::row_of(C, Window, Cx)).collect();
		if Conds.is_empty() && rule.id == 0 {
			Conds.push(Self::blank_row(Field::Extension, Window, Cx));
		}
		let mut Subs = Vec::new();
		for Input in std::iter::once(&Name).chain(std::iter::once(&dest)).chain(Conds.iter().map(|C| &C.text)) {
			Subs.push(Self::watch(Input, Window, Cx));
		}
		Name.update(Cx, |S, Cx| S.focus(Window, Cx));
		let Focus = Cx.focus_handle();
		let mut Me = Self {
			id: rule.id,
			enabled: rule.enabled,
			name: Name,
			folder: (!rule.folder.as_os_str().is_empty()).then(|| rule.folder.clone()),
			subfolders: rule.subfolders,
			join: rule.join,
			conds: Conds,
			action,
			dest,
			auto: rule.auto,
			error: None,
			samples: Vec::new(),
			pending_dest: None,
			protected: super::protected(),
			focus: Focus,
			_subs: Subs,
			_tasks: Vec::new(),
		};
		Me.reload_sample(Cx);
		Me

	}

	fn needs_manual_run(&self) -> bool {
		self.conds.iter().any(|C| matches!(C.field, Field::Modified | Field::Created) && C.cmp == Cmp::Greater)
	}

	fn watch(Input: &Entity<InputState>, Window: &mut Window, Cx: &mut Context<Self>) -> Subscription {
		Cx.subscribe_in(Input, Window, |This, _, Ev: &InputEvent, Window, Cx| match Ev {
			InputEvent::Change => {
				This.error = None;
				Cx.notify();
			}
			InputEvent::PressEnter { .. } => This.save(Window, Cx),
			_ => {}
		})
	}

	fn blank_row(field: Field, Window: &mut Window, Cx: &mut Context<Self>) -> CondRow {
		CondRow { field, name_op: NameOp::Contains, cmp: Cmp::Greater, text: new_input(Window, Cx, value_hint(field), ""), kinds: Vec::new(), unit: SizeUnit::Mb }
	}

	fn row_of(C: &Condition, Window: &mut Window, Cx: &mut Context<Self>) -> CondRow {
		match C {
			Condition::Name { op: Op, text: Text } => {
				let mut R = Self::blank_row(Field::Name, Window, Cx);
				R.name_op = *Op;
				R.text.update(Cx, |S, Cx| S.set_value(Text.clone(), Window, Cx));
				R
			}
			Condition::Extension { list: List } => {
				let R = Self::blank_row(Field::Extension, Window, Cx);
				R.text.update(Cx, |S, Cx| S.set_value(List.join(", "), Window, Cx));
				R
			}
			Condition::Kind { kinds: Kinds } => {
				let mut R = Self::blank_row(Field::Kind, Window, Cx);
				R.kinds = Kinds.clone();
				R
			}
			Condition::Size { cmp: Cmp, bytes: Bytes } => {
				let mut R = Self::blank_row(Field::Size, Window, Cx);
				let (n, Unit) = SizeUnit::split(*Bytes);
				R.cmp = *Cmp;
				R.unit = Unit;
				R.text.update(Cx, |S, Cx| S.set_value(n.to_string(), Window, Cx));
				R
			}
			Condition::Age { field, cmp: Cmp, days: Days } => {
				let mut R = Self::blank_row(if *field == TimeField::Modified { Field::Modified } else { Field::Created }, Window, Cx);
				R.cmp = *Cmp;
				R.text.update(Cx, |S, Cx| S.set_value(Days.to_string(), Window, Cx));
				R
			}
		}
	}

	fn condition_of(&self, Row: &CondRow, Cx: &App) -> Result<Condition, String> {

		let Text = Row.text.read(Cx).value().to_string();
		Ok(match Row.field {
			Field::Name => Condition::Name { op: Row.name_op, text: Text },
			Field::Extension => Condition::Extension { list: parse_ext_list(&Text) },
			Field::Kind => Condition::Kind { kinds: Row.kinds.clone() },
			Field::Size => {
				let n = parse_number(&Text).ok_or_else(|| t!("Boyut için bir sayı yazın").to_string())?;
				Condition::Size { cmp: Row.cmp, bytes: (n * Row.unit.bytes() as f64).round() as u64 }
			}
			Field::Modified | Field::Created => {
				let Days: u32 = Text.trim().parse().map_err(|_| t!("Gün sayısı için bir tam sayı yazın").to_string())?;
				Condition::Age { field: if Row.field == Field::Modified { TimeField::Modified } else { TimeField::Created }, cmp: Row.cmp, days: Days }
			}
		})

	}

	fn build(&self, Cx: &App) -> Result<Rule, String> {

		let folder = self.folder.clone().ok_or_else(|| crate::i18n::td(RuleProblem::FolderNotAbsolute.text()))?;
		let mut Conditions = Vec::new();
		for Row in &self.conds {
			Conditions.push(self.condition_of(Row, Cx)?);
		}
		let dest = self.dest.read(Cx).value().trim().to_string();
		let action = match self.action {
			ActKind::MoveTo => Action::MoveTo { folder: PathBuf::from(dest) },
			ActKind::MoveToTemplate => Action::MoveToTemplate { template: dest },
			ActKind::Rename => Action::Rename { template: dest },
			ActKind::Recycle => Action::Recycle,
		};
		let rule = Rule {
			id: self.id,
			name: self.name.read(Cx).value().trim().to_string(),
			enabled: self.enabled,
			folder,
			subfolders: self.subfolders,
			join: self.join,
			conditions: Conditions,
			action,
			auto: self.auto,
		};
		rule.validate().map_err(|P| problem_text(&P))?;
		if let Some(Why) = super::refusal(&self.protected, &rule.folder, rule.subfolders) {
			return Err(crate::i18n::td(Why.text()));
		}
		if let Action::MoveTo { folder } = &rule.action
			&& folder.is_absolute()
			&& self.protected.refuse_dest(folder).is_some()
		{
			return Err(crate::i18n::td(fw_core::organize::SkipReason::ProtectedDest.text()));
		}
		Ok(rule)

	}

	fn save(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		match self.build(Cx) {
			Ok(rule) => {
				super::update(Cx, |F| {
					F.put(rule);
				});
				super::close(Window, Cx);
			}
			Err(E) => {
				self.error = Some(E);
				Cx.notify();
			}
		}
	}

	fn reload_sample(&mut self, Cx: &mut Context<Self>) {

		let Some(folder) = self.folder.clone() else {
			self.samples.clear();
			return;
		};
		let Work = Cx.background_spawn(async move { first_files(&folder) });
		let T = Cx.spawn(async move |This, Cx| {
			let Samples = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				V.samples = Samples;
				Cx.notify();
			});
		});
		self._tasks.push(T);

	}

	fn pick_folder(&mut self, ForDest: bool, Cx: &mut Context<Self>) {

		let (Tx, Rx) = futures::channel::oneshot::channel::<Option<PathBuf>>();
		let Title = if ForDest { t!("Hedef klasörü seçin") } else { t!("İzlenecek klasörü seçin") };
		fw_win::sta::run(move |Owner| {
			let _ = Tx.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::Folder));
		});
		let T = Cx.spawn(async move |This, Cx| {
			let Ok(Some(Path)) = Rx.await else { return };
			let _ = This.update(Cx, |V, Cx| {
				if ForDest {
					V.pending_dest = Some(Path.to_string_lossy().into_owned());
				} else {
					V.folder = Some(Path);
					V.error = None;
					V.reload_sample(Cx);
				}
				Cx.notify();
			});
		});
		self._tasks.push(T);

	}

	fn add_condition(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Row = Self::blank_row(Field::Extension, Window, Cx);
		let Sub = Self::watch(&Row.text, Window, Cx);
		self._subs.push(Sub);
		Row.text.update(Cx, |S, Cx| S.focus(Window, Cx));
		self.conds.push(Row);
		Cx.notify();

	}

	fn example(&self, Cx: &App) -> Option<Example> {

		let Built = self.build(Cx).ok();
		let rule = Built.clone().or_else(|| {
			let mut R = self.build_loose(Cx)?;
			R.name = "x".into();
			Some(R)
		})?;
		let Now = super::now_ms();
		let Matching = if Built.is_some() { self.samples.iter().find(|F| rule.matches(F, Now)) } else { self.samples.first() };
		let (Sample, Label) = match Matching {
			Some(F) => (F.clone(), t!("Örnek:")),
			None => match self.samples.first() {
				Some(F) => (F.clone(), t!("Örnek (koşullardan bağımsız):")),
				None => (FileFact::new(rule.folder.join("örnek.jpg"), 2 << 20, Now, Now, FileKind::Image), t!("Örnek (varsayımsal dosya):")),
			},
		};
		let Text = if matches!(rule.action, Action::Recycle) {
			format!("{} → {}", Sample.name, t!("Geri Dönüşüm Kutusu"))
		} else {
			let Exists = |_: &std::path::Path| false;
			let mut Ctx = fw_core::organize::PlanContext::new(Now, super::classify, &Exists, &self.protected);
			Ctx.kind_labels = super::kind_labels();
			let Home = super::home();
			match fw_core::organize::preview_dest(&rule, &Sample, &Ctx) {
				Ok(Dest::Move(D)) => format!("{} → {}", Sample.name, show_path(&D, Home.as_deref())),
				Ok(Dest::Recycle) => format!("{} → {}", Sample.name, t!("Geri Dönüşüm Kutusu")),
				Err(Why) => format!("{}: {}", Sample.name, crate::i18n::td(Why.text())),
			}
		};
		let Loops = Built.is_some_and(|R| {
			let Exists = |_: &std::path::Path| false;
			let Ctx = fw_core::organize::PlanContext::new(Now, super::classify, &Exists, &self.protected);
			!fw_core::organize::plan(std::slice::from_ref(&R), std::slice::from_ref(&Sample), &Ctx).loops.is_empty()
		});
		Some(Example { label: Label, text: Text, loops: Loops })

	}

	fn build_loose(&self, Cx: &App) -> Option<Rule> {

		let folder = self.folder.clone()?;
		let dest = self.dest.read(Cx).value().trim().to_string();
		if dest.is_empty() && self.action != ActKind::Recycle {
			return None;
		}
		let action = match self.action {
			ActKind::MoveTo => Action::MoveTo { folder: PathBuf::from(dest) },
			ActKind::MoveToTemplate => Action::MoveToTemplate { template: dest },
			ActKind::Rename => Action::Rename { template: dest },
			ActKind::Recycle => Action::Recycle,
		};
		Some(Rule { folder, action, ..Rule::default() })

	}
}

struct Example {
	label: &'static str,
	text: String,
	loops: bool,
}

fn first_files(Dir: &std::path::Path) -> Vec<FileFact> {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return Vec::new() };
	let mut Out = Vec::new();
	for E in Rd.flatten().take(400) {
		let Name = E.file_name().to_string_lossy().into_owned();
		if fw_core::organize::is_partial_download(&Name) || !E.file_type().is_ok_and(|T| T.is_file()) {
			continue;
		}
		Out.extend(fw_win::organize::facts_for_names(Dir, std::slice::from_ref(&Name), super::classify).into_iter().filter(|F| !F.hidden));
		if Out.len() >= 60 {
			break;
		}
	}
	Out

}

fn chip(Id: impl Into<ElementId>, Label: SharedString, On: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.px_3()
		.min_h(px(28.))
		.flex()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.when(On, |D| D.bg(P.card_bg).text_color(P.text).shadow_sm().font_weight(FontWeight::MEDIUM))
		.when(!On, |D| D.text_color(P.text_secondary).hover(|S| S.text_color(P.text).bg(P.pressed)))
		.child(Label)
}

fn checkbox(Id: &'static str, Label: SharedString, On: bool, P: &Palette) -> Stateful<Div> {
	h_flex()
		.id(Id)
		.gap_2()
		.items_center()
		.min_h(px(28.))
		.cursor_pointer()
		.text_sm()
		.tab_index(0)
		.child(
			div()
				.size(px(16.))
				.flex_shrink_0()
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.border_1()
				.border_color(if On { P.accent } else { P.text_tertiary })
				.when(On, |D| D.bg(P.accent))
				.when(On, |D| D.child(Icon::new(L::Check).size(icon::XS).text_color(P.accent_text))),
		)
		.child(Label)
}

fn button(Id: &'static str, Label: &'static str, Primary: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.h(px(32.))
		.px_4()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.cursor_pointer()
		.tab_index(0)
		.when(Primary, |D| D.bg(P.accent).text_color(P.accent_text).border_2().border_color(transparent_black()))
		.when(!Primary, |D| D.bg(P.hover).border_1().border_color(P.border))
		.when(Primary, |D| D.hover(|S| P.dialog_primary_hover(S)).active(|S| S.bg(P.dialog_colored_button(P.accent, true))))
		.when(!Primary, |D| D.hover(|S| S.bg(P.dialog_button_hover())).active(|S| S.bg(P.dialog_button_pressed())))
		.child(Label)
}

fn input_box(Input: &Entity<InputState>, P: &Palette) -> fw_ui::input::Input {
	crate::text_menu::input(Input).form(P.content_bg)
}

fn label(P: &Palette, Text: &'static str) -> Div {
	div().text_xs().text_color(P.text_secondary).child(Text)
}

impl Render for EditorView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Me = Cx.entity();
		if let Some(V) = self.pending_dest.take() {
			self.dest.update(Cx, |S, Cx| S.set_value(V, Window, Cx));
		}

		let Refusal = self.folder.as_ref().and_then(|F| super::refusal(&self.protected, F, self.subfolders));
		let FolderRow = h_flex()
			.gap_2()
			.items_center()
			.child(
				div()
					.flex_1()
					.min_w_0()
					.h(px(32.))
					.px_3()
					.flex()
					.items_center()
					.rounded(theme::RADIUS_SM)
					.bg(P.content_bg)
					.border_1()
					.border_color(if Refusal.is_some() { P.danger } else { P.border })
					.text_sm()
					.overflow_hidden()
					.text_ellipsis()
					.whitespace_nowrap()
					.when(self.folder.is_none(), |D| D.text_color(P.text_tertiary))
					.child(self.folder.as_ref().map(|F| F.display().to_string()).unwrap_or_else(|| t!("Bir klasör seçin").to_string())),
			)
			.child(button("ed-folder", t!("Seç…"), false, &P).on_click(Cx.listener(|This, _, _, Cx| This.pick_folder(false, Cx))));

		let mut CondRows = v_flex().gap_2();
		for (I, Row) in self.conds.iter().enumerate() {
			let field = Row.field;
			let Me1 = Me.clone();
			let FieldBox = select_box_fill(SharedString::from(format!("ed-field-{I}")), &P, field.label(), 32., move |_| {
				Field::ALL
					.iter()
					.map(|&F| {
						let Me2 = Me1.clone();
						Choice::new(F.label(), F == field, move |Window, Cx| {
							Me2.update(Cx, |V, Cx| {
								if let Some(Row) = V.conds.get_mut(I)
									&& Row.field != F
								{
									Row.field = F;
									Row.cmp = Cmp::Greater;
									Row.kinds.clear();
									Row.text.update(Cx, |S, Cx| {
										S.set_value("", Window, Cx);
										S.set_placeholder(value_hint(F), Window, Cx);
									});
								}
								Cx.notify();
							})
						})
					})
					.collect()
			});
			let Me1 = Me.clone();
			let OpBox: AnyElement = match field {
				Field::Name => {
					let Cur = Row.name_op;
					select_box_h(SharedString::from(format!("ed-op-{I}")), &P, name_op_label(Cur), 32., move |_| {
						[NameOp::Contains, NameOp::StartsWith, NameOp::EndsWith, NameOp::Wildcard]
							.iter()
							.map(|&Op| {
								let Me2 = Me1.clone();
								Choice::new(name_op_label(Op), Op == Cur, move |_, Cx| {
									Me2.update(Cx, |V, Cx| {
										if let Some(Row) = V.conds.get_mut(I) {
											Row.name_op = Op;
										}
										Cx.notify();
									})
								})
							})
							.collect()
					})
				}
				Field::Size | Field::Modified | Field::Created => {
					let Cur = Row.cmp;
					select_box_h(SharedString::from(format!("ed-op-{I}")), &P, cmp_label(field, Cur), 32., move |_| {
						[Cmp::Greater, Cmp::Less]
							.iter()
							.map(|&C| {
								let Me2 = Me1.clone();
								Choice::new(cmp_label(field, C), C == Cur, move |_, Cx| {
									Me2.update(Cx, |V, Cx| {
										if let Some(Row) = V.conds.get_mut(I) {
											Row.cmp = C;
										}
										Cx.notify();
									})
								})
							})
							.collect()
					})
				}
				Field::Extension | Field::Kind => div().min_w(px(180.)).text_sm().text_color(P.text_secondary).child(t!("şunlardan biri")).into_any_element(),
			};
			let Value: AnyElement = match field {
				Field::Kind => {
					let mut Chips = h_flex().flex_wrap().gap_1().flex_1().min_w_0();
					for (Ki, K) in FileKind::ALL.iter().copied().enumerate() {
						let On = Row.kinds.contains(&K);
						Chips = Chips.child(chip(SharedString::from(format!("ed-kind-{I}-{Ki}")), kind_label(K).into(), On, &P).when(On, |D| D.border_1().border_color(P.accent)).on_click(Cx.listener(
							move |This, _, _, Cx| {
								if let Some(Row) = This.conds.get_mut(I) {
									match Row.kinds.iter().position(|X| *X == K) {
										Some(At) => {
											Row.kinds.remove(At);
										}
										None => Row.kinds.push(K),
									}
								}
								Cx.notify();
							},
						)));
					}
					Chips.into_any_element()
				}
				Field::Size => {
					let Me1 = Me.clone();
					let Unit = Row.unit;
					h_flex()
						.gap_2()
						.flex_1()
						.min_w_0()
						.child(div().flex_1().min_w_0().child(input_box(&Row.text, &P)))
						.child(div().w(px(UNIT_COL)).flex_shrink_0().child(select_box_fill(SharedString::from(format!("ed-unit-{I}")), &P, Unit.label(), 32., move |_| {
							SizeUnit::ALL
								.iter()
								.map(|&U| {
									let Me2 = Me1.clone();
									Choice::new(U.label(), U == Unit, move |_, Cx| {
										Me2.update(Cx, |V, Cx| {
											if let Some(Row) = V.conds.get_mut(I) {
												Row.unit = U;
											}
											Cx.notify();
										})
									})
								})
								.collect()
						})))
						.into_any_element()
				}
				Field::Modified | Field::Created => h_flex()
					.gap_2()
					.items_center()
					.flex_1()
					.min_w_0()
					.child(div().flex_1().min_w_0().child(input_box(&Row.text, &P)))
					.child(div().text_sm().text_color(P.text_secondary).child(t!("günden")))
					.into_any_element(),
				Field::Name | Field::Extension => div().flex_1().min_w_0().child(input_box(&Row.text, &P)).into_any_element(),
			};
			let IsAge = matches!(field, Field::Modified | Field::Created);
			let mut Line = h_flex().gap_2().items_start().child(div().w(px(FIELD_COL)).flex_shrink_0().child(FieldBox));
			Line = if IsAge { Line.child(Value).child(div().flex_shrink_0().child(OpBox)) } else { Line.child(div().flex_shrink_0().child(OpBox)).child(Value) };
			CondRows = CondRows.child(
				Line
					.child(
						div()
							.id(("ed-del", I))
							.size(px(32.))
							.flex_shrink_0()
							.flex()
							.items_center()
							.justify_center()
							.rounded(theme::RADIUS_SM)
							.cursor_pointer()
							.tab_index(0)
							.hover(|S| S.bg(P.hover))
							.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Koşulu kaldır"), Cx))
							.child(Icon::new(L::X).size(icon::SM))
							.on_click(Cx.listener(move |This, _, _, Cx| {
								if I < This.conds.len() {
									This.conds.remove(I);
								}
								Cx.notify();
							})),
					),
			);
		}
		let JoinSeg = h_flex().p_0p5().gap_0p5().rounded(theme::RADIUS).bg(P.hover).child(
			chip("ed-join-all", t!("Koşulların hepsi uysun").into(), self.join == Join::All, &P).on_click(Cx.listener(|This, _, _, Cx| {
				This.join = Join::All;
				Cx.notify();
			})),
		).child(
			chip("ed-join-any", t!("Koşullardan biri uysun").into(), self.join == Join::Any, &P).on_click(Cx.listener(|This, _, _, Cx| {
				This.join = Join::Any;
				Cx.notify();
			})),
		);

		let Me1 = Me.clone();
		let CurAction = self.action;
		let ActionBox = select_box_h("ed-action", &P, CurAction.label(), 32., move |_| {
			ActKind::ALL
				.iter()
				.map(|&A| {
					let Me2 = Me1.clone();
					Choice::new(A.label(), A == CurAction, move |Window, Cx| {
						Me2.update(Cx, |V, Cx| {
							if V.action != A {
								V.action = A;
								V.dest.update(Cx, |S, Cx| {
									S.set_value("", Window, Cx);
									S.set_placeholder(A.placeholder(), Window, Cx);
								});
							}
							Cx.notify();
						})
					})
				})
				.collect()
		});
		let DestRow: Option<AnyElement> = (self.action != ActKind::Recycle).then(|| {
			let mut R = h_flex().gap_2().items_center().child(div().flex_1().min_w_0().child(input_box(&self.dest, &P)));
			if self.action == ActKind::MoveTo || self.action == ActKind::MoveToTemplate {
				R = R.child(button("ed-dest-pick", t!("Seç…"), false, &P).on_click(Cx.listener(|This, _, _, Cx| This.pick_folder(true, Cx))));
			}
			R.into_any_element()
		});
		let Vars: Option<AnyElement> = matches!(self.action, ActKind::MoveToTemplate | ActKind::Rename).then(|| {
			let mut R = h_flex().flex_wrap().gap_1().items_center().child(div().text_xs().text_color(P.text_secondary).child(t!("Değişkenler (tıklayınca eklenir):")));
			for (Vi, V) in TEMPLATE_VARS.iter().enumerate() {
				let Token = format!("{{{V}}}");
				let T2 = Token.clone();
				R = R.child(
					div()
						.id(("ed-var", Vi))
						.px_2()
						.min_h(px(26.))
						.flex()
						.items_center()
						.rounded(px(4.))
						.border_1()
						.border_color(P.border)
						.text_xs()
						.cursor_pointer()
						.tab_index(0)
						.hover(|S| S.bg(P.hover))
						.child(Token)
						.on_click(Cx.listener(move |This, _, Window, Cx| {
							let Cur = This.dest.read(Cx).value().to_string();
							This.dest.update(Cx, |S, Cx| S.set_value(format!("{Cur}{T2}"), Window, Cx));
							Cx.notify();
						})),
				);
			}
			R.into_any_element()
		});
		let VarHelp = matches!(self.action, ActKind::MoveToTemplate | ActKind::Rename).then(|| {
			div().text_xs().text_color(P.text_tertiary).child(t!("{name} dosya adı (uzantısız) · {ext} uzantı · {kind} tür klasörü · {year} {month} {day} değiştirilme tarihinden"))
		});
		let Example = self.example(Cx);

		let mut Form = v_flex().gap_4().px_6().py_4();
		Form = Form.child(v_flex().gap_1().child(label(&P, t!("Kuralın adı"))).child(input_box(&self.name, &P)));
		Form = Form.child(
			v_flex()
				.gap_1()
				.child(label(&P, t!("İzlenecek klasör")))
				.child(FolderRow)
				.children(Refusal.map(|R| div().text_xs().text_color(P.danger).child(crate::i18n::td(R.text()))))
				.child(checkbox("ed-sub", t!("Alt klasörlerdeki dosyalar da").into(), self.subfolders, &P).on_click(Cx.listener(|This, _, _, Cx| {
					This.subfolders = !This.subfolders;
					Cx.notify();
				}))),
		);
		Form = Form.child(
			v_flex()
				.gap_2()
				.child(h_flex().gap_3().items_center().child(label(&P, t!("Koşullar")).flex_1()).child(JoinSeg))
				.child(CondRows)
				.when(self.conds.is_empty(), |D| D.child(div().text_xs().text_color(P.text_tertiary).child(t!("Koşul yok: klasördeki tüm dosyalar kurala uyar."))))
				.child(
					h_flex().child(
						button("ed-add", t!("Koşul ekle"), false, &P).on_click(Cx.listener(|This, _, Window, Cx| This.add_condition(Window, Cx))),
					),
				),
		);
		Form = Form.child(
			v_flex()
				.gap_2()
				.child(label(&P, t!("Ne yapılsın")))
				.child(h_flex().child(div().min_w(px(280.)).child(ActionBox)))
				.children(DestRow)
				.children(Vars)
				.children(VarHelp)
				.children(Example.map(|E| {
					v_flex()
						.gap_1()
						.px_3()
						.py_2()
						.rounded(theme::RADIUS_SM)
						.bg(P.hover)
						.text_sm()
						.child(
							h_flex()
								.gap_2()
								.items_center()
								.child(Icon::new(L::Sparkles).size(icon::SM).text_color(P.accent))
								.child(div().flex_shrink_0().text_color(P.text_secondary).child(E.label))
								.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(E.text)),
						)
						.when(E.loops, |D| {
							D.child(div().text_xs().text_color(P.danger).child(t!("Bu kural kendi sonucunu yeniden yakalıyor, bu yüzden hiçbir çalıştırmada kullanılmaz. Koşulu, yeni ad artık uymayacak şekilde daraltın (örneğin ad \"IMG\" ile başlasın) ya da dosyaları başka bir klasöre gönderin.")))
						})
				})),
		);
		let MasterOn = super::state(Cx).file.auto_enabled;
		Form = Form.child(
			v_flex()
				.gap_1()
				.child(checkbox("ed-auto", t!("Dosya geldiğinde kendiliğinden çalıştır").into(), self.auto, &P).on_click(Cx.listener(|This, _, _, Cx| {
					This.auto = !This.auto;
					Cx.notify();
				})))
				.when(self.auto, |D| D.child(div().text_xs().text_color(P.text_secondary).pl(px(24.)).child(t!("Kendiliğinden çalışırken önizleme gösterilmez; her çalıştırma Durum Merkezi'ndeki satırından geri alınabilir."))))
				.when(self.auto && matches!(self.action, ActKind::Recycle), |D| {
					D.child(div().text_xs().text_color(P.danger).pl(px(24.)).child(t!("Dikkat: bu kural uyan dosyaları sormadan Geri Dönüşüm Kutusu'na gönderecek.")))
				})
				.when(self.auto && self.needs_manual_run(), |D| {
					D.child(div().text_xs().text_color(P.danger).pl(px(24.)).child(t!("\"Daha eski\" yaş koşulu olan bir kural kendiliğinden çalışmaz (az önce kopyalanan ya da çıkarılan dosyaların tarihi eski olabilir); yalnızca elle çalışır.")))
				})
				.when(self.auto && !MasterOn, |D| {
					D.child(div().text_xs().text_color(P.text_secondary).pl(px(24.)).child(t!("Not: Ayarlar'daki otomatik düzenleme şu an kapalı; açılana kadar bu kural yalnızca elle çalışır.")))
				}),
		);

		let Header = h_flex()
			.px_6()
			.py_3()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Icon::new(L::WandSparkles).size(icon::LG).text_color(P.text_secondary))
			.child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(if self.id == 0 { t!("Yeni kural") } else { t!("Kuralı düzenle") }));
		let Footer = h_flex()
			.px_6()
			.py_3()
			.gap_2()
			.items_center()
			.border_t_1()
			.border_color(P.divider)
			.child(div().flex_1().min_w_0().text_sm().text_color(P.danger).child(self.error.clone().unwrap_or_default()))
			.child(button("ed-cancel", t!("İptal"), false, &P).on_click(Cx.listener(|_, _, Window, Cx| super::close(Window, Cx))))
			.child(button("ed-save", t!("Kaydet"), true, &P).on_click(Cx.listener(|This, _, Window, Cx| This.save(Window, Cx))));

		div()
			.id("organizer-editor")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.bg(hsla(0., 0., 0., 0.35))
			.track_focus(&self.focus)
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| match Ev.keystroke.key.as_str() {
				"escape" => {
					super::close(Window, Cx);
					Cx.stop_propagation();
				}
				"enter" if This.focus.is_focused(Window) => {
					This.save(Window, Cx);
					Cx.stop_propagation();
				}
				_ => {}
			}))
			.child(
				v_flex()
					.w(px(780.))
					.max_w(relative(0.95))
					.max_h(relative(0.92))
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.overflow_hidden()
					.text_color(P.text)
					.child(Header)
					.child(div().id("ed-scroll").flex_1().min_h_0().overflow_y_scroll().child(Form))
					.child(Footer)
					.with_animation("organizer-editor-in", Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()), |El, T| El.opacity(T).mt(px(10. * (1. - T)))),
			)

	}
}

#[cfg(test)]
mod tests {
	use super::{FIELD_COL, Field, UNIT_COL, value_hint};

	#[test]
	fn the_example_in_a_conditions_value_box_is_its_fields_own() {

		for F in Field::ALL {
			let Hint = value_hint(F);
			match F {
				Field::Size | Field::Modified | Field::Created => assert!(Hint.parse::<u32>().is_ok(), "{Hint:?}"),
				Field::Kind => assert!(Hint.is_empty()),
				Field::Name | Field::Extension => assert!(!Hint.is_empty() && Hint.parse::<u32>().is_err(), "{Hint:?}"),
			}
		}
		assert_ne!(value_hint(Field::Name), value_hint(Field::Extension));

	}

	#[test]
	fn the_narrow_columns_are_narrower_than_a_select_box_that_sizes_itself() {

		assert!(FIELD_COL < crate::select_box::MIN_W && UNIT_COL < crate::select_box::MIN_W);
		assert!(FIELD_COL >= 150.0 && UNIT_COL >= 80.0);

	}
}
