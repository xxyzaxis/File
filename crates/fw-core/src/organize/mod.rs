macro_rules! T {
	($s:literal) => {
		$s
	};
}

pub mod plan;
pub mod rule;
pub mod safety;
pub mod store;
pub mod summary;

pub use plan::{Dest, Plan, PlanContext, SkipReason, Skipped, Step, Unusable, numbered_name, plan, preview_dest};
pub use rule::{Action, Cmp, Condition, FileFact, FileKind, Join, NameOp, Rule, RuleProblem, TEMPLATE_VARS, TimeField};
pub use safety::{ProtectedPaths, Refusal, is_partial_download};
pub use store::{LoadOutcome, RulesFile};
