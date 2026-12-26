use std::ffi::OsStr;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickCommand {
	#[serde(default)]
	pub label: String,
	pub program: String,
	#[serde(default)]
	pub arguments: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<String>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub tooltip: String,
	#[serde(default)]
	pub in_menu: bool,
}

impl QuickCommand {
	pub fn button_label(&self) -> Option<&str> {

		let Label = self.label.trim();
		(!Label.is_empty()).then_some(Label)

	}

	pub fn name(&self) -> &str {
		self.button_label().unwrap_or_else(|| {
			let Program = self.program.trim().trim_matches('"');
			Path::new(Program).file_stem().and_then(OsStr::to_str).unwrap_or(Program)
		})
	}

	pub fn tooltip_text(&self) -> &str {

		let Tip = self.tooltip.trim();
		if Tip.is_empty() { self.name() } else { Tip }

	}

	pub fn menu_label(&self) -> &str {
		self.button_label().unwrap_or_else(|| self.tooltip_text())
	}

	pub fn icon_path(&self) -> Option<String> {

		let path = expand_path(self.icon.as_deref().unwrap_or(&self.program));
		Path::new(&path).is_absolute().then_some(path)

	}
}

pub fn expand_path(Text: &str) -> String {
	fw_core::addrcmd::expand_vars(Text.trim().trim_matches('"'), &|Key| std::env::var(Key).ok())
}
