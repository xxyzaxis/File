fn main() {

	let Letter = std::env::args().nth(1).and_then(|A| A.chars().next()).unwrap_or('C');
	let (Lines, Closed) = fw_win::holders::all_handles_on(Letter);
	println!("{} handle(s) on {}: in the processes that could be looked into", Lines.len(), Letter.to_ascii_uppercase());
	for L in &Lines {
		println!("  {L}");
	}
	println!("{} process(es) could not be looked into:", Closed.len());
	println!("  {}", Closed.join(", "));

}
