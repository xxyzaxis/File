use std::sync::OnceLock;

static TRANSLATOR: OnceLock<fn(&'static str) -> &'static str> = OnceLock::new();

pub fn set_translator(F: fn(&'static str) -> &'static str) {
	let _ = TRANSLATOR.set(F);
}

pub fn tr(Text: &'static str) -> &'static str {
	TRANSLATOR.get().map_or(Text, |F| F(Text))
}
