use std::path::{Component, Path, Prefix};

use super::{Kind, duration_ms};

pub(super) const LINE_LIMIT: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
	Check,
	Copy,
	Image,
	Video,
	Download,
	Info,
	Warning,
	Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
	pub v: u32,
	pub app: String,
	pub title: String,
	pub subtitle: Option<String>,
	pub icon: Icon,
	pub open: Option<String>,
	pub actions: Vec<Action>,
	pub ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
	Open,
	Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
	pub label: String,
	destination: Destination,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Destination {
	Show(String),
	Run(Verb, String),
}

#[derive(serde::Deserialize)]
struct Line {
	v: u32,
	app: String,
	title: String,
	#[serde(default)]
	subtitle: String,
	#[serde(default)]
	icon: String,
	#[serde(default)]
	open: String,
	#[serde(default = "default_ms")]
	ms: i128,
}

fn default_ms() -> i128 {
	duration_ms(Kind::AddOn).into()
}

fn clean(mut S: String) -> String {

	S.retain(|c| !c.is_control());
	S

}

fn words(S: String, Limit: usize) -> Option<String> {

	let clean = clean(S);
	let S = clean.trim();
	if S.is_empty() {
		return None;
	}
	let mut Text: String = S.chars().take(Limit).collect();
	if Text.len() < S.len() {
		Text.pop();
		Text.push('…');
	}
	Some(Text)

}

impl Action {
	fn parse(Value: &serde_json::Value, App: &str) -> Option<Self> {

		let Label = words(Value.get("label")?.as_str()?.to_owned(), 24)?;
		let Target = Value.get("target")?.as_str()?;
		if Target.chars().any(char::is_control) {
			return None;
		}
		let Verb = match Value.get("verb") {
			None => None,
			Some(V) => Some(match V.as_str()? {
				"open" => Verb::Open,
				"copy" => Verb::Copy,
				_ => return None,
			}),
		};
		let Destination = match Value.get("kind")?.as_str()? {
			"show" if selectable(Path::new(Target)) => Destination::Show(Target.to_owned()),
			"run" if sender_address(App, Target) => Destination::Run(Verb?, Target.to_owned()),
			_ => return None,
		};
		Some(Self { label: Label, destination: Destination })

	}

	pub fn target(&self, App: &str, FileOrFolder: impl FnOnce(&Path) -> bool, Installed: impl FnOnce(&str) -> bool) -> Option<Target<'_>> {
		match &self.destination {
			Destination::Show(path) => {
				let path = Path::new(path);
				FileOrFolder(path).then_some(Target::Select(path))
			}
			Destination::Run(Verb, Address) => {
				(sender_address(App, Address) && Installed(App)).then_some(Target::Address(*Verb, Address))
			}
		}
	}
}

pub fn parse(Line: &[u8]) -> Option<Notice> {

	if Line.len() > LINE_LIMIT {
		return None;
	}
	let Json = std::str::from_utf8(Line.strip_suffix(b"\n")?).ok()?;
	if Json.contains('\n') || !Json.trim_start().starts_with('{') {
		return None;
	}
	let Line { v: V, app: App, title: Title, subtitle: Subtitle, icon: Icon, open, ms: Ms } = serde_json::from_str(Json).ok()?;
	if !matches!(V, 1 | 2) || !(1..=32).contains(&App.len()) || !App.bytes().all(|B| B.is_ascii_lowercase() || B.is_ascii_digit() || B == b'-') {
		return None;
	}
	let Actions = if V == 2 {
		#[derive(serde::Deserialize)]
		struct Buttons {
			#[serde(default)]
			actions: Vec<serde_json::Value>,
		}
		let Buttons: Buttons = serde_json::from_str(Json).ok()?;
		Buttons.actions.iter().take(2).filter_map(|a| Action::parse(a, &App)).collect()
	} else {
		Vec::new()
	};
	let Icon = match clean(Icon).as_str() {
		"check" => Icon::Check,
		"copy" => Icon::Copy,
		"image" => Icon::Image,
		"video" => Icon::Video,
		"download" => Icon::Download,
		"warning" => Icon::Warning,
		"error" => Icon::Error,
		_ => Icon::Info,
	};
	let open = clean(open);
	Some(Notice {
		v: V,
		app: App,
		title: words(Title, 80)?,
		subtitle: words(Subtitle, 120),
		icon: Icon,
		open: (!open.is_empty()).then_some(open),
		actions: Actions,
		ms: Ms.clamp(1500, 8000) as u64,
	})

}

#[derive(Debug, PartialEq, Eq)]
pub enum Target<'a> {
	Select(&'a Path),
	Address(Verb, &'a str),
}

fn selectable(path: &Path) -> bool {

	let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
	match prefix.kind() {
		Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
		Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) if path.file_name().is_some() => {}
		_ => return false,
	}
	path.is_absolute() && !path.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().contains(':')))

}

fn sender_address(App: &str, Value: &str) -> bool {
	!Path::new(Value).is_absolute() && Value.split_once(':').is_some_and(|(Scheme, _)| Scheme == App)
}

impl Notice {
	pub fn target(&self, FileOrFolder: impl FnOnce(&Path) -> bool, Installed: impl FnOnce(&str) -> bool) -> Option<Target<'_>> {

		let Value = self.open.as_deref()?;
		let path = Path::new(Value);
		if path.is_absolute() {
			return (selectable(path) && FileOrFolder(path)).then_some(Target::Select(path));
		}
		(sender_address(&self.app, Value) && Installed(&self.app)).then_some(Target::Address(Verb::Open, Value))

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::hyperisland::{Activity, Form, Island};
	use serde_json::{Value, json};

	fn read(Json: &str) -> Option<Notice> {
		parse(format!("{Json}\n").as_bytes())
	}

	fn snip(Actions: Value) -> Notice {
		read(&json!({"v":2, "app":"hypersnip", "title":"Saved", "actions":Actions}).to_string()).unwrap()
	}

	fn copy() -> Value {
		json!({"kind":"run", "verb":"copy", "target":"hypersnip:42", "label":"Copy"})
	}

	fn show() -> Value {
		json!({"kind":"show", "target":r"C:\snips\demo.exe", "label":"Show in folder"})
	}

	#[test]
	fn only_v2_reads_buttons_and_only_the_first_two_slots() {

		for Actions in [json!([copy()]), json!("future")] {
			let N = read(&json!({"v":1, "app":"hypersnip", "title":"ok", "actions":Actions}).to_string()).unwrap();
			assert!(N.actions.is_empty());
		}
		assert!(read(r#"{"v":2,"app":"x","title":"ok"}"#).unwrap().actions.is_empty());
		assert!(snip(json!([])).actions.is_empty());
		assert_eq!(snip(json!([copy()])).actions.len(), 1);
		let Two = snip(json!([copy(), show()]));
		assert_eq!(Two.actions.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(), ["Copy", "Show in folder"]);
		assert_eq!(snip(json!([copy(), show(), copy()])), Two);
		assert_eq!(snip(json!([false, copy(), show()])), snip(json!([copy()])));

	}

	#[test]
	fn button_labels_count_letters_including_the_ellipsis() {
		for (Len, Expected) in [(24, "ş".repeat(24)), (25, format!("{}…", "ş".repeat(23)))] {
			let mut a = copy();
			a["label"] = json!(format!(" \n{}\t\u{7f} ", "ş".repeat(Len)));
			let N = snip(json!([a]));
			assert_eq!(N.actions[0].label, Expected);
		}
	}

	#[test]
	fn a_bad_button_drops_alone_in_either_slot() {

		let Good = snip(json!([copy()]));
		let Check = |Bad: Value| {
			assert_eq!(snip(json!([Bad, copy()])), Good, "{Bad}");
			assert_eq!(snip(json!([copy(), Bad])), Good, "{Bad}");
		};
		for Bad in [json!(null), json!(42), json!(["Copy","run","hypersnip:42","copy"]), json!({})] {
			Check(Bad);
		}
		for Field in ["kind", "label", "target", "verb"] {
			let mut Bad = copy();
			Bad.as_object_mut().unwrap().remove(Field);
			Check(Bad);
		}
		for (Field, Value) in [
			("kind", json!("exec")), ("label", json!(42)), ("label", json!(" \n\t ")),
			("verb", json!("delete")), ("verb", json!("--copy")), ("verb", json!(null)),
			("target", json!("other:42")), ("target", json!("hypersnip-other:42")),
			("target", json!("hypersnip")), ("target", json!(r"C:\snips\demo.exe")),
		] {
			let mut Bad = copy();
			Bad[Field] = Value;
			Check(Bad);
		}
		for Target in ["", "demo.exe", r"C:demo.exe", r"\\.\pipe\demo", r"C:\x:stream", "hypersnip:42"] {
			let mut Bad = show();
			Bad["target"] = json!(Target);
			Check(Bad);
		}

	}

	#[test]
	fn check_the_file_and_the_installed_sender_independently() {

		let N = snip(json!([copy(), show()]));
		let File = Path::new(r"C:\snips\demo.exe");
		let Select = &N.actions[1];
		assert_eq!(Select.target(&N.app, |p| p == File, |_| panic!()), Some(Target::Select(File)));
		assert_eq!(Select.target(&N.app, |_| false, |_| panic!()), None);
		for (Name, Verb) in [("copy", Verb::Copy), ("open", Verb::Open)] {
			let mut Run = copy();
			Run["verb"] = json!(Name);
			let N = snip(json!([Run, show()]));
			let Run = &N.actions[0];
			assert_eq!(Run.target(&N.app, |_| panic!(), |id| id == "hypersnip"), Some(Target::Address(Verb, "hypersnip:42")));
			assert_eq!(Run.target(&N.app, |_| panic!(), |_| false), None);
			assert_eq!(Run.target("other", |_| panic!(), |_| panic!()), None);
			for (Exists, Installed, Label) in [(false, true, "Copy"), (true, false, "Show in folder")] {
				let mut Actions = N.actions.clone();
				Actions.retain(|a| a.target(&N.app, |_| Exists, |_| Installed).is_some());
				assert_eq!(Actions.len(), 1);
				assert_eq!(Actions[0].label, Label);
			}
		}

	}

	#[test]
	fn late_buttons_keep_their_order_and_cannot_restore_a_dismissed_notice() {

		let mut island = Island::new();
		let mut N = snip(json!([copy(), show()]));
		let Actions = std::mem::take(&mut N.actions);
		island.push(Activity::Brightness { level: 0.5 }, 0);
		island.push(Activity::AddOn(N.clone()), 10);
		assert!(island.add_notice_action(1, Actions[1].clone()));
		assert!(island.add_notice_action(0, Actions[0].clone()));
		N.actions = Actions.clone();
		assert_eq!(island.compact(), Some(&Activity::AddOn(N)));
		island.dismiss_notice(100);
		assert_eq!(island.compact(), Some(&Activity::Brightness { level: 0.5 }));
		assert_eq!(island.next_deadline(), Some(1500));
		assert!(!island.add_notice_action(0, Actions[0].clone()));

	}

	#[test]
	fn hover_only_holds_the_v2_notice_and_leaving_restarts_its_own_time() {

		let mut island = Island::new();
		island.push(Activity::Brightness { level: 0.5 }, 0);
		let mut N = snip(json!([copy()]));
		N.ms = 2200;
		island.push(Activity::AddOn(N), 10);
		island.hover_notice(true, 100);
		assert_eq!(island.next_deadline(), Some(1500));
		assert!(island.tick(5000));
		assert_eq!(island.form(), Form::Compact);
		assert_eq!(island.next_deadline(), Some(100 + super::super::MAX_HOVER_MS), "held, but not for ever");
		island.hover_notice(false, 6000);
		assert_eq!(island.next_deadline(), Some(8200));
		assert!(island.tick(8200));
		let V1 = read(r#"{"v":1,"app":"x","title":"ok"}"#).unwrap();
		island.push(Activity::AddOn(V1), 9000);
		island.hover_notice(true, 9100);
		assert_eq!(island.next_deadline(), Some(13000));

	}

	#[test]
	fn a_pointer_that_left_unheard_does_not_hold_the_notice_for_ever() {

		let mut island = Island::new();
		let mut N = snip(json!([copy()]));
		N.ms = 2000;
		island.push(Activity::AddOn(N), 0);
		island.hover_notice(true, 500);
		assert!(island.notice_hovered());
		let Held = 500 + super::super::MAX_HOVER_MS;
		assert!(!island.tick(Held - 1));
		island.tick(Held);
		assert!(!island.notice_hovered());
		assert_eq!(island.next_deadline(), Some(Held + 2000));
		assert!(island.tick(Held + 2000));
		assert_eq!(island.compact(), None);

	}

	#[test]
	fn a_snip_and_the_defaults() {

		let N = read(r#"{"v":1,"app":"hypersnip","title":" GIF copied and saved ","subtitle":"file.gif","icon":"check","open":"C:\\file.gif","ms":5300,"future":[1]}"#).unwrap();
		assert_eq!(N, Notice {
			v: 1, actions: vec![],
			app: "hypersnip".into(), title: "GIF copied and saved".into(), subtitle: Some("file.gif".into()),
			icon: Icon::Check, open: Some(r"C:\file.gif".into()), ms: 5300,
		});
		let N = read(r#"{"v":1,"app":"test-2","title":"ok"}"#).unwrap();
		assert_eq!((N.ms, N.icon, N.subtitle, N.open), (4000, Icon::Info, None, None));

	}

	#[test]
	fn trim_strip_controls_and_count_letters_including_the_ellipsis() {

		let N = read(r#"{"v":1,"app":"x","title":" \nA\u0000B\t ","subtitle":"a\rb","icon":"new","open":"x:\u007f1","ms":-10}"#).unwrap();
		assert_eq!((N.title.as_str(), N.subtitle.as_deref(), N.open.as_deref(), N.icon, N.ms), ("AB", Some("ab"), Some("x:1"), Icon::Info, 1500));
		for Extra in [0, 1] {
			let Json = serde_json::json!({"v":1, "app":"x".repeat(32), "title":"ş".repeat(80 + Extra), "subtitle":"🦀".repeat(120 + Extra), "ms":9000});
			let N = read(&Json.to_string()).unwrap();
			let Sub = N.subtitle.unwrap();
			assert_eq!((N.title.chars().count(), Sub.chars().count(), N.ms), (80, 120, 8000));
			assert_eq!((N.title.ends_with('…'), Sub.ends_with('…')), (Extra == 1, Extra == 1));
		}

	}

	#[test]
	fn only_one_supported_line_with_an_id_and_words() {

		for Bad in [
			r#"[1,"x","ok"]"#,
			r#"{"app":"x","title":"ok"}"#, r#"{"v":3,"app":"x","title":"ok"}"#,
			r#"{"v":2,"app":"x","title":"ok","actions":{}}"#,
			r#"{"v":1,"title":"ok"}"#, r#"{"v":1,"app":"x"}"#, r#"{"v":1,"app":"x","title":" \n "}"#,
			r#"{"v":1,"app":"x","title":"ok","ms":"4"}"#, r#"{"v":1,"app":"x","title":"ok","open":1}"#,
			r#"{"v":1,"app":"x","title":"ok","subtitle":[]}"#, r#"{"v":1,"app":"x","title":"ok","icon":false}"#,
		] {
			assert!(read(Bad).is_none(), "{Bad}");
		}
		for App in ["", "Caps", "a.b", "a_b", "a b", "é", &"x".repeat(33)] {
			assert!(read(&serde_json::json!({"v":1, "app":App, "title":"ok"}).to_string()).is_none());
		}
		let Json = r#"{"v":1,"app":"x","title":"ok"}"#;
		assert!(parse(Json.as_bytes()).is_none());
		assert!(parse(b"\xff\n").is_none());
		assert!(read(&format!("{Json}\n{Json}")).is_none());
		assert!(read(&format!("{Json:<4095}")).is_some());
		assert!(read(&format!("{Json:<4096}")).is_none());

	}

	#[test]
	fn only_select_an_existing_path_or_address_the_installed_sender() {

		let mut N = read(r#"{"v":1,"app":"hypersnip","title":"ok"}"#).unwrap();
		let path = r"C:\snips\demo.exe";
		N.open = Some(path.into());
		assert_eq!(N.target(|p| p == Path::new(path), |_| false), Some(Target::Select(Path::new(path))));
		assert_eq!(N.target(|_| false, |_| true), None);
		N.open = Some("hypersnip:history".into());
		assert_eq!(N.target(|_| false, |id| id == "hypersnip"), Some(Target::Address(Verb::Open, "hypersnip:history")));
		assert_eq!(N.target(|_| true, |_| false), None);
		for Other in ["other:history", "hypersnip-other:1", r"snips\demo.exe", r"C:demo.exe"] {
			N.open = Some(Other.into());
			assert_eq!(N.target(|_| true, |_| true), None);
		}

	}

	#[test]
	fn drive_roots_and_items_in_shares_have_a_place_but_devices_and_share_roots_do_not() {

		let mut N = read(r#"{"v":1,"app":"hypersnip","title":"ok"}"#).unwrap();
		for path in [r"D:\", r"C:\snips\", r"\\host\share\file.cmd", r"\\?\C:\snips\file.gif"] {
			N.open = Some(path.into());
			assert_eq!(N.target(|_| true, |_| panic!()), Some(Target::Select(Path::new(path))));
		}
		for path in [r"\\host\share", r"\\host\share\", r"\\.\pipe\test", r"\\?\GLOBALROOT\Device\test", r"C:\a:stream"] {
			N.open = Some(path.into());
			assert_eq!(N.target(|_| panic!(), |_| panic!()), None);
		}

	}

	#[test]
	fn one_notice_at_a_time_and_its_own_time_again_after_expansion() {

		let mut island = Island::new();
		let mut N = read(r#"{"v":1,"app":"x","title":"a","ms":6250}"#).unwrap();
		island.push(Activity::AddOn(N.clone()), 0);
		N.title = "b".into();
		island.push(Activity::AddOn(N.clone()), 100);
		assert_eq!(island.compact(), Some(&Activity::AddOn(N.clone())));
		assert_eq!(island.next_deadline(), Some(6350));
		N.app = "y".into();
		island.push(Activity::AddOn(N), 200);
		assert_eq!(island.form(), Form::Compact);
		island.expand();
		island.collapse(9000);
		assert!(!island.tick(15249));
		assert!(island.tick(15250));

	}
}
