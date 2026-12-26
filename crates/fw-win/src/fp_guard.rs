pub fn install() {
	#[cfg(target_arch = "x86_64")]
	imp::install();
}

pub fn taken_away() -> u32 {

	#[cfg(target_arch = "x86_64")]
	{
		imp::HITS.load(std::sync::atomic::Ordering::Relaxed)
	}
	#[cfg(not(target_arch = "x86_64"))]
	{
		0
	}

}

pub fn is_float_exception(Code: u32) -> bool {
	matches!(Code, 0xC000_008D..=0xC000_0093 | 0xC000_02B4 | 0xC000_02B5)
}

pub fn masked_csr(Csr: u32) -> u32 {
	(Csr | 0x1F80) & !0x3F
}

pub fn masked_x87(Control: u16, Status: u16) -> (u16, u16) {
	(Control | 0x3F, Status & !0x80FF)
}

#[cfg(target_arch = "x86_64")]
mod imp {
	use std::sync::Once;
	use std::sync::atomic::{AtomicU32, Ordering};

	use windows::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, EXCEPTION_POINTERS};

	pub(super) static HITS: AtomicU32 = AtomicU32::new(0);

	pub(super) fn install() {

		static ONCE: Once = Once::new();
		ONCE.call_once(|| {
			let Handle = unsafe { AddVectoredExceptionHandler(1, Some(handler)) };
			if Handle.is_null() {
				log::warn!("fp guard: the handler could not be installed; a floating-point exception switched on by other code would end the program");
			}
		});

	}

	unsafe extern "system" fn handler(Info: *mut EXCEPTION_POINTERS) -> i32 {
		unsafe {
			let Some(Info) = Info.as_ref() else { return 0i32 };
			let (Some(Record), Some(Ctx)) = (Info.ExceptionRecord.as_ref(), Info.ContextRecord.as_mut()) else { return 0i32 };
			let Code = Record.ExceptionCode.0 as u32;
			if !super::is_float_exception(Code) {
				return 0i32;
			}
			let Before = (Ctx.MxCsr, Ctx.Anonymous.FltSave.MxCsr, Ctx.Anonymous.FltSave.ControlWord, Ctx.Anonymous.FltSave.StatusWord);
			Ctx.MxCsr = super::masked_csr(Ctx.MxCsr);
			Ctx.Anonymous.FltSave.MxCsr = super::masked_csr(Ctx.Anonymous.FltSave.MxCsr);
			let (Control, Status) = super::masked_x87(Ctx.Anonymous.FltSave.ControlWord, Ctx.Anonymous.FltSave.StatusWord);
			Ctx.Anonymous.FltSave.ControlWord = Control;
			Ctx.Anonymous.FltSave.StatusWord = Status;
			let After = (Ctx.MxCsr, Ctx.Anonymous.FltSave.MxCsr, Ctx.Anonymous.FltSave.ControlWord, Ctx.Anonymous.FltSave.StatusWord);
			if Before == After {
				return 0i32;
			}
			if HITS.fetch_add(1, Ordering::Relaxed) == 0 {
				let Address = Record.ExceptionAddress as usize;
				let _ = std::thread::Builder::new().name("fp guard note".into()).spawn(move || {
					log::warn!(
						"fp guard: other code loaded into this program switched floating-point exceptions on (exception {Code:#x} at {Address:#x}); switched off again for that thread, the program goes on"
					);
				});
			}
			(-1i32)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{is_float_exception, masked_csr, masked_x87};

	#[test]
	fn only_the_floating_point_codes_are_taken() {

		assert!(is_float_exception(0xC000_0090), "invalid operation: the reported crash");
		assert!(is_float_exception(0xC000_008E) && is_float_exception(0xC000_0093) && is_float_exception(0xC000_02B4) && is_float_exception(0xC000_02B5));
		assert!(!is_float_exception(0xC000_0005), "an access violation is a real fault");
		assert!(!is_float_exception(0xC000_00FD) && !is_float_exception(0xC000_0094), "a stack overflow and an integer division by zero too");

	}

	#[test]
	fn masking_keeps_the_rounding_and_clears_the_marks() {

		assert_eq!(masked_csr(0x1F80), 0x1F80);
		assert_eq!(masked_csr(0x1D00 | 0x6000 | 0x01), 0x1F80 | 0x6000, "the invalid-operation mask is back, its mark is gone, the rounding stays");
		assert_eq!(masked_x87(0x0372, 0x8081), (0x037F, 0x0000));

	}

	#[cfg(target_arch = "x86_64")]
	#[test]
	fn a_calculation_under_switched_on_exceptions_goes_on_as_not_a_number() {

		fn csr() -> u32 {

			let mut V = 0u32;
			unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut V, options(nostack)) };
			V

		}
		super::install();
		let Before = super::taken_away();
		let Unmasked: u32 = csr() & !0x1F80;
		unsafe { core::arch::asm!("ldmxcsr [{}]", in(reg) &Unmasked, options(nostack, readonly)) };
		let Nan = std::hint::black_box(0.0f64) / std::hint::black_box(0.0f64);
		let Root = std::hint::black_box(-1.0f32).sqrt();
		assert!(Nan.is_nan() && Root.is_nan());
		assert_eq!(csr() & 0x1F80, 0x1F80, "the thread has its masks back");
		assert!(super::taken_away() > Before);

	}
}
