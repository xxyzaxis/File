use std::path::{Path, PathBuf};

use fw_ui::IconName as L;
use gpui::*;
use fw_win::git::{self, CheckoutMode};

use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::folder_view::FolderView;
use crate::prompt::{self, Button, Kind};
use crate::t;

type View = WeakEntity<FolderView>;

fn refresh(View: &View, Cx: &mut App) {
	let _ = View.update(Cx, |V, Cx| V.refresh(Cx));
}

pub fn sync_menu(View: View, Root: PathBuf, Ahead: u32, Behind: u32, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) {

	let Handle = Window.window_handle();
	let Task = Cx.background_executor().spawn({
		let Root = Root.clone();
		async move { git::remote_url(&Root) }
	});
	Cx.spawn(async move |Cx| {
		let Remote = Task.await;
		let _ = Cx.update_window(Handle, |_, Window, Cx| show_sync_menu(View, Root, Remote, Ahead, Behind, Pos, Window, Cx));
	})
	.detach();

}

#[allow(clippy::too_many_arguments)]
fn show_sync_menu(View: View, Root: PathBuf, Remote: Option<String>, Ahead: u32, Behind: u32, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) {

	type Op = fn(&Path, &mut dyn FnMut(&str)) -> anyhow::Result<()>;
	let item = |Label: &str, Icon: L, Hint: Option<String>, Title: &'static str, Op: Op| {
		let (View, Root) = (View.clone(), Root.clone());
		let mut It = Item::action(Label.to_string(), MenuIcon::Lucide(Icon), move |_, Cx| run_op(Cx, format!("{}: {}", crate::i18n::t(Title), repo_name(&Root)), Root.clone(), Op, View.clone()));
		if let Some(H) = Hint {
			It = It.hint(H);
		}
		It
	};
	let mut Items = Vec::new();
	if Remote.is_some() {
		Items.extend([
			item(t!("Çek (pull)"), L::ArrowDown, (Behind > 0).then(|| format!("↓{Behind}")), "Çekiliyor", git::pull),
			item(t!("Gönder (push)"), L::ArrowUp, (Ahead > 0).then(|| format!("↑{Ahead}")), "Gönderiliyor", git::push),
			item(t!("Eşitle"), L::RefreshCw, None, "Eşitleniyor", git::sync),
			Item::Separator,
			item(t!("Uzak depodan getir (fetch)"), L::CloudDownload, None, "Getiriliyor", git::fetch),
			Item::Separator,
		]);
	}
	{
		let (View, Root) = (View.clone(), Root.clone());
		Items.push(Item::action(t!("Değişiklikleri kaydet (commit)…"), MenuIcon::Lucide(L::GitCommitHorizontal), move |Window, Cx| commit_dialog(View.clone(), Root.clone(), Window, Cx)));
	}
	{
		let (View, Root, Current) = (View.clone(), Root.clone(), Remote.clone());
		let Label = if Remote.is_some() { t!("Uzak depo adresini değiştir…") } else { t!("Uzak depoya bağla…") };
		Items.push(Item::action(Label, MenuIcon::Lucide(L::Link), move |Window, Cx| connect_dialog(View.clone(), Root.clone(), Current.clone(), Window, Cx)));
	}
	fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);

}

fn repo_name(Root: &Path) -> String {
	fw_core::history::display_name(Root)
}

fn run_op(Cx: &mut App, Title: String, Root: PathBuf, Op: fn(&Path, &mut dyn FnMut(&str)) -> anyhow::Result<()>, View: View) {
	crate::status_center::start_with(
		Cx,
		Title,
		move |T| {
			Op(&Root, &mut |Line: &str| (T.on_progress)(0, 0, Some(Line.to_string())))?;
			Ok(true)
		},
		Some(Box::new(move |_, Cx| refresh(&View, Cx))),
	);
}

fn commit_dialog(View: View, Root: PathBuf, Window: &mut Window, Cx: &mut App) {

	let Go = Button::new(t!("Kaydet"), Kind::Primary, move |Msg, _, Cx| {
		let Msg = Msg.unwrap_or_default().trim().to_string();
		if Msg.is_empty() {
			return Err(t!("Ne değiştiğini kısaca yazın").into());
		}
		let (Root, View) = (Root.clone(), View.clone());
		let Title = format!("{} {}", t!("Kaydediliyor:"), repo_name(&Root));
		crate::status_center::start_with(
			Cx,
			Title,
			move |_| {
				git::commit_all(&Root, &Msg)?;
				Ok(true)
			},
			Some(Box::new(move |_, Cx| refresh(&View, Cx))),
		);
		Ok(())
	});
	prompt::show(
		t!("Değişiklikleri kaydet"),
		Some(t!("Bu depodaki bütün değişiklikler (yeni dosyalar dahil) tek bir kayıt olarak saklanır.").to_string()),
		Some((String::new(), t!("Örneğin: Kapak resmi güncellendi").to_string())),
		vec![Go, Button::cancel()],
		Window,
		Cx,
	);

}

fn connect_dialog(View: View, Root: PathBuf, Current: Option<String>, Window: &mut Window, Cx: &mut App) {

	let Start = |Push: bool, View: View, Root: PathBuf| {
		move |Url: Option<String>, _: &mut Window, Cx: &mut App| -> Result<(), String> {
			let Url = Url.unwrap_or_default().trim().to_string();
			if Url.is_empty() {
				return Err(t!("Depo adresini girin").into());
			}
			let (Root, View) = (Root.clone(), View.clone());
			let Title = format!("{} {}", t!("Uzak depoya bağlanıyor:"), repo_name(&Root));
			crate::status_center::start_with(
				Cx,
				Title,
				move |T| {
					git::connect_remote(&Root, &Url)?;
					if Push {
						git::push(&Root, &mut |Line: &str| (T.on_progress)(0, 0, Some(Line.to_string())))?;
					}
					Ok(true)
				},
				Some(Box::new(move |_, Cx| refresh(&View, Cx))),
			);
			Ok(())
		}
	};
	let mut Buttons = Vec::new();
	if Current.is_none() {
		Buttons.push(Button::new(t!("Bağla ve gönder"), Kind::Primary, Start(true, View.clone(), Root.clone())));
		Buttons.push(Button::new(t!("Yalnızca bağla"), Kind::Normal, Start(false, View.clone(), Root.clone())));
	} else {
		Buttons.push(Button::new(t!("Değiştir"), Kind::Primary, Start(false, View.clone(), Root.clone())));
	}
	Buttons.push(Button::cancel());
	prompt::show(
		if Current.is_none() { t!("Uzak depoya bağla") } else { t!("Uzak depo adresi") },
		Some(t!("GitHub, GitLab ya da başka bir sunucudaki boş bir deponun adresi. Önce orada bir depo oluşturun.").to_string()),
		Some((Current.unwrap_or_default(), "https://github.com/kullanici/depo.git".to_string())),
		Buttons,
		Window,
		Cx,
	);

}

pub fn init_repo(View: View, Dir: PathBuf, Cx: &mut App) {

	let Title = format!("{} {}", t!("Git deposu başlatılıyor:"), repo_name(&Dir));
	crate::status_center::start_with(
		Cx,
		Title,
		move |_| {
			git::init(&Dir)?;
			Ok(true)
		},
		Some(Box::new(move |_, Cx| refresh(&View, Cx))),
	);

}

pub fn clone_dialog(View: View, Dir: PathBuf, Window: &mut Window, Cx: &mut App) {

	let Go = Button::new(t!("Klonla"), Kind::Primary, move |Url, _, Cx| {
		let Url = Url.unwrap_or_default().trim().to_string();
		if Url.is_empty() {
			return Err(t!("Depo adresini girin").into());
		}
		let (Dir, View) = (Dir.clone(), View.clone());
		let Title = format!("{} {}", t!("Klonlanıyor:"), Url.rsplit('/').next().unwrap_or(&Url).trim_end_matches(".git"));
		crate::status_center::start_with(
			Cx,
			Title,
			move |T| {
				git::clone(&Url, &Dir, &mut |Line: &str| (T.on_progress)(0, 0, Some(Line.to_string())))?;
				Ok(true)
			},
			Some(Box::new(move |_, Cx| {
				if let Some(V) = View.upgrade() {
					V.update(Cx, |V, Cx| V.refresh(Cx));
				}
			})),
		);
		Ok(())
	});
	prompt::show(
		t!("Depoyu klonla"),
		Some(t!("Depo bu klasörün içinde yeni bir klasöre klonlanır.").to_string()),
		Some((String::new(), "https://github.com/kullanici/depo.git".to_string())),
		vec![Go, Button::cancel()],
		Window,
		Cx,
	);

}

pub fn branch_menu(View: View, Root: PathBuf, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) {

	let Handle = Window.window_handle();
	let Task = Cx.background_executor().spawn({
		let Root = Root.clone();
		async move { git::branches(&Root) }
	});
	Cx.spawn(async move |Cx| {
		let Branches = match Task.await {
			Ok(B) => B,
			Err(E) => {
				log::warn!("git branches: {E:#}");
				return;
			}
		};
		let _ = Cx.update_window(Handle, |_, Window, Cx| {
			let mut Items = Vec::new();
			{
				let (View, Root) = (View.clone(), Root.clone());
				Items.push(Item::action(t!("Yeni dal oluştur…"), MenuIcon::Lucide(L::GitBranchPlus), move |Window, Cx| {
					new_branch_dialog(View.clone(), Root.clone(), Window, Cx)
				}));
			}
			Items.push(Item::Separator);
			let mut Remote = Vec::new();
			let mut Deletable = Vec::new();
			for B in Branches {
				let Hint = match (B.ahead, B.behind) {
					(0, 0) => None,
					(A, 0) => Some(format!("↑{A}")),
					(0, D) => Some(format!("↓{D}")),
					(A, D) => Some(format!("↑{A} ↓{D}")),
				};
				let (Dview, Droot) = (View.clone(), Root.clone());
				let (View, Root, Name) = (View.clone(), Root.clone(), B.name.clone());
				let IsHead = B.is_head;
				let mut It = Item::action(B.name.clone(), MenuIcon::Lucide(L::GitBranch), move |Window, Cx| {
					if !IsHead {
						checkout(View.clone(), Root.clone(), Name.clone(), CheckoutMode::Normal, Window, Cx)
					}
				})
				.checked(B.is_head);
				if let Some(H) = Hint {
					It = It.hint(H);
				}
				if B.is_remote {
					Remote.push(It);
				} else {
					Items.push(It);
					if !B.is_head {
						let (View, Root, Name) = (Dview, Droot, B.name.clone());
						Deletable.push(Item::action(B.name.clone(), MenuIcon::Lucide(L::GitBranch), move |Window, Cx| {
							delete_branch_dialog(View.clone(), Root.clone(), Name.clone(), false, Window, Cx)
						}));
					}
				}
			}
			if !Deletable.is_empty() {
				Items.push(Item::Separator);
				Items.push(Item::sub(t!("Dal sil"), MenuIcon::Lucide(L::Trash), Deletable));
			}
			if !Remote.is_empty() {
				Items.push(Item::Separator);
				Items.push(Item::sub(t!("Uzak dallar"), MenuIcon::Lucide(L::Cloud), Remote));
			}
			fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);
		});
	})
	.detach();

}

fn checkout(View: View, Root: PathBuf, Branch: String, Mode: CheckoutMode, Window: &mut Window, Cx: &mut App) {

	let Handle = Window.window_handle();
	let Task = Cx.background_executor().spawn({
		let (Root, Branch) = (Root.clone(), Branch.clone());
		async move { git::checkout(&Root, &Branch, Mode).map_err(|E| format!("{E:#}")) }
	});
	Cx.spawn(async move |Cx| {
		let R = Task.await;
		let _ = Cx.update_window(Handle, |_, Window, Cx| match R {
			Ok(()) => refresh(&View, Cx),
			Err(E) if E.starts_with(t!("Dal değiştirilemedi: yerel değişiklikler çakışıyor. Değişiklikleri saklayın ya da atın.")) && matches!(Mode, CheckoutMode::Normal) => {
				let (V1, R1, B1) = (View.clone(), Root.clone(), Branch.clone());
				let (V2, R2, B2) = (View.clone(), Root.clone(), Branch.clone());
				prompt::show(
					t!("Kaydedilmemiş değişiklikler var"),
					Some(format!("{} \"{Branch}\"", t!("Değişikliklerinizle ne yapılsın? Geçilecek dal:"))),
					None,
					vec![
						Button::new(t!("Yanımda götür"), Kind::Primary, move |_, Window, Cx| {
							checkout(V1.clone(), R1.clone(), B1.clone(), CheckoutMode::Stash, Window, Cx);
							Ok(())
						}),
						Button::new(t!("Değişiklikleri at"), Kind::Danger, move |_, Window, Cx| {
							checkout(V2.clone(), R2.clone(), B2.clone(), CheckoutMode::Discard, Window, Cx);
							Ok(())
						}),
						Button::cancel(),
					],
					Window,
					Cx,
				);
			}
			Err(E) => error_dialog(t!("Dal değiştirilemedi"), E, Window, Cx),
		});
	})
	.detach();

}

fn delete_branch_dialog(View: View, Root: PathBuf, Branch: String, Force: bool, Window: &mut Window, Cx: &mut App) {

	let Msg = if Force {
		format!("\"{Branch}\" {}", t!("başka bir dala birleştirilmemiş: silinirse bu daldaki commit'lere artık bir daldan ulaşılamaz."))
	} else {
		format!("\"{Branch}\" {}", t!("yerel dalı silinecek. Uzak depodaki dal olduğu gibi kalır."))
	};
	let Label = if Force { t!("Yine de sil") } else { t!("Sil") };
	prompt::show(
		t!("Dal silinsin mi?"),
		Some(Msg),
		None,
		vec![
			Button::new(Label, Kind::Danger, move |_, Window, Cx| {
				let handle = Window.window_handle();
				let task = Cx.background_executor().spawn({
					let (Root, Branch) = (Root.clone(), Branch.clone());
					async move { git::delete_branch(&Root, &Branch, Force).map_err(|e| format!("{e:#}")) }
				});
				let (View, Root, Branch) = (View.clone(), Root.clone(), Branch.clone());
				Cx.spawn(async move |Cx| {
					let r = task.await;
					let _ = Cx.update_window(handle, |_, Window, Cx| match r {
						Ok(()) => refresh(&View, Cx),
						Err(e) if !Force && e.contains("not fully merged") => delete_branch_dialog(View.clone(), Root.clone(), Branch.clone(), true, Window, Cx),
						Err(e) => error_dialog(t!("Dal silinemedi"), e, Window, Cx),
					});
				})
				.detach();
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn error_dialog(Title: &str, Message: String, Window: &mut Window, Cx: &mut App) {
	prompt::show(Title.to_string(), Some(crate::i18n::td(&Message)), None, vec![Button::new(t!("Tamam"), Kind::Primary, |_, _, _| Ok(()))], Window, Cx);
}

fn new_branch_dialog(View: View, Root: PathBuf, Window: &mut Window, Cx: &mut App) {
	prompt::show(
		t!("Yeni dal"),
		Some(t!("Yeni dal geçerli daldan oluşturulur ve ona geçilir.").to_string()),
		Some((String::new(), t!("Dal adı").to_string())),
		vec![
			Button::new(t!("Oluştur"), Kind::Primary, move |value, Window, Cx| {
				let name = value.unwrap_or_default().trim().to_string();
				if !git::is_valid_branch_name(&name) {
					return Err(t!("Geçersiz dal adı (boşluk, .., ~ ^ : ? * [ \\ kullanılamaz)").to_string());
				}
				let (View, Root) = (View.clone(), Root.clone());
				let handle = Window.window_handle();
				let task = Cx.background_executor().spawn({
					let (Root, name) = (Root.clone(), name.clone());
					async move { git::create_branch(&Root, &name, None, true).map_err(|e| format!("{e:#}")) }
				});
				Cx.spawn(async move |Cx| {
					let r = task.await;
					let _ = Cx.update_window(handle, |_, Window, Cx| match r {
						Ok(()) => refresh(&View, Cx),
						Err(e) => error_dialog(t!("Dal oluşturulamadı"), e, Window, Cx),
					});
				})
				.detach();
				Ok(())
			}),
			Button::cancel(),
		],
		Window,
		Cx,
	);
}
