use std::cell::Cell;
use std::rc::Rc;

use gpui::*;

pub fn rows(Cx: &App, Key: &str, N: usize) -> Option<Vec<usize>> {
	Cx.global::<crate::settings::Settings>().convert_defaults.get(Key).filter(|V| V.len() == N).cloned()
}

pub fn apply(Cx: &App, Key: &str, Cells: &[&Rc<Cell<usize>>]) {
	if let Some(V) = rows(Cx, Key, Cells.len()) {
		for (C, I) in Cells.iter().zip(V) {
			C.set(I);
		}
	}
}

pub fn save(Cx: &mut App, Key: &str, Cells: &[&Rc<Cell<usize>>]) {

	let V: Vec<usize> = Cells.iter().map(|C| C.get()).collect();
	let Key = Key.to_string();
	crate::settings::update(Cx, move |S| {
		S.convert_defaults.insert(Key, V);
	});

}

pub fn prepare(Cx: &App, Key: &str, Cells: &[&Rc<Cell<usize>>]) -> (crate::prompt::Check, Rc<Cell<bool>>, Option<crate::prompt::SideButton>) {

	let First: Vec<(Rc<Cell<usize>>, usize)> = Cells.iter().map(|C| ((*C).clone(), C.get())).collect();
	let Kept = rows(Cx, Key, Cells.len()).is_some();
	apply(Cx, Key, Cells);
	let (check, Keep) = check();
	let Key = Key.to_string();
	let Reset = Kept.then(|| crate::prompt::SideButton {
		icon: fw_ui::IconName::RotateCcw,
		tip: crate::t!("Varsayılanı sıfırla").into(),
		run: Rc::new(move |Cx: &mut App| {
			for (C, V) in &First {
				C.set(*V);
			}
			let Key = Key.clone();
			crate::settings::update(Cx, move |S| {
				S.convert_defaults.remove(&Key);
			});
			false
		}),
	});
	(check, Keep, Reset)

}

pub fn check() -> (crate::prompt::Check, Rc<Cell<bool>>) {

	let On = Rc::new(Cell::new(false));
	(crate::prompt::Check { label: crate::t!("Bu ayarlar varsayılan olsun").into(), note: crate::t!("Tek tıkla dönüştürmede de").into(), on: On.clone() }, On)

}
