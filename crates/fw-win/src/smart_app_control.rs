use windows_registry::LOCAL_MACHINE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
	Off,
	On,
	Evaluation,
	Unknown,
}

pub fn state_from(Value: Option<u32>) -> State {
	match Value {
		Some(0) => State::Off,
		Some(1) => State::On,
		Some(2) => State::Evaluation,
		_ => State::Unknown,
	}
}

pub fn state() -> State {
	state_from(LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\CI\Policy").and_then(|K| K.get_u32("VerifiedAndReputablePolicyState")).ok())
}

pub fn is_on() -> bool {
	state() == State::On
}

#[cfg(test)]
mod tests {
	use super::{State, state_from};

	#[test]
	fn the_policy_value_means_off_on_or_evaluation() {

		assert_eq!(state_from(Some(0)), State::Off);
		assert_eq!(state_from(Some(1)), State::On);
		assert_eq!(state_from(Some(2)), State::Evaluation, "evaluation mode blocks nothing: no warning");
		assert_eq!(state_from(None), State::Unknown);
		assert_eq!(state_from(Some(7)), State::Unknown);

	}

	#[test]
	fn only_the_enforcing_state_is_a_block() {
		assert!(state_from(Some(1)) == State::On && state_from(Some(2)) != State::On && state_from(Some(0)) != State::On);
	}
}
