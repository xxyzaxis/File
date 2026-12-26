#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PopupFrame {
	Unchanged,
	SystemBorder,
	Fit { radius_dip: u32 },
}

pub fn popup_frame(Build: u32, Small: bool) -> PopupFrame {
	match Build {
		0 => PopupFrame::Unchanged,
		1..22000 => {
			let Radius = f32::from(crate::tokens::radius::MEDIUM) as u32;
			PopupFrame::Fit { radius_dip: if Small { Radius / 2 } else { Radius } }
		}
		_ => PopupFrame::SystemBorder,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_older_windows_needs_a_fitted_frame() {

		assert_eq!(popup_frame(0, true), PopupFrame::Unchanged);
		assert_eq!(popup_frame(19045, true), PopupFrame::Fit { radius_dip: 4 });
		assert_eq!(popup_frame(21999, false), PopupFrame::Fit { radius_dip: 8 });
		assert_eq!(popup_frame(22000, false), PopupFrame::SystemBorder);

	}
}
