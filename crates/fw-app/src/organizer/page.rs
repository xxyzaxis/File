use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::organize::Rule;
use fw_core::organize::summary::summary;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use super::{Organizer, Problem};
use crate::settings_view::{button, card, card_body, section, shell, switch};
use crate::t;
use crate::theme::{self, Palette};

fn small_button(Id: (&'static str, usize), icon: L, Tip: &'static str, P: &Palette, Run: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {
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

fn problem_card(P: &Palette, problem: &Problem, Blocked: bool) -> AnyElement {

	let Text = super::problem_text(problem);
	shell(P)
		.border_color(P.danger)
		.child(
			h_flex()
				.px_4()
				.py_3()
				.gap_4()
				.items_center()
				.child(Icon::new(L::TriangleAlert).size(icon::LG).text_color(P.danger))
				.child(div().flex_1().min_w_0().text_sm().child(Text))
				.when(!Blocked, |D| D.child(button("org-problem-ok", P, t!("Tamam"), |_, Cx| super::dismiss_problem(Cx)))),
		)
		.into_any_element()

}

fn rule_card(P: &Palette, R: &Rule, First: bool, Last: bool, Refusal: Option<&'static str>, Cx: &mut App) -> AnyElement {

	let Id = R.id;
	let Home = super::home();
	let Words = summary(R, &super::tr, Home.as_deref());
	let On = R.enabled;
	let _ = Cx;
	shell(P)
		.child(
			h_flex()
				.px_4()
				.pt_3()
				.gap_4()
				.items_start()
				.child(Icon::new(L::FolderCog).size(icon::LG).align_first_line().text_color(if On { P.text } else { P.text_tertiary }))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.gap_0p5()
						.child(
							h_flex()
								.gap_2()
								.items_center()
								.child(div().text_sm().font_weight(FontWeight::MEDIUM).when(!On, |D| D.text_color(P.text_tertiary)).child(R.name.clone()))
								.when(R.auto, |D| D.child(div().px_1p5().rounded(px(4.)).border_1().border_color(P.accent).text_xs().text_color(P.accent).child(t!("otomatik")))),
						)
						.child(div().text_xs().text_color(P.text_secondary).child(Words))
						.child(
							div()
								.text_xs()
								.text_color(P.text_tertiary)
								.overflow_hidden()
								.text_ellipsis()
								.whitespace_nowrap()
								.child(format!("{}: {}{}", t!("Klasör"), R.folder.display(), if R.subfolders { format!(" · {}", t!("alt klasörler dahil")) } else { String::new() })),
						)
						.children(Refusal.map(|Why| div().text_xs().text_color(P.danger).child(crate::i18n::td(Why)))),
				)
				.child(switch(("org-en", Id as usize), P, On, move |_, Cx| {
					super::update(Cx, |F| {
						if let Some(R) = F.rules.iter_mut().find(|R| R.id == Id) {
							R.enabled = !On;
						}
					})
				})),
		)
		.child(
			h_flex()
				.px_4()
				.pt_2()
				.pb_3()
				.pl(px(50.))
				.gap_2()
				.items_center()
				.child(button(("org-run", Id as usize), P, t!("Şimdi çalıştır"), move |Window, Cx| super::run_rule_now(Id, Window, Cx)))
				.child(button(("org-edit", Id as usize), P, t!("Kuralı değiştir"), move |Window, Cx| super::edit_rule(Some(Id), None, Window, Cx)))
				.child(button(("org-del", Id as usize), P, t!("Sil"), move |Window, Cx| delete_dialog(Id, Window, Cx)))
				.child(div().flex_1())
				.when(!First, |D| D.child(small_button(("org-up", Id as usize), L::ChevronUp, t!("Yukarı taşı (önce bu kural denenir)"), P, move |_, Cx| super::update(Cx, |F| F.shift(Id, -1)))))
				.when(!Last, |D| D.child(small_button(("org-down", Id as usize), L::ChevronDown, t!("Aşağı taşı"), P, move |_, Cx| super::update(Cx, |F| F.shift(Id, 1))))),
		)
		.into_any_element()

}

fn delete_dialog(Id: u32, Window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Kural silinsin mi?"),
		Some(t!("Kural kaldırılır. Daha önce düzenlenmiş dosyalara dokunulmaz.").to_string()),
		None,
		vec![
			crate::prompt::Button::new(t!("Sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				super::update(Cx, |f| f.remove(Id));
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);
}

pub fn page(P: &Palette, Cx: &mut App) -> Vec<AnyElement> {

	super::ensure(Cx);
	let Organizer { file: File, problem, blocked: Blocked } = Cx.global::<Organizer>();
	let (Rules, AutoOn, problem, Blocked) = (File.rules.clone(), File.auto_enabled, problem.clone(), *Blocked);
	let Protected = super::protected();

	let mut Out: Vec<AnyElement> = Vec::new();
	if let Some(Pr) = &problem {
		Out.push(problem_card(P, Pr, Blocked));
	}
	Out.push(card(
		P,
		L::Zap,
		t!("Dosyalar geldikçe kendiliğinden düzenle"),
		Some(t!("Açıkken, \"kendiliğinden çalıştır\" seçili kuralların klasörleri izlenir; yeni gelen dosyalar 3 saniye durulduktan sonra önizleme gösterilmeden taşınır, yeniden adlandırılır ya da Geri Dönüşüm Kutusu'na gönderilir. Kapalıyken hiçbir şey izlenmez ve çalışmaz.")),
		switch("org-auto", P, AutoOn, move |_, Cx| super::update(Cx, |F| F.auto_enabled = !AutoOn)),
	));
	Out.push(section(P, t!("Kurallar")));
	Out.push(
		shell(P)
			.child(card_body(
				P,
				L::ListFilter,
				t!("Düzenleme kuralları").into(),
				Some(t!("Bir dosyaya uyan ilk kural uygulanır. Elle çalıştırmada önce önizleme gösterilir; kendiliğinden çalışan kurallar önizleme göstermez. Her çalıştırma, Durum Merkezi'ndeki satırından tek hamlede geri alınabilir.").into()),
				Some(button("org-new", P, t!("Yeni kural"), |Window, Cx| super::edit_rule(None, None, Window, Cx))),
			))
			.into_any_element(),
	);
	if Rules.is_empty() {
		Out.push(
			shell(P)
				.child(card_body(
					P,
					L::Sparkles,
					t!("Henüz kural yok").into(),
					Some(t!("Bir klasör seçin, hangi dosyalara bakacağını yazın ve nereye gideceklerini belirleyin. Hiçbir kural siz kaydedene kadar oluşmaz.").into()),
					Some(button("org-starter", P, t!("Örnek kuralı dene"), |Window, Cx| super::edit_rule(None, Some(super::starter_rule()), Window, Cx))),
				))
				.child(
					div()
						.px_4()
						.pb_3()
						.pl(px(50.))
						.text_xs()
						.text_color(P.text_secondary)
						.child(t!("Örnek: İndirilenler klasöründeki resimler Resimler\\{year}\\{month} klasörüne gitsin.")),
				)
				.into_any_element(),
		);
	}
	let N = Rules.len();
	for (I, R) in Rules.iter().enumerate() {
		let Refusal = super::refusal(&Protected, &R.folder, R.subfolders).map(|W| W.text());
		Out.push(rule_card(P, R, I == 0, I + 1 == N, Refusal, Cx));
	}
	Out

}
