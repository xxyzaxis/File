use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

pub static WAKE: AtomicIsize = AtomicIsize::new(0);
pub static ENDING: AtomicBool = AtomicBool::new(false);

pub fn ending() -> bool {
	ENDING.load(Ordering::SeqCst)
}
