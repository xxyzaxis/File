use std::time::Duration;

use gpui::{Context, Hsla, Task};

use crate::tokens::popup;

pub fn panel_fill(Dark: bool, fallback: bool, Available: bool, Tint: Option<Hsla>) -> Hsla {

	let mut Colour = match (Dark, fallback) {
		(true, true) => popup::PANEL_DARK,
		(false, true) => popup::PANEL_LIGHT,
		(true, false) => popup::GLASS_DARK,
		(false, false) => popup::GLASS_LIGHT,
	};
	if fallback && !Available {
		Colour.a = 1.;
	}
	match Tint {
		Some(Card) => Hsla { a: Colour.a, ..Card },
		None => Colour,
	}

}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
	Starting,
	Delayed,
	Running,
	Failed,
}

impl Phase {
	pub fn fallback(self) -> bool {
		matches!(self, Self::Delayed | Self::Failed)
	}

	pub fn observe(&mut self, Report: Self, Elapsed: Duration) -> bool {

		let Before = self.fallback();
		*self = match (*self, Report) {
			(Self::Failed, _) => Self::Failed,
			(Self::Running, Self::Starting) => Self::Running,
			(_, Self::Starting) if Elapsed >= Duration::from_millis(250) => Self::Delayed,
			(_, Next) => Next,
		};
		self.fallback() != Before

	}
}

pub fn poll_every(Settled: bool) -> Duration {
	Duration::from_millis(if Settled { 500 } else { 50 })
}

pub fn watch<T: 'static>(Cx: &mut Context<T>, Poll: impl Fn(&mut T) -> Option<(Phase, bool)> + 'static) -> Task<()> {
	Cx.spawn(async move |This, Cx| {
		loop {
			let Ok(Some(Phase)) = This.update(Cx, |View, Cx| {
				let (Phase, Changed) = Poll(View)?;
				if Changed {
					Cx.notify();
				}
				Some(Phase)
			}) else { break };
			if Phase == Phase::Failed {
				break;
			}
			Cx.background_executor().timer(poll_every(Phase == Phase::Running)).await;
		}
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_slow_start_and_recovery_each_redraw_once() {

		use Phase::*;
		let mut Phase = Starting;
		assert!(!Phase.fallback());
		assert!(!Phase.observe(Starting, Duration::from_millis(249)));
		assert!(Phase.observe(Starting, Duration::from_millis(250)));
		assert!(Phase.fallback());
		assert!(!Phase.observe(Starting, Duration::from_millis(300)));
		assert!(Phase.observe(Running, Duration::from_millis(350)));
		assert!(!Phase.fallback());
		assert!(Phase.observe(Failed, Duration::from_secs(1)));
		assert!(!Phase.observe(Running, Duration::from_secs(2)));
		assert!(Phase.fallback());

	}

	#[test]
	fn a_quick_start_needs_no_redraw_and_failure_is_immediate() {

		let mut Phase = Phase::Starting;
		assert!(!Phase.observe(Phase::Running, Duration::from_millis(50)));
		assert!(!Phase.observe(Phase::Starting, Duration::from_secs(10)));
		assert!(!Phase.fallback());
		let mut Phase = Phase::Starting;
		assert!(Phase.observe(Phase::Failed, Duration::ZERO));
		assert!(Phase.fallback());
		assert_eq!(panel_fill(false, true, false, None).a, 1.);
		assert!(poll_every(false) < poll_every(true));

	}

	#[test]
	fn a_popup_without_glass_paints_a_plain_fill_and_over_glass_a_wash() {

		let panel_fill = |Dark, fallback| super::panel_fill(Dark, fallback, true, None);
		let Near = |C: gpui::Hsla, A: f32| (C.a - A).abs() < 1e-6;
		let (D, L) = (panel_fill(true, true), panel_fill(false, true));
		assert!(Near(D, 0.82) && Near(L, 0.86));
		let (D, L) = (gpui::Rgba::from(D), gpui::Rgba::from(L));
		let Ch = |V: u32| V as f32 / 255.0;
		for (Got, Want) in [(D.r, Ch(0x1C)), (D.g, Ch(0x1C)), (D.b, Ch(0x1E)), (L.r, Ch(0xF5)), (L.g, Ch(0xF5)), (L.b, Ch(0xF7))] {
			assert!((Got - Want).abs() < 0.004, "{Got} vs {Want}");
		}
		let (D, L) = (panel_fill(true, false), panel_fill(false, false));
		assert!(Near(D, 0.28) && Near(L, 0.45));
		assert_eq!((D.l, L.l), (0.0, 1.0));
		assert!(panel_fill(true, true).a > panel_fill(true, false).a && panel_fill(false, true).a > panel_fill(false, false).a);

	}
}
