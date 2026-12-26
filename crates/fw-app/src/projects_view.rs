use gpui::prelude::FluentBuilder;
use gpui::*;
use fw_ui::input::{InputEvent, InputState};
use fw_ui::tokens::icon;
use fw_ui::{Icon, IconName as L, h_flex};

use super::Workspace;
use crate::fluent_menu::{Item, Menu, MenuIcon};
use crate::projects;
use crate::settings::Settings;
use crate::t;
use crate::theme::{self, Palette};

pub(super) struct ProjectNaming {
	project: String,
	input: Entity<InputState>,
	_sub: Subscription,
}

impl Workspace {
	pub(super) fn project_heading(&self, Heading: Div, P: &Palette, Cx: &mut Context<Self>) -> Div {

		if let Some(Naming) = &self.project_naming {
			return Heading.h(gpui::auto()).child(
				div()
					.flex_1()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
						if Ev.keystroke.key == "escape" {
							Cx.stop_propagation();
							This.project_naming = None;
							This.focus_active(Window, Cx);
							Cx.notify();
						}
					}))
					.child(crate::text_menu::input(&Naming.input).form(P.hover).h(px(24.))),
			);
		}
		let S = Cx.global::<Settings>();
		let Open = S.project_open.as_ref().and_then(|N| S.projects.iter().find(|P| P.name == *N));
		let Name: SharedString = Open.map_or_else(|| t!("Sabitlenenler").into(), |P| P.name.clone().into());
		let Color = Open.map(|P| crate::tags::color(P.color));
		let Hover = P.hover;
		Heading.child(
			h_flex()
				.id("sb-project")
				.role(Role::Button)
				.aria_label(Name.clone())
				.min_w_0()
				.gap_1p5()
				.items_center()
				.ml(px(-4.))
				.my(px(-2.))
				.mr_auto()
				.px_1()
				.py_0p5()
				.rounded(theme::RADIUS_SM)
				.hover(move |D| D.bg(Hover))
				.when(Color.is_some(), |D| D.text_color(P.text))
				.when(!crate::fluent_menu::is_open(Cx), |D| D.tooltip(|_, Cx| fw_ui::tooltip::label(t!("Projeler"), Cx)))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(|This, _, Window, Cx| {
					Cx.stop_propagation();
					This.project_menu(Window, Cx);
				}))
				.on_mouse_down(MouseButton::Right, Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					This.project_menu(Window, Cx);
				}))
				.when_some(Color, |D, C| D.child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(C)))
				.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(Name))
				.child(Icon::new(L::ChevronsUpDown).size(icon::XS).text_color(P.text_tertiary)),
		)

	}

	fn project_menu(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Me = Cx.entity().downgrade();
		let S = Cx.global::<Settings>();
		let Open = S.project_open.as_ref().and_then(|N| S.projects.iter().find(|P| P.name == *N)).cloned();
		let mut Items = vec![Item::action(t!("Sabitlenenler"), MenuIcon::Lucide(L::Pin), |_, Cx| crate::settings::update(Cx, |S| projects::open(S, None))).checked(Open.is_none())];
		for Project in &S.projects {
			let Name = Project.name.clone();
			Items.push(
				Item::action(Name.clone(), MenuIcon::Dot(crate::tags::color(Project.color)), move |_, Cx| {
					crate::settings::update(Cx, |S| projects::open(S, Some(&Name)));
				})
				.checked(Open.as_ref().is_some_and(|O| O.name == Project.name)),
			);
		}
		Items.push(Item::Separator);
		Items.push(Item::action(t!("Yeni proje"), MenuIcon::Lucide(L::Plus), {
			let Me = Me.clone();
			move |Window, Cx| {
				let _ = Me.update(Cx, |Ws, Cx| Ws.new_project(Window, Cx));
			}
		}));
		if let Some(Open) = Open {
			Items.push(Item::action(t!("Yeniden adlandır"), MenuIcon::Lucide(L::Pencil), move |Window, Cx| {
				let _ = Me.update(Cx, |Ws, Cx| Ws.name_project(Window, Cx));
			}));
			Items.push(Item::sub(t!("Renk"), MenuIcon::Dot(crate::tags::color(Open.color)), color_items(&Open.name, Open.color)));
			let empty = Cx.global::<Settings>().pinned.as_ref().is_none_or(|P| P.is_empty());
			Items.push(Item::action(t!("Projeyi kaldır"), MenuIcon::Lucide(L::Trash), move |Window, Cx| remove(Open.name.clone(), empty, Window, Cx)));
		}
		crate::fluent_menu::show_context(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}

	fn new_project(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Folder = self.active_tab().read(Cx).location().path().map(|P| P.to_path_buf());
		let Name = Folder.as_ref().and_then(|P| P.file_name()).map_or_else(|| t!("Yeni proje").to_string(), |N| N.to_string_lossy().into_owned());
		crate::settings::update(Cx, |S| projects::add(S, &Name, Folder));
		self.name_project(Window, Cx);

	}

	fn name_project(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Some(Project) = Cx.global::<Settings>().project_open.clone() else { return };
		let Input = Cx.new(|Cx| {
			let mut S = InputState::new(Window, Cx);
			S.set_value(Project.clone(), Window, Cx);
			S.select_all(Window, Cx);
			S
		});
		let Sub = Cx.subscribe_in(&Input, Window, |This, _, Ev: &InputEvent, Window, Cx| match Ev {
			InputEvent::PressEnter { .. } => {
				This.take_project_name(Cx);
				This.focus_active(Window, Cx);
			}
			InputEvent::Blur => This.take_project_name(Cx),
			_ => {}
		});
		Input.update(Cx, |S, Cx| S.focus(Window, Cx));
		self.project_naming = Some(ProjectNaming { project: Project, input: Input, _sub: Sub });
		Cx.notify();

	}

	fn take_project_name(&mut self, Cx: &mut Context<Self>) {

		let Some(Naming) = self.project_naming.take() else { return };
		let New = Naming.input.read(Cx).value().to_string();
		if New != Naming.project {
			crate::settings::update(Cx, |S| projects::rename(S, &Naming.project, &New));
		}
		Cx.notify();

	}
}

fn color_items(Name: &str, Now: u32) -> Vec<Item> {
	crate::tags::COLORS
		.iter()
		.map(|(Label, Color)| {
			let (Name, Color) = (Name.to_string(), *Color);
			Item::action(crate::i18n::t(Label), MenuIcon::Dot(crate::tags::color(Color)), move |_, Cx| {
				crate::settings::update(Cx, |S| projects::recolor(S, &Name, Color));
			})
			.checked(Color == Now)
		})
		.collect()
}

fn remove(Name: String, empty: bool, Window: &mut Window, Cx: &mut App) {

	if empty {
		crate::settings::update(Cx, |S| projects::remove(S, &Name));
		return;
	}
	crate::prompt::show(
		t!("Emin misiniz?"),
		Some(format!("{Name}\n\n{}", t!("Proje kenar çubuğundan kaldırılır. Klasörleri diskte kalır."))),
		None,
		vec![
			crate::prompt::Button::new(t!("Projeyi kaldır"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				crate::settings::update(Cx, |S| projects::remove(S, &Name));
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}
