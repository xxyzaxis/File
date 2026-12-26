pub fn trim_working_set() {

	use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
	let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuMemory {
	pub dedicated: u64,
	pub shared: u64,
}

impl GpuMemory {
	fn add(&mut self, Other: GpuMemory) {

		self.dedicated += Other.dedicated;
		self.shared += Other.shared;

	}
}

pub fn gpu_memory() -> Option<GpuMemory> {

	use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1};
	use windows::core::Interface;
	unsafe {
		let Factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
		let mut Total = GpuMemory::default();
		let mut Asked = false;
		for I in 0.. {
			let Ok(Adapter) = Factory.EnumAdapters1(I) else { break };
			let Ok(Adapter) = Adapter.cast::<IDXGIAdapter3>() else { continue };
			let mut One = GpuMemory::default();
			for (Group, Slot) in [(DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut One.dedicated), (DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut One.shared)] {
				let mut Info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
				if Adapter.QueryVideoMemoryInfo(0, Group, &mut Info).is_ok() {
					*Slot = Info.CurrentUsage;
					Asked = true;
				}
			}
			Total.add(One);
		}
		Asked.then_some(Total)
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn adapters_add_up() {

		let mut Total = GpuMemory { dedicated: 10, shared: 1 };
		Total.add(GpuMemory { dedicated: 32, shared: 2 });
		assert_eq!(Total, GpuMemory { dedicated: 42, shared: 3 });

	}
}
