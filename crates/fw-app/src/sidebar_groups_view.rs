#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use super::*;
use fw_ui::tokens::icon;
use crate::settings::SidebarGroup;
use crate::sidebar_groups as groups;

#[derive(Clone)]
pub(super) struct GroupFolderDrag {
	group: String,
	path: PathBuf,
	title: SharedString,
}

impl Render for GroupFolderDrag {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		div().px_3().py_1p5().rounded(theme::RADIUS).bg(P.card_bg).border_1().border_color(P.accent).text_sm().text_color(P.text).shadow_md().child(self.title.clone())

	}
}

impl Workspace {
	pub(super) fn append_sidebar_groups(&mut self, mut Col: Stateful<Div>, Cur: &Location, Rail: bool, RailPeek: bool, P: &Palette, Cx: &mut Context<Self>) -> (Stateful<Div>, bool) {

		let S = Cx.global::<crate::settings::Settings>();
		if !S.sidebar_groups_on {
			return (Col, false);
		}
		let List: Vec<SidebarGroup> = S.sidebar_groups.clone();
		let mut ActiveShown = false;
		let Count = List.len();
		for (Gi, G) in List.into_iter().enumerate() {
			Col = Col.child(self.group_heading(Gi, Count, &G, Rail, RailPeek, P, Cx));
			if G.folded && !Rail {
				continue;
			}
			let Named: Vec<(String, &Path)> = G.folders.iter().map(|F| (fw_core::history::pin_name(F), F.as_path())).collect();
			let Labels = crate::places::pin_labels(&Named);
			for (J, (Path, Title)) in G.folders.iter().zip(Labels).enumerate() {
				let Loc = Location::Path(Path.clone());
				let Active = *Cur == Loc;
				ActiveShown |= Active;
				let Row = self.sidebar_item(("sb-grp-row", Gi * 10_000 + J).into(), L::Folder, P.accent, Title.clone(), Loc, Active, false, None, P, Cx, crate::icon_theme::FOLDER_NAMES);
				Col = Col.child(self.group_row(Gi * 10_000 + J, J, &G.name, Path, Title, Row, P, Cx));
			}
		}
		Col = Col.child(self.new_group_button(Rail, RailPeek, P, Cx));
		(Col, ActiveShown)

	}

	fn group_heading(&self, Gi: usize, Count: usize, G: &SidebarGroup, Rail: bool, RailPeek: bool, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let ExplorerLook = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		let (Compact, ExtraCompact) = {
			let S = Cx.global::<crate::settings::Settings>();
			(S.sidebar_compact || S.sidebar_extra_compact, S.sidebar_extra_compact)
		};
		if Rail {
			return rail_section_line(ExtraCompact, P.divider).into_any_element();
		}
		let Name = G.name.clone();
		let Folded = G.folded;
		let GroupId: SharedString = format!("sb-grp-h-{Gi}").into();
		let (DropBg, Accent, HoverText) = (P.selection, P.accent, P.text_secondary);
		let Button = |Id: &'static str, Icon: L, Tip: &'static str| {
			div()
				.id((Id, Gi))
				.size(px(20.))
				.flex()
				.flex_shrink_0()
				.items_center()
				.justify_center()
				.rounded(px(4.))
				.hover(|D| D.bg(P.hover))
				.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.child(Icon::new(Icon).size(icon::SM).text_color(P.text_tertiary))
		};
		let Add = {
			let Name = Name.clone();
			Button("sb-grp-add", L::Plus, t!("Açık klasörü bu gruba ekle")).on_click(Cx.listener(move |This, _, _, Cx| {
				Cx.stop_propagation();
				This.add_open_folder_to_group(&Name, Cx);
			}))
		};
		let More = {
			let Name = Name.clone();
			Button("sb-grp-more", L::Ellipsis, t!("Grup seçenekleri")).on_click(Cx.listener(move |This, _, Window, Cx| {
				Cx.stop_propagation();
				This.group_menu(Name.clone(), Gi, Count, Window, Cx);
			}))
		};
		h_flex()
			.id(ElementId::Name(GroupId.clone()))
			.role(Role::Button)
			.aria_label(SharedString::from(Name.clone()))
			.aria_expanded(!Folded)
			.group(GroupId.clone())
			.when(ExplorerLook, |D| D.flex_shrink_0())
			.px_2()
			.map(|D| {
				if RailPeek {
					return rail_peek_heading(D, ExtraCompact);
				}
				D.pt(px(if ExtraCompact { 4. } else if Compact { 8. } else { 12. })).pb(px(if ExtraCompact { 2. } else { 4. })).text_xs()
			})
			.gap_1()
			.items_center()
			.rounded(theme::RADIUS_SM)
			.font_weight(FontWeight::SEMIBOLD)
			.text_color(P.text_tertiary)
			.child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().group_hover(GroupId, move |S| S.text_color(HoverText)).child(Name.clone()))
			.child(Add)
			.child(More)
			.child(Icon::new(if Folded { L::ChevronRight } else { L::ChevronDown }).size(icon::XS).text_color(P.text_tertiary))
			.on_click({
				let Name = Name.clone();
				Cx.listener(move |_, _, _, Cx| {
					let Name = Name.clone();
					groups::update(Cx, move |G| {
						if let Some(I) = groups::find(G, &Name) {
							G[I].folded = !G[I].folded;
						}
					});
				})
			})
			.on_mouse_down(MouseButton::Right, {
				let Name = Name.clone();
				Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
					Cx.stop_propagation();
					This.group_menu(Name.clone(), Gi, Count, Window, Cx);
				})
			})
			.drag_over::<ExternalPaths>(move |S, _, _, _| S.bg(DropBg))
			.on_drag_move::<ExternalPaths>(Cx.listener(|This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
				if Ev.bounds.contains(&Ev.event.position) && This.drag_has_dir(Ev, Cx) {
					gpui_platform_windows::dnd_hint::set(gpui_platform_windows::dnd_hint::LINK);
				}
			}))
			.on_drop({
				let Name = Name.clone();
				Cx.listener(move |This, Paths: &ExternalPaths, _, Cx| {
					This.sidebar_ext_drag = false;
					groups::add_dropped(Name.clone(), Paths.paths().to_vec(), Cx);
				})
			})
			.drag_over::<GroupFolderDrag>(move |S, _, _, _| S.border_b_2().border_color(Accent))
			.on_drop({
				let Name = Name.clone();
				Cx.listener(move |_, D: &GroupFolderDrag, _, Cx| {
					let (From, To, Path) = (D.group.clone(), Name.clone(), D.path.clone());
					groups::update(Cx, move |G| {
						groups::move_folder(G, &From, &Path, &To, None);
					});
				})
			})
			.drag_over::<PinDrag>(move |S, _, _, _| S.bg(DropBg))
			.on_drop({
				let Name = Name.clone();
				Cx.listener(move |_, D: &PinDrag, _, Cx| {
					let (Name, Path) = (Name.clone(), D.path.clone());
					groups::update(Cx, move |G| {
						groups::add_folders(G, &Name, &[Path]);
					});
				})
			})
			.into_any_element()

	}

	#[allow(clippy::too_many_arguments)]
	fn group_row(&self, Id: usize, J: usize, Group: &str, Path: &Path, Title: String, Row: impl IntoElement, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Accent = P.accent;
		let Drag = GroupFolderDrag { group: Group.to_string(), path: Path.to_path_buf(), title: Title.into() };
		let (To, Target) = (Group.to_string(), Path.to_path_buf());
		let SameGroup = Group.to_string();
		div()
			.id(("sb-grp-wrap", Id))
			.flex_shrink_0()
			.on_drag(Drag, |D: &GroupFolderDrag, _, _, Cx| Cx.new(|_| D.clone()))
			.drag_over::<GroupFolderDrag>(move |S, D: &GroupFolderDrag, _, Cx| {
				let Down = D.group == SameGroup && groups_row_ix(Cx, &D.group, &D.path).is_some_and(|From| From < J);
				if Down { S.border_b_2().border_color(Accent) } else { S.border_t_2().border_color(Accent) }
			})
			.on_drop(Cx.listener(move |_, D: &GroupFolderDrag, _, Cx| {
				let (From, Path, To, Target) = (D.group.clone(), D.path.clone(), To.clone(), Target.clone());
				groups::update(Cx, move |G| {
					groups::move_folder(G, &From, &Path, &To, Some(&Target));
				});
			}))
			.child(Row)
			.into_any_element()

	}

	fn new_group_button(&self, Rail: bool, RailPeek: bool, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let ExplorerLook = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
		h_flex()
			.id("sb-new-group")
			.role(Role::Button)
			.aria_label(t!("Yeni grup"))
			.flex_shrink_0()
			.mx_2()
			.my_1()
			.h(px(28.))
			.gap_1()
			.items_center()
			.justify_center()
			.when(RailPeek, |D| D.mx_0().justify_start().pl(px(rail_peek_icon_pad(ExplorerLook, f32::from(icon::SM), crate::settings::text_rem()))))
			.rounded(theme::RADIUS_SM)
			.text_sm()
			.text_color(P.text_secondary)
			.hover(|D| D.bg(P.hover).text_color(P.text))
			.child(Icon::new(L::Plus).size(icon::SM))
			.when(!Rail, |D| D.child(t!("Yeni grup")))
			.on_click(Cx.listener(|_, _, Window, Cx| groups::new_group_dialog(Vec::new(), Window, Cx)))
			.into_any_element()

	}

	fn add_open_folder_to_group(&mut self, Name: &str, Cx: &mut Context<Self>) {

		let Some(Path) = self.active_tab().read(Cx).location().path().map(Path::to_path_buf) else { return };
		let Name = Name.to_string();
		groups::update(Cx, move |G| {
			groups::add_folders(G, &Name, &[Path]);
		});

	}

	fn group_menu(&mut self, Name: String, Gi: usize, Count: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::fluent_menu::{Item, Menu, MenuIcon};
		let Me = Cx.entity().downgrade();
		let HasFolder = self.active_tab().read(Cx).location().path().is_some();
		let mut Items = Vec::new();
		if HasFolder {
			let (Me, Name) = (Me.clone(), Name.clone());
			Items.push(Item::action(t!("Açık klasörü bu gruba ekle"), MenuIcon::Lucide(L::FolderPlus), move |_, Cx: &mut App| {
				let _ = Me.update(Cx, |Ws, Cx| Ws.add_open_folder_to_group(&Name, Cx));
			}));
		}
		let N = Name.clone();
		Items.push(Item::action(t!("Yeniden adlandır"), MenuIcon::Lucide(L::Pencil), move |W, Cx| groups::rename_dialog(N.clone(), W, Cx)));
		if Gi > 0 {
			let N = Name.clone();
			Items.push(Item::action(t!("Yukarı taşı"), MenuIcon::Lucide(L::ArrowUp), move |_, Cx| groups::update(Cx, |G| {
				groups::move_group(G, &N, true);
			})));
		}
		if Gi + 1 < Count {
			let N = Name.clone();
			Items.push(Item::action(t!("Aşağı taşı"), MenuIcon::Lucide(L::ArrowDown), move |_, Cx| groups::update(Cx, |G| {
				groups::move_group(G, &N, false);
			})));
		}
		Items.push(Item::Separator);
		Items.push(Item::action(t!("Grubu sil"), MenuIcon::Lucide(L::Trash), move |W, Cx| groups::delete_dialog(Name.clone(), W, Cx)));
		crate::fluent_menu::show_context(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}
}

fn groups_row_ix(Cx: &App, Group: &str, Path: &Path) -> Option<usize> {

	let G = &Cx.global::<crate::settings::Settings>().sidebar_groups;
	groups::find(G, Group).and_then(|I| G[I].folders.iter().position(|F| F == Path))

}
