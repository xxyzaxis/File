pub use fw_i18n::*;

pub fn set(Lang: Lang) {

	fw_win::tr::set_translator(t);
	fw_archive::tr::set_translator(t);
	fw_archive::set_name_guess(fw_core::legacynames::guess);
	fw_i18n::set(Lang);

}

pub fn set_layout(Dir: crate::settings::LayoutDirection, Lang: Lang) {
	gpui::set_layout_rtl(Dir.is_rtl(Lang));
}
