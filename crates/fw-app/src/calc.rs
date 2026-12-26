pub fn answer(Query: &str) -> Option<String> {

	let Query = Query.trim();
	if Query.len() > 100usize || !Query.bytes().all(|B| B.is_ascii_digit() || b" .,+-*/()".contains(&B)) {
		return None;
	}
	let mut P = Parser { rest: Query.as_bytes(), operations: 0 };
	let V = P.sum()?;
	if P.peek().is_some() || P.operations == 0 {
		return None;
	}
	write(V, Query.contains(','))

}

struct Parser<'a> {
	rest: &'a [u8],
	operations: u32,
}

impl Parser<'_> {
	fn peek(&mut self) -> Option<u8> {

		while let [b' ', Rest @ ..] = self.rest {
			self.rest = Rest;
		}
		self.rest.first().copied()

	}

	fn take(&mut self) {
		self.rest = &self.rest[1..];
	}

	fn sum(&mut self) -> Option<f64> {

		let mut V = self.product()?;
		while let Some(Op @ (b'+' | b'-')) = self.peek() {
			self.take();
			self.operations += 1;
			let mut W = self.product()?;
			if Op == b'-' {
				W = -W;
			}
			let R = V + W;
			V = if R.abs() < 1e-12 * V.abs().max(W.abs()) { 0.0 } else { R };
		}
		Some(V)

	}

	fn product(&mut self) -> Option<f64> {

		let mut V = self.value()?;
		while let Some(Op @ (b'*' | b'/')) = self.peek() {
			self.take();
			self.operations += 1;
			let W = self.value()?;
			if Op == b'*' {
				V *= W;
			} else if W == 0.0 {
				return None;
			} else {
				V /= W;
			}
		}
		Some(V)

	}

	fn value(&mut self) -> Option<f64> {
		match self.peek()? {
			b'+' => {
				self.take();
				self.value()
			}
			b'-' => {
				self.take();
				self.value().map(|V| -V)
			}
			b'(' => {
				self.take();
				let V = self.sum()?;
				if self.peek() != Some(b')') {
					return None;
				}
				self.take();
				Some(V)
			}
			_ => {
				let Len = self.rest.iter().take_while(|B| B.is_ascii_digit() || matches!(B, b'.' | b',')).count();
				let (Number, Rest) = self.rest.split_at(Len);
				self.rest = Rest;
				std::str::from_utf8(Number).ok()?.replace(',', ".").parse().ok()
			}
		}
	}
}

fn write(V: f64, Comma: bool) -> Option<String> {

	if !V.is_finite() || V.abs() >= 1e15 {
		return None;
	}
	if V == 0.0 {
		return Some("0".to_string());
	}
	let Decimals = (11 - V.abs().log10().floor() as i32).clamp(0, 30) as usize;
	let mut S = format!("{V:.Decimals$}");
	if S.contains('.') {
		S.truncate(S.trim_end_matches('0').trim_end_matches('.').len());
	}
	Some(if Comma { S.replace('.', ",") } else { S })

}

#[cfg(test)]
mod tests {
	use super::answer;

	#[test]
	fn calculations() {
		for (Query, Expected) in [
			("2+2*3", "8"),
			("(2+2)*3", "12"),
			(" 10 / 4 ", "2.5"),
			("10-2-3", "5"),
			("100/10/5", "2"),
			("-3+5", "2"),
			("2*-3", "-6"),
			("2--3", "5"),
			("((1+2))*(3+4)", "21"),
			("1,5+1", "2,5"),
			(".5+1", "1.5"),
			("0.1+0.2", "0.3"),
			("0.1+0.2-0.3", "0"),
			("5-5", "0"),
			("1/3", "0.333333333333"),
			("100000*100000", "10000000000"),
			("1/10000000", "0.0000001"),
		] {
			assert_eq!(answer(Query).as_deref(), Some(Expected), "{Query}");
		}
	}

	#[test]
	fn what_is_not_a_calculation_has_no_answer() {

		for Query in ["", "42", "-5", "(5)", "3,5", "2+", "*2", "(2+3", "2+3)", "()", "2 3", "2(3)", "2**3", "1.000,5+1", "1/0", "1/(1-1)", "10000000000*10000000", "notepad", "7-zip", "*.psd"] {
			assert_eq!(answer(Query), None, "{Query}");
		}
		assert_eq!(answer(&"(".repeat(10_000)), None);

	}
}
