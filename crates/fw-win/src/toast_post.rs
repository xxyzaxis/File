use std::collections::HashMap;
use std::sync::Mutex;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, IInspectable, Interface};

static LIVE: Mutex<Option<HashMap<String, ToastNotification>>> = Mutex::new(None);

pub struct Button {
	pub label: String,
	pub argument: String,
}

pub struct Toast<'a> {
	pub tag: &'a str,
	pub title: &'a str,
	pub lines: &'a [&'a str],
	pub launch: &'a str,
	pub buttons: &'a [Button],
	pub stays: bool,
}

pub fn show(AppId: &str, Toast: &Toast, OnActivate: impl Fn(String) + Send + Sync + 'static) -> windows::core::Result<()> {
	std::thread::scope(|Scope| {
		Scope
			.spawn(|| {
				unsafe {
					let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
				}
				show_here(AppId, Toast, OnActivate)
			})
			.join()
			.unwrap_or_else(|_| Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_UNEXPECTED)))
	})
}

fn show_here(AppId: &str, Toast: &Toast, OnActivate: impl Fn(String) + Send + Sync + 'static) -> windows::core::Result<()> {

	let Notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AppId))?;
	if Notifier.Setting()? != NotificationSetting::Enabled {
		return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED));
	}
	let Doc = XmlDocument::new()?;
	Doc.LoadXml(&HSTRING::from(xml(Toast)))?;
	let N = ToastNotification::CreateToastNotification(&Doc)?;
	N.SetTag(&HSTRING::from(Toast.tag))?;
	N.SetGroup(&HSTRING::from("foldwick"))?;
	N.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, Args| {
		if let Some(Args) = Args.as_ref()
			&& let Ok(Args) = Args.cast::<ToastActivatedEventArgs>()
			&& let Ok(A) = Args.Arguments()
		{
			OnActivate(A.to_string());
		}
		Ok(())
	}))?;
	Notifier.Show(&N)?;
	LIVE.lock().unwrap_or_else(|E| E.into_inner()).get_or_insert_with(HashMap::new).insert(Toast.tag.to_string(), N);
	Ok(())

}

pub fn remove(AppId: &str, Tag: &str) {

	if let Some(Live) = LIVE.lock().unwrap_or_else(|E| E.into_inner()).as_mut() {
		Live.remove(Tag);
	}
	if let Ok(History) = ToastNotificationManager::History() {
		let _ = History.RemoveGroupedTagWithId(&HSTRING::from(Tag), &HSTRING::from("foldwick"), &HSTRING::from(AppId));
	}

}

pub fn xml(T: &Toast) -> String {

	let mut S = String::new();
	S.push_str(&format!(r#"<toast launch="{}""#, escape(T.launch)));
	if T.stays {
		S.push_str(r#" scenario="reminder""#);
	}
	S.push_str(r#"><visual><binding template="ToastGeneric">"#);
	S.push_str(&format!("<text>{}</text>", escape(T.title)));
	for Line in T.lines.iter().take(2) {
		S.push_str(&format!("<text>{}</text>", escape(Line)));
	}
	S.push_str("</binding></visual>");
	if !T.buttons.is_empty() {
		S.push_str("<actions>");
		for B in T.buttons.iter().take(5) {
			S.push_str(&format!(r#"<action content="{}" arguments="{}" activationType="foreground"/>"#, escape(&B.label), escape(&B.argument)));
		}
		S.push_str("</actions>");
	}
	S.push_str("</toast>");
	S

}

pub fn escape(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => Out.push_str("&amp;"),
			'<' => Out.push_str("&lt;"),
			'>' => Out.push_str("&gt;"),
			'"' => Out.push_str("&quot;"),
			'\'' => Out.push_str("&apos;"),
			'\t' => Out.push(C),
			C if C.is_control() => {}
			C => Out.push(C),
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_from_other_machines_cannot_break_out_of_the_xml() {

		let Evil = r#"Mac"/><action content="x" arguments="ferry:yes:1"/><text>"#;
		let T = Toast {
			tag: "q",
			title: Evil,
			lines: &["a & b <c>", "it's"],
			launch: "ferry:open:q",
			buttons: &[Button { label: "Kabul et".into(), argument: "ferry:yes:q".into() }],
			stays: true,
		};
		let X = xml(&T);
		assert_eq!(X.matches("<action ").count(), 1, "{X}");
		assert!(X.contains("Mac&quot;/&gt;&lt;action"), "{X}");
		assert!(X.contains("a &amp; b &lt;c&gt;") && X.contains("it&apos;s"), "{X}");
		assert!(X.contains(r#"scenario="reminder""#));
		let Doc = XmlDocument::new().unwrap();
		Doc.LoadXml(&HSTRING::from(X)).unwrap();

	}

	#[test]
	fn control_characters_are_dropped() {
		assert_eq!(escape("a\u{0}b\u{1b}c\td"), "abc\td");
	}
}
