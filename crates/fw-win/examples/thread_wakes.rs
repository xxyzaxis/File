use std::time::{Duration, Instant};

#[link(name = "ntdll")]
unsafe extern "system" {
	fn NtQuerySystemInformation(class: u32, buf: *mut u8, len: u32, ret: *mut u32) -> i32;
}

fn sample(Pid: u64) -> Vec<(u64, u32)> {

	let mut Buf = vec![0u8; 4 << 20];
	loop {
		let mut Ret = 0u32;
		let St = unsafe { NtQuerySystemInformation(5, Buf.as_mut_ptr(), Buf.len() as u32, &mut Ret) };
		if St == 0xC0000004u32 as i32 {
			Buf = vec![0u8; Ret as usize + (1 << 20)];
			continue;
		}
		assert!(St >= 0, "NtQuerySystemInformation failed: {St:#x}");
		break;
	}
	let Rd32 = |O: usize| u32::from_le_bytes(Buf[O..O + 4].try_into().unwrap());
	let Rd64 = |O: usize| u64::from_le_bytes(Buf[O..O + 8].try_into().unwrap());
	let mut Off = 0usize;
	let mut Out = vec![];
	loop {
		let Next = Rd32(Off) as usize;
		let n = Rd32(Off + 4) as usize;
		if Rd64(Off + 80) == Pid {
			for I in 0..n {
				let T = Off + 256 + I * 80;
				Out.push((Rd64(T + 48), Rd32(T + 64)));
			}
			break;
		}
		if Next == 0 {
			break;
		}
		Off += Next;
	}
	Out

}

fn main() {

	let Pid: u64 = std::env::args().nth(1).expect("pid").parse().unwrap();
	let Secs: f64 = std::env::args().nth(2).and_then(|S| S.parse().ok()).unwrap_or(10.0);
	let (a, T0) = (sample(Pid), Instant::now());
	std::thread::sleep(Duration::from_secs_f64(Secs));
	let (B, El) = (sample(Pid), T0.elapsed().as_secs_f64());
	let mut Rows: Vec<(f64, u64)> = B
		.iter()
		.filter_map(|(Id, C)| a.iter().find(|(I, _)| I == Id).map(|(_, C0)| (C.wrapping_sub(*C0) as f64 / El, *Id)))
		.collect();
	Rows.sort_by(|X, Y| Y.0.total_cmp(&X.0));
	println!("{} threads, {El:.1} s between the two samples; context switches per second, top 12:", Rows.len());
	for (R, Id) in Rows.iter().take(12) {
		println!("{R:>8.1}/s  thread {Id}");
	}

}
