use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::openrules::{self, OpenRule};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::settings::{self, Settings};
use crate::settings_view::{button, card, card_body, section, shell, switch};
use crate::t;
use crate::theme::{self, Palette};

fn small_button(Id: impl Into<ElementId>, icon: L, Tip: &'static str, P: &Palette, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
	div()
		.id(Id)
		.size(px(32.))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.border_1()
		.border_color(P.border)
		.bg(P.hover)
		.cursor_pointer()
		.tab_index(0)
		.hover(|S| S.bg(P.pressed))
		.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
		.child(Icon::new(icon).size(icon::SM))
		.on_click(move |_, Window, Cx| Run(Window, Cx))
		.into_any_element()
}

pub(crate) fn exts_answer(Rules: &[OpenRule], Ix: Option<usize>, Text: &str) -> Result<Vec<String>, String> {

	let Exts = openrules::parse_exts(Text).map_err(|Bad| format!("{}: {Bad}", t!("Bu bir uzantı değil")))?;
	if Exts.is_empty() {
		return Err(t!("En az bir uzantı yazın.").to_string());
	}
	let Taken = openrules::taken(Rules, Ix, &Exts);
	if !Taken.is_empty() {
		return Err(format!("{}: {}", t!("Bu uzantıların zaten bir listesi var"), Taken.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(", ")));
	}
	Ok(Exts)

}

fn ask_exts(Ix: Option<usize>, Window: &mut Window, Cx: &mut App) {

	let Current = Ix.and_then(|I| Cx.global::<Settings>().open_rules.get(I).map(|R| R.exts.join(", "))).unwrap_or_default();
	crate::prompt::show(
		if Ix.is_some() { t!("Uzantıları değiştir") } else { t!("Yeni dosya türü") },
		Some(t!("Bu liste hangi uzantılar için? Birden çok uzantıyı virgülle ayırın.").to_string()),
		Some((Current, "dll, sys".to_string())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let exts = exts_answer(&Cx.global::<Settings>().open_rules, Ix, &text.unwrap_or_default())?;
				settings::update(Cx, move |s| match Ix {
					Some(I) => {
						if let Some(R) = s.open_rules.get_mut(I) {
							R.exts = exts;
						}
					}
					None => s.open_rules.push(openrules::new_rule(exts)),
				});
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn add_program(Ix: usize, Path: String, Cx: &mut App) {
	settings::update(Cx, move |S| {
		if let Some(R) = S.open_rules.get_mut(Ix)
			&& !R.programs.iter().any(|P| P.eq_ignore_ascii_case(&Path))
		{
			R.programs.push(Path);
		}
	});
}

fn pick_program(Ix: usize, Cx: &mut App) {

	let (Tx, Rx) = futures::channel::oneshot::channel::<Option<std::path::PathBuf>>();
	let (Title, Programs, All) = (t!("Program seçin"), t!("Programlar"), t!("Tüm dosyalar"));
	fw_win::sta::run(move |Owner| {
		let _ = Tx.send(fw_win::dialogs::pick(Owner, Title, fw_win::dialogs::Pick::File { filters: &[(Programs, "*.exe;*.bat;*.cmd;*.com;*.lnk"), (All, "*.*")] }));
	});
	Cx.spawn(async move |Cx| {
		if let Ok(Some(Path)) = Rx.await {
			Cx.update(|Cx| add_program(Ix, Path.to_string_lossy().into_owned(), Cx));
		}
	})
	.detach();

}

fn ask_program_path(Ix: usize, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Programın yolu"),
		Some(t!("Programın tam yolunu yazın ya da yapıştırın.").to_string()),
		Some((String::new(), r"C:\Program Files\Program\program.exe".to_string())),
		vec![
			crate::prompt::Button::new(t!("Ekle"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let path = openrules::clean_program(&text.unwrap_or_default()).ok_or_else(|| t!("Bir yol yazın.").to_string())?;
				add_program(Ix, path, Cx);
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);
}

fn delete_dialog(Ix: usize, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Liste silinsin mi?"),
		Some(t!("Bu türdeki dosyalar yeniden Windows'un varsayılan programıyla açılır.").to_string()),
		None,
		vec![
			crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				settings::update(Cx, move |s| {
					if Ix < s.open_rules.len() {
						s.open_rules.remove(Ix);
					}
				});
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);
}

pub(crate) fn follow_file() {
	if let Some(S) = Settings::load_readonly() {
		fw_win::openrules::set_open_alone(S.open_packaged_alone);
		fw_win::openrules::set(S.open_rules);
	}
}

pub(crate) fn rule_line(R: &OpenRule) -> String {
	match (R.programs.first(), R.double_click) {
		(None, _) => t!("Henüz program yok: bir program ekleyin.").to_string(),
		(Some(First), true) => format!("{}: {}", t!("Çift tıklama"), openrules::program_label(First)),
		(Some(_), false) => t!("Çift tıklama Windows'un varsayılanıyla açar; programlar yalnızca \"Birlikte aç\" menüsünde durur.").to_string(),
	}
}

fn program_row(P: &Palette, Ix: usize, Pi: usize, N: usize, Path: &str, IsDefault: bool) -> AnyElement {

	let Key = Ix * 1000 + Pi;
	h_flex()
		.h(px(52.))
		.pl(px(50.))
		.pr_4()
		.gap_3()
		.items_center()
		.border_t_1()
		.border_color(P.border)
		.child(Icon::new(L::AppWindow).size(icon::MD).text_color(P.text_secondary))
		.child(
			v_flex()
				.flex_1()
				.min_w_0()
				.child(
					h_flex()
						.gap_2()
						.items_center()
						.child(div().text_sm().child(openrules::program_label(Path)))
						.when(IsDefault, |D| D.child(div().px_1p5().rounded(px(4.)).border_1().border_color(P.accent).text_xs().text_color(P.accent).child(t!("çift tıklama")))),
				)
				.child(div().text_xs().text_color(P.text_tertiary).overflow_hidden().text_ellipsis().whitespace_nowrap().child(Path.to_string())),
		)
		.when(Pi > 0, |D| {
			D.child(small_button(("or-up", Key), L::ChevronUp, t!("Yukarı taşı"), P, move |_, Cx| {
				settings::update(Cx, move |S| {
					if let Some(R) = S.open_rules.get_mut(Ix) {
						R.programs = openrules::moved(&R.programs, Pi, -1);
					}
				})
			}))
		})
		.when(Pi + 1 < N, |D| {
			D.child(small_button(("or-down", Key), L::ChevronDown, t!("Aşağı taşı"), P, move |_, Cx| {
				settings::update(Cx, move |S| {
					if let Some(R) = S.open_rules.get_mut(Ix) {
						R.programs = openrules::moved(&R.programs, Pi, 1);
					}
				})
			}))
		})
		.child(small_button(("or-rm", Key), L::X, t!("Listeden çıkar"), P, move |_, Cx| {
			settings::update(Cx, move |S| {
				if let Some(R) = S.open_rules.get_mut(Ix)
					&& Pi < R.programs.len()
				{
					R.programs.remove(Pi);
				}
			})
		}))
		.into_any_element()

}

fn rule_card(P: &Palette, Ix: usize, R: &OpenRule) -> AnyElement {

	let (On, Only, N) = (R.double_click, R.only_these, R.programs.len());
	let Head = h_flex()
		.gap_2()
		.child(button(("or-exts", Ix), P, t!("Uzantıları değiştir"), move |Window, Cx| ask_exts(Some(Ix), Window, Cx)))
		.child(button(("or-del", Ix), P, t!("Sil"), move |Window, Cx| delete_dialog(Ix, Window, Cx)))
		.into_any_element();
	shell(P)
		.child(card_body(P, L::FileType, openrules::exts_line(R).into(), Some(rule_line(R).into()), Some(Head)))
		.children(R.programs.iter().enumerate().map(|(Pi, Path)| program_row(P, Ix, Pi, N, Path, Pi == 0 && On)))
		.child(
			h_flex()
				.min_h(px(56.))
				.pl(px(50.))
				.pr_4()
				.gap_2()
				.items_center()
				.border_t_1()
				.border_color(P.border)
				.child(button(("or-add", Ix), P, t!("Program ekle…"), move |_, Cx| pick_program(Ix, Cx)))
				.child(button(("or-path", Ix), P, t!("Yol yaz…"), move |Window, Cx| ask_program_path(Ix, Window, Cx))),
		)
		.child(
			h_flex()
				.min_h(px(52.))
				.pl(px(50.))
				.pr_4()
				.gap_3()
				.items_center()
				.border_t_1()
				.border_color(P.border)
				.child(div().flex_1().min_w_0().text_sm().child(t!("Çift tıklamada ilk programla aç")))
				.child(switch(("or-dbl", Ix), P, On, move |_, Cx| {
					settings::update(Cx, move |S| {
						if let Some(R) = S.open_rules.get_mut(Ix) {
							R.double_click = !On;
						}
					})
				})),
		)
		.child(
			h_flex()
				.min_h(px(52.))
				.pl(px(50.))
				.pr_4()
				.gap_3()
				.items_center()
				.border_t_1()
				.border_color(P.border)
				.child(div().flex_1().min_w_0().text_sm().child(t!("\"Birlikte aç\" menüsünde yalnızca bu programları göster")))
				.child(switch(("or-only", Ix), P, Only, move |_, Cx| {
					settings::update(Cx, move |S| {
						if let Some(R) = S.open_rules.get_mut(Ix) {
							R.only_these = !Only;
						}
					})
				})),
		)
		.into_any_element()

}

pub fn page(P: &Palette, S: &Settings) -> Vec<AnyElement> {

	let mut Out: Vec<AnyElement> = Vec::new();
	Out.push(
		shell(P)
			.child(card_body(
				P,
				L::AppWindow,
				t!("Dosya türlerine göre programlar").into(),
				Some(t!("Bir dosya türü için kendi program listenizi yapın: listedeki ilk program o türü çift tıklamada açar, hepsi sağ tık menüsündeki \"Birlikte aç\"ın başında durur. Programlar yollarıyla verilir; Windows'un tanımadığı bir program da olabilir. Bu listelere yalnızca foldwick uyar, Windows'un varsayılan programları değişmez.").into()),
				Some(button("or-new", P, t!("Yeni tür"), |Window, Cx| ask_exts(None, Window, Cx))),
			))
			.into_any_element(),
	);
	Out.push(card(
		P,
		L::Image,
		t!("Windows'un kendi uygulamaları klasörü değil, yalnızca dosyayı açsın"),
		Some(t!("Fotoğraflar ve Medya Oynatıcı, açtığınız resmin yanında klasördeki diğer resimleri de gösterir; Önceki ve Sonraki, Explorer'dan açıldığı gibi klasörde gezinir. İndirilmiş bir resim için Windows'un \"Bu güvenilir bir kaynaktan mı?\" diye sormasının nedeni de budur: resmi açan süreç, uygulama bakmadan önce kapanır. Açıkken dosya uygulamaya tek başına gider, \"Birlikte aç\" gibi: soru sorulmaz, Önceki ve Sonraki de yalnızca o resimde kalır.")),
		switch(("or-alone", 0usize), P, S.open_packaged_alone, |_, Cx| {
			settings::update(Cx, |S| S.open_packaged_alone = !S.open_packaged_alone);
		}),
	));
	if S.open_rules.is_empty() {
		Out.push(
			shell(P)
				.child(card_body(
					P,
					L::Sparkles,
					t!("Henüz liste yok").into(),
					Some(t!("Örnek: .dll için önce dnSpy, sonra Ghidra. Çift tıklama dnSpy ile açar, Ghidra \"Birlikte aç\" menüsünde bir tık ötede durur.").into()),
					None,
				))
				.into_any_element(),
		);
	} else {
		Out.push(section(P, t!("Listeler")));
		for (I, R) in S.open_rules.iter().enumerate() {
			Out.push(rule_card(P, I, R));
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use fw_core::openrules::OpenRule;

	use super::{exts_answer, rule_line};

	fn rule(Exts: &[&str], Programs: &[&str], DoubleClick: bool) -> OpenRule {
		OpenRule { exts: Exts.iter().map(|S| S.to_string()).collect(), programs: Programs.iter().map(|S| S.to_string()).collect(), double_click: DoubleClick, ..Default::default() }
	}

	#[test]
	fn the_dialog_takes_extensions_and_says_what_is_wrong_with_the_rest() {

		let Rules = [rule(&["dll", "sys"], &[], true), rule(&["js"], &[], true)];
		crate::dock_page::while_turkish(|| {
			assert_eq!(exts_answer(&Rules, None, ".bin, DAT"), Ok(vec!["bin".to_string(), "dat".to_string()]));
			assert_eq!(exts_answer(&Rules, Some(0), "dll, sys, bin"), Ok(vec!["dll".to_string(), "sys".to_string(), "bin".to_string()]), "a list keeps its own extensions");
			assert_eq!(exts_answer(&Rules, None, "  "), Err("En az bir uzantı yazın.".to_string()));
			assert_eq!(exts_answer(&Rules, None, "tar.gz"), Err("Bu bir uzantı değil: tar.gz".to_string()));
			assert_eq!(exts_answer(&Rules, None, "ts, js, dll"), Err("Bu uzantıların zaten bir listesi var: .js, .dll".to_string()));
			assert_eq!(exts_answer(&Rules, Some(1), "dll"), Err("Bu uzantıların zaten bir listesi var: .dll".to_string()));
		});

	}

	#[test]
	fn a_lists_line_says_what_a_double_click_does() {
		crate::dock_page::while_turkish(|| {
			assert_eq!(rule_line(&rule(&["dll"], &[r"C:\t\dnSpy.exe", r"C:\t\ghidraRun.bat"], true)), "Çift tıklama: dnSpy");
			assert!(rule_line(&rule(&["exe"], &[r"C:\t\ghidraRun.bat"], false)).starts_with("Çift tıklama Windows'un varsayılanıyla açar"));
			assert!(rule_line(&rule(&["dll"], &[], true)).starts_with("Henüz program yok"));
		});
	}
}
