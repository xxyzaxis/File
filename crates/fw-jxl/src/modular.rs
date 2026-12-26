use crate::ans::{Codes, Token, build_codes};
use crate::bits::BitWriter;

pub const PRED_ZERO: u8 = 0;
pub const PRED_WEST: u8 = 1;
pub const PRED_NORTH: u8 = 2;
pub const PRED_GRADIENT: u8 = 5;

pub enum T {
	Leaf(u8),
	Split(u8, i32, Box<T>, Box<T>),
}

#[derive(Clone, Copy, Debug)]
pub enum Node {
	Split { prop: u8, val: i32, left: u32, right: u32 },
	Leaf { pred: u8, id: u32 },
}

pub struct Tree {
	pub nodes: Vec<Node>,
	pub num_leaves: usize,
	simple: bool,
}

impl Tree {
	pub fn new(t: T) -> Tree {

		let mut Nodes: Vec<Node> = Vec::new();
		let mut Queue: std::collections::VecDeque<(T, usize)> = std::collections::VecDeque::new();
		Queue.push_back((t, 0));
		Nodes.push(Node::Leaf { pred: 0, id: 0 });
		let mut Leaves = 0;
		while let Some((t, At)) = Queue.pop_front() {
			match t {
				T::Leaf(Pred) => {
					Nodes[At] = Node::Leaf { pred: Pred, id: Leaves };
					Leaves += 1;
				}
				T::Split(Prop, Val, L, R) => {
					let Left = Nodes.len() as u32;
					Nodes.push(Node::Leaf { pred: 0, id: 0 });
					Nodes.push(Node::Leaf { pred: 0, id: 0 });
					Nodes[At] = Node::Split { prop: Prop, val: Val, left: Left, right: Left + 1 };
					Queue.push_back((*L, Left as usize));
					Queue.push_back((*R, Left as usize + 1));
				}
			}
		}
		let Simple = !Nodes.iter().any(|N| matches!(N, Node::Split { prop: Prop, .. } if *Prop >= 3));
		Tree { nodes: Nodes, num_leaves: Leaves as usize, simple: Simple }

	}

	#[inline]
	fn walk(&self, Props: &[i32; 16]) -> (u8, u32) {

		let mut At = 0;
		loop {
			match self.nodes[At] {
				Node::Split { prop: Prop, val: Val, left: Left, right: Right } => {
					At = if Props[Prop as usize] > Val { Left as usize } else { Right as usize };
				}
				Node::Leaf { pred: Pred, id: Id } => return (Pred, Id),
			}
		}

	}

	pub fn leaf_of(&self, Stream: u32, Channel: u32) -> (u8, u32) {

		let mut Props = [0i32; 16];
		Props[0] = Channel as i32;
		Props[1] = Stream as i32;
		self.walk(&Props)

	}

	pub fn write(&self, Bw: &mut BitWriter) {

		let mut Toks = Vec::new();
		for N in &self.nodes {
			match *N {
				Node::Split { prop: Prop, val: Val, .. } => {
					Toks.push(Token { ctx: 1, val: Prop as u32 + 1 });
					Toks.push(Token { ctx: 0, val: pack_signed(Val) });
				}
				Node::Leaf { pred: Pred, .. } => {
					Toks.push(Token { ctx: 1, val: 0 });
					Toks.push(Token { ctx: 2, val: Pred as u32 });
					Toks.push(Token { ctx: 3, val: 0 });
					Toks.push(Token { ctx: 4, val: 0 });
					Toks.push(Token { ctx: 5, val: 0 });
				}
			}
		}
		let Codes = build_codes(6, &[&Toks]);
		Codes.write_header(Bw);
		Codes.write_stream(Bw, &Toks);

	}
}

#[inline(always)]
pub fn pack_signed(V: i32) -> u32 {
	((V << 1) ^ (V >> 31)) as u32
}

pub struct Chan {
	pub w: usize,
	pub h: usize,
	pub data: Vec<i32>,
}

fn clamped_gradient(L: i32, t: i32, Tl: i32) -> i32 {

	let (L, t, Tl) = (L as i64, t as i64, Tl as i64);
	let Min = L.min(t);
	let Max = L.max(t);
	let G = L + t - Tl;
	(if Tl < Min { Max } else if Tl > Max { Min } else { G }) as i32

}

pub fn encode_channels(Chans: &[Chan], Stream: u32, Tree: &Tree, Out: &mut Vec<Token>) {
	for (Ci, Ch) in Chans.iter().enumerate() {
		let (W, H) = (Ch.w, Ch.h);
		let mut Props = [0i32; 16];
		Props[0] = Ci as i32;
		Props[1] = Stream as i32;
		for Y in 0..H {
			let Row = &Ch.data[Y * W..(Y + 1) * W];
			let TopRow = if Y > 0 { Some(&Ch.data[(Y - 1) * W..Y * W]) } else { None };
			let ToptopRow = if Y > 1 { Some(&Ch.data[(Y - 2) * W..(Y - 1) * W]) } else { None };
			if Tree.simple {
				Props[2] = Y as i32;
				let (Pred, Id) = Tree.walk(&Props);
				if Pred == PRED_GRADIENT {
					gradient_row(&Ch.data, W, Y, Id, Out);
					continue;
				}
			}
			for X in 0..W {
				let Left = if X > 0 {
					Row[X - 1]
				} else if let Some(t) = TopRow {
					t[0]
				} else {
					0
				};
				let Top = TopRow.map_or(Left, |t| t[X]);
				let Topleft = if X > 0 && Y > 0 { TopRow.unwrap()[X - 1] } else { Left };
				let Topright = if X + 1 < W && Y > 0 { TopRow.unwrap()[X + 1] } else { Top };
				let Leftleft = if X > 1 { Row[X - 2] } else { Left };
				let Toptop = ToptopRow.map_or(Top, |t| t[X]);
				Props[2] = Y as i32;
				Props[3] = X as i32;
				Props[4] = Top.wrapping_abs();
				Props[5] = Left.wrapping_abs();
				Props[6] = Top;
				Props[7] = Left;
				Props[9] = Left.wrapping_add(Top).wrapping_sub(Topleft);
				Props[10] = Left.wrapping_sub(Topleft);
				Props[11] = Topleft.wrapping_sub(Top);
				Props[12] = Top.wrapping_sub(Topright);
				Props[13] = Top.wrapping_sub(Toptop);
				Props[14] = Left.wrapping_sub(Leftleft);
				let (Pred, Id) = Tree.walk(&Props);
				let Guess = match Pred {
					PRED_ZERO => 0,
					PRED_WEST => Left,
					PRED_NORTH => Top,
					PRED_GRADIENT => clamped_gradient(Left, Top, Topleft),
					_ => panic!("predictor {Pred} not implemented"),
				};
				Out.push(Token { ctx: Id, val: pack_signed(Row[X].wrapping_sub(Guess)) });
			}
		}
	}
}

pub fn encode_gradient(Ch: &Chan, Pred: u8, Id: u32, Out: &mut Vec<Token>) {

	assert_eq!(Pred, PRED_GRADIENT);
	let (W, H) = (Ch.w, Ch.h);
	Out.reserve(W * H);
	for Y in 0..H {
		gradient_row(&Ch.data, W, Y, Id, Out);
	}

}

fn gradient_row(Data: &[i32], W: usize, Y: usize, Id: u32, Out: &mut Vec<Token>) {

	let Row = &Data[Y * W..(Y + 1) * W];
	if Y == 0 {
		let mut Left = 0;
		for &V in Row {
			Out.push(Token { ctx: Id, val: pack_signed(V.wrapping_sub(Left)) });
			Left = V;
		}
		return;
	}
	let Top = &Data[(Y - 1) * W..Y * W];
	Out.push(Token { ctx: Id, val: pack_signed(Row[0].wrapping_sub(Top[0])) });
	for X in 1..W {
		let Guess = clamped_gradient(Row[X - 1], Top[X], Top[X - 1]);
		Out.push(Token { ctx: Id, val: pack_signed(Row[X].wrapping_sub(Guess)) });
	}

}

pub fn write_stream_header(Bw: &mut BitWriter) {

	Bw.put(1, 1);
	Bw.put(1, 1);
	Bw.put(0, 2);

}

pub fn write_stream(Bw: &mut BitWriter, Codes: &Codes, Tokens: &[Token]) {

	write_stream_header(Bw);
	Codes.write_stream(Bw, Tokens);

}
