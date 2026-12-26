use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::status_order::{self, Status};

use crate::settings::{self, Settings};
use crate::settings_view::{card_body, shell, switch};
use crate::t;
use crate::theme::Palette;

pub fn name(Which: Status) -> &'static str {
	match Which {
		Status::Eject => t!("Güvenli kaldırma"),
		Status::Security => t!("Windows Güvenliği"),
		Status::Language | Status::ImeMode => t!("Giriş dili"),
		Status::Network => t!("Ağ"),
		Status::Volume => t!("Ses"),
		Status::Battery => t!("Pil"),
	}
}

pub fn icon(Which: Status) -> L {
	match Which {
		Status::Eject => L::Eject,
		Status::Security => L::ShieldCheck,
		Status::Language | Status::ImeMode => L::Languages,
		Status::Network => L::Wifi,
		Status::Volume => L::Volume2,
		Status::Battery => L::BatteryFull,
	}
}

fn desc() -> String {
	format!("{} {}", t!("Sağ adanın kendi simgelerinin sırası ve hangilerinin görüneceği. Listede üstte olan solda durur. Sırayı oklarla, satırı sürükleyerek ya da simgeyi Dock'un üzerinde sürükleyerek değiştirebilirsiniz. Güvenli kaldırma simgesi yalnızca çıkarılabilir bir sürücü takılıyken görünür."), t!("Giriş dili simgesi yalnızca birden fazla giriş yöntemi (klavye düzeni ya da IME) varken görünür; IME ile yazarken IME'nin modu da yanında görünür."))
}

#[derive(Clone)]
struct RowDrag {
	which: Status,
	ix: usize,
	title: SharedString,
}

impl Render for RowDrag {
	fn render(&mut self, Window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		div().px_3().py_1p5().rounded(crate::theme::RADIUS).bg(P.card_bg).border_1().border_color(P.accent).text_sm().text_color(P.text).shadow_md().child(self.title.clone())

	}
}

fn arrow(Id: SharedString, P: &Palette, icon: L, Tip: &'static str, Run: Option<Box<dyn Fn(&mut App)>>) -> AnyElement {

	let Pressed = P.pressed;
	let Base = div().id(Id).size(px(28.)).flex().items_center().justify_center().rounded(crate::theme::RADIUS_SM).child(Icon::new(icon).size(icon::SM).text_color(P.text));
	match Run {
		Some(Run) => Base
			.cursor_pointer()
			.tab_index(0)
			.hover(move |S| S.bg(Pressed))
			.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
			.on_click(move |_, _, Cx| Run(Cx))
			.into_any_element(),
		None => Base.opacity(0.3).into_any_element(),
	}

}

pub(crate) fn card(P: &Palette, S: &Settings, Live: bool) -> Div {

	let Order = status_order::order(&S.dock_status_order);
	let Last = Order.len() - 1;
	let Battery = fw_win::sysstatus::power::read().present;
	let Rows = Order.into_iter().enumerate().filter(move |(_, W)| *W != Status::Battery || Battery).map(|(I, Which)| {
		let Shown = !status_order::is_hidden(&S.dock_status_hidden, Which);
		let Key = Which.key();
		let Step = |By: i32| -> Option<Box<dyn Fn(&mut App)>> {
			let AtEnd = if By < 0 { I == 0 } else { I == Last };
			(Live && !AtEnd).then(|| Box::new(move |Cx: &mut App| settings::update(Cx, |S| S.dock_status_order = status_order::moved(&S.dock_status_order, Which, By))) as Box<dyn Fn(&mut App)>)
		};
		let Accent = P.accent;
		h_flex()
			.id(SharedString::from(format!("dock-status-row-{Key}")))
			.when(Live, |D| {
				D.on_drag(RowDrag { which: Which, ix: I, title: name(Which).into() }, |D: &RowDrag, _, _, Cx| Cx.new(|_| D.clone()))
					.drag_over::<RowDrag>(move |S, D: &RowDrag, _, _| if D.ix < I { S.border_b_2().border_color(Accent) } else if D.ix > I { S.border_t_2().border_color(Accent) } else { S })
					.on_drop(move |D: &RowDrag, _, Cx| {
						let Dragged = D.which;
						settings::update(Cx, move |S| S.dock_status_order = status_order::placed(&S.dock_status_order, Dragged, I));
					})
			})
			.h(px(44.))
			.pl(px(50.))
			.pr_4()
			.gap_3()
			.items_center()
			.border_t_1()
			.border_color(P.border)
			.child(Icon::new(icon(Which)).size(icon::MD).text_color(if Shown { P.text } else { P.text_secondary }))
			.child(div().flex_1().min_w_0().text_sm().text_color(if Shown { P.text } else { P.text_secondary }).child(name(Which)))
			.child(arrow(SharedString::from(format!("dock-status-up-{Key}")), P, L::ArrowUp, t!("Yukarı taşı"), Step(-1)))
			.child(arrow(SharedString::from(format!("dock-status-down-{Key}")), P, L::ArrowDown, t!("Aşağı taşı"), Step(1)))
			.child(switch(SharedString::from(format!("dock-status-shown-{Key}")), P, Shown, move |_, Cx| {
				if Live {
					settings::update(Cx, |S| S.dock_status_hidden = status_order::with_hidden(&S.dock_status_hidden, Which, !Shown));
				}
			}))
	});
	let Inner = v_flex().child(card_body(P, L::ArrowUpDown, t!("Ağ, ses, pil ve dil simgeleri").into(), Some(desc().into()), None)).children(Rows);
	shell(P).child(if Live { Inner } else { Inner.opacity(0.55) })

}

#[cfg(test)]
mod tests {
	use fw_ui::IconName as L;
	use fw_win::dock::status_order::Status;

	use super::{icon, name};

	#[test]
	fn every_button_has_its_own_name_and_picture() {

		crate::dock_page::while_turkish(|| {
			let Names: std::collections::HashSet<&str> = Status::ALL.iter().map(|S| name(*S)).collect();
			assert_eq!(Names.len(), Status::ALL.len());
			assert!(Names.iter().all(|n| !n.trim().is_empty()));
		});
		let Icons: Vec<L> = Status::ALL.iter().map(|S| icon(*S)).collect();
		for (I, A) in Icons.iter().enumerate() {
			assert!(Icons[I + 1..].iter().all(|b| std::mem::discriminant(A) != std::mem::discriminant(b)));
		}

	}
}
