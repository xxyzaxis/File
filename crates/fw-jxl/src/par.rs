use std::sync::atomic::{AtomicUsize, Ordering};

pub fn par_map<T: Send>(N: usize, Threads: usize, F: impl Fn(usize) -> T + Sync) -> Vec<T> {

	let Threads = Threads.min(N);
	if Threads <= 1 {
		return (0..N).map(F).collect();
	}
	let Next = AtomicUsize::new(0);
	let Parts: Vec<Vec<(usize, T)>> = std::thread::scope(|S| {
		let Handles: Vec<_> = (0..Threads)
			.map(|_| {
				S.spawn(|| {
					let mut Mine = Vec::new();
					loop {
						let I = Next.fetch_add(1, Ordering::Relaxed);
						if I >= N {
							break;
						}
						Mine.push((I, F(I)));
					}
					Mine
				})
			})
			.collect();
		Handles.into_iter().map(|H| H.join().expect("an encoder thread panicked")).collect()
	});
	let mut Out: Vec<Option<T>> = (0..N).map(|_| None).collect();
	for (I, V) in Parts.into_iter().flatten() {
		Out[I] = Some(V);
	}
	Out.into_iter().map(|V| V.unwrap()).collect()

}

pub fn thread_count(Asked: usize, Pixels: usize) -> usize {
	if Asked > 0 {
		Asked
	} else if Pixels < 400_000 {
		1
	} else {
		std::thread::available_parallelism().map_or(1, |N| N.get())
	}
}
