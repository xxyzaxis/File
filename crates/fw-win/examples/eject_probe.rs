fn main() {

	let Letter = std::env::args().nth(1).and_then(|A| A.chars().next()).unwrap_or('C');
	println!("{}", fw_win::device_eject::describe(Letter));

}
