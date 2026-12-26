use super::{Accounts, CloudError, MANAGER, REQUEST, Request, connect, current, program, transfer};
use crate::prompt::{self, Button, Choice, Kind};
use crate::{status_center, t};
use anyhow::{Result, anyhow, bail, ensure};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, AppContext, Window};
use fw_win::fileops::Tracker;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc as sync;
use std::time::{Duration, Instant};

mod field;

fn check_name(Name: &str, Names: &[String]) -> Result<(), &'static str> {

	if !fw_core::hyperdrive::remote_usable(Name) || Name == "RCLONE_ENCRYPT_V0" {
		return Err(t!("hyperdrive adı için harf, rakam, boşluk veya _ - . + @ kullanın. Tek harf, başta tire ve başta veya sonda boşluk geçersizdir."));
	}
	if Names.iter().any(|N| N == Name) {
		return Err(t!("Bu adla bir hyperdrive hesabı zaten var."));
	}
	Ok(())

}

pub(super) fn busy() -> &'static str {
	t!("hyperdrive hesabı ekleniyor. İşlem bitince yeniden deneyin.")
}

fn title() -> &'static str {
	t!("hyperdrive hesabı ekle")
}

pub(crate) fn show(window: &mut Window, Cx: &mut App) {

	let Generation = {
		let State = MANAGER.lock();
		if !matches!(State.accounts, Accounts::Ready(_)) { return; }
		if State.configuring {
			drop(State);
			return prompt::notice(title(), busy().into(), window, Cx);
		}
		State.generation
	};
	let Owner = window.window_handle();
	prompt::show(title(), Some(t!("hyperdrive sağlayıcıları okunuyor…").into()), None, vec![Button::cancel()], window, Cx);
	let Loading = prompt::active_id(Cx);
	Cx.spawn(async move |Cx| {
		let result = Cx.background_spawn(async move {
			current(Generation)?;
			if program().is_none() { return Err(CloudError::NotInstalled); }
			let Client = connect()?;
			current(Generation)?;
			let Bytes = Client.post(Request::Providers, REQUEST)?;
			let Reply = serde_json::from_slice(&Bytes).map_err(|_| CloudError::InvalidReply)?;
			Ok(providers(&Reply))
		}).await;
		let _ = Owner.update(Cx, |_, window, Cx| {
			if Loading.is_none() || prompt::active_id(Cx) != Loading { return; }
			prompt::close(window, Cx);
			if current(Generation).is_err() { return; }
			match result {
				Ok(List) if !List.is_empty() => choose(Generation, List, window, Cx),
				Ok(_) => prompt::notice(title(), t!("Bu hyperdrive sürümünde desteklenen sağlayıcı bulunamadı.").into(), window, Cx),
				Err(_) => prompt::notice(title(), t!("hyperdrive sağlayıcıları okunamadı. Hesapları yenileyip tekrar deneyin.").into(), window, Cx),
			}
		});
	}).detach();

}

struct Reservation;

impl Drop for Reservation {
	fn drop(&mut self) {
		MANAGER.lock().configuring = false;
	}
}

fn start(Generation: u64, Setup: Setup, window: &mut Window, Cx: &mut App) -> Result<(), String> {

	{
		let mut State = MANAGER.lock();
		if State.generation != Generation || !matches!(State.accounts, Accounts::Ready(_)) {
			return Err(t!("hyperdrive hesapları değişti. Hesapları yenileyip tekrar deneyin.").into());
		}
		if State.configuring { return Err(busy().into()); }
		State.configuring = true;
	}
	let reservation = Reservation;
	let (Tx, mut Rx) = mpsc::unbounded::<(Question, sync::Sender<String>)>();
	let Owner = window.window_handle();
	Cx.spawn(async move |Cx| {
		let mut Active = None;
		while let Some((Question, Send)) = Rx.next().await {
			let _ = Owner.update(Cx, |_, window, Cx| {
				if current(Generation).is_err() || prompt::active_id(Cx).is_some() { return; }
				field::ask(Question, false, move |Value, _, _| {
					let _ = Send.send(Value);
					Ok(())
				}, window, Cx);
				Active = prompt::active_id(Cx);
			});
		}
		let _ = Owner.update(Cx, |_, window, Cx| {
			if Active.is_some() && Active == prompt::active_id(Cx) { prompt::close(window, Cx); }
		});
	}).detach();
	let Id = status_center::start_with_id(Cx, format!("{} · {}", title(), Setup.name), move |Tracker| {
		let _reservation = reservation;
		run(Generation, Setup, &Tracker, Tx)
	}, Some(Box::new(|_, Cx| Cx.refresh_windows())));
	status_center::mark_cloud(Cx, Id);
	Ok(())

}

fn uncertain() -> anyhow::Error {
	anyhow!(t!("hyperdrive hesabının eklenip eklenmediği doğrulanamadı. Tekrar denemeden önce hesapları kontrol edin."))
}

fn run(Generation: u64, Setup: Setup, Tracker: &Tracker, Questions: mpsc::UnboundedSender<(Question, sync::Sender<String>)>) -> Result<bool> {

	let Disconnected = || anyhow!(t!("hyperdrive yanıt vermedi"));
	current(Generation).map_err(|_| Disconnected())?;
	ensure!(program().is_some(), "{}", CloudError::NotInstalled.message());
	let Client = connect().map_err(|_| Disconnected())?;
	ensure!(Client.generation == Generation, "{}", Disconnected());
	let Attempt = MANAGER.lock().attempt.clone().ok_or_else(Disconnected)?;

	let Dir = super::data_dir().ok_or_else(Disconnected)?;
	let Lock = std::fs::File::options().create(true).truncate(false).write(true)
		.open(Dir.join("setup.lock")).map_err(|_| Disconnected())?;
	Lock.try_lock().map_err(|_| anyhow!(busy()))?;
	let Names = Client.list_remotes(None).map_err(|_| Disconnected())?;
	if let Err(Message) = check_name(&Setup.name, &Names) {
		MANAGER.lock().publish(Generation, Ok(Names.into()));
		bail!("{}", Message);
	}
	if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
	let result = configure(&Setup, Tracker, |Question| {
		let (Send, Receive) = sync::channel();
		Questions.unbounded_send((Question, Send)).ok()?;
		loop {
			if current(Generation).is_err() || Tracker.cancel.load(Ordering::Relaxed) { return None; }
			match Receive.recv_timeout(Duration::from_millis(200)) {
				Ok(Value) => return Some(Value),
				Err(sync::RecvTimeoutError::Timeout) => {}
				Err(_) => return None,
			}
		}
	}, |Request, Timeout| {
		current(Generation)?;
		match Request {
			Request::Stop(Id) if !Attempt.jobs.lock().remove(&Id) => return Err(CloudError::Disconnected),
			_ => {}
		}
		let Bytes = Client.post(Request, Timeout)?;
		current(Generation)?;
		let Reply: Value = serde_json::from_slice(&Bytes).map_err(|_| CloudError::InvalidReply)?;
		if matches!(Request, Request::Create(_) | Request::Continue(..)) && let Some(Id) = Reply["jobid"].as_u64().filter(|N| *N > 0) {
			Attempt.jobs.lock().insert(Id);
		}
		if let Request::Status(Id) = Request && Reply["finished"] == true && Reply["id"] == Id {
			Attempt.jobs.lock().remove(&Id);
		}
		Ok(Reply)
	}, Instant::now, std::thread::sleep);
	drop(Questions);
	if matches!(result, Ok(false)) && let Some(Retitle) = &Tracker.retitle {
		Retitle(t!("Yeniden denemeden önce hyperdrive hesaplarını kontrol edin.").into());
	}
	let Names = Client.list_remotes(None);
	let Present = Names.as_ref().is_ok_and(|Names| Names.contains(&Setup.name));
	MANAGER.lock().publish(Generation, Names.map(Into::into));
	match result {
		Ok(true) if !Present => Err(uncertain()),
		Other => Other,
	}

}

const CONTROL: Duration = Duration::from_secs(5);
const CONSENT: Duration = Duration::from_secs(300);

fn configure(
	Setup: &Setup, Tracker: &Tracker, mut Ask: impl FnMut(Question) -> Option<String>,
	mut Call: impl FnMut(Request<'_>, Duration) -> Result<Value, CloudError>,
	Now: impl Fn() -> Instant, mut Wait: impl FnMut(Duration),
) -> Result<bool> {

	let mut Answer: Option<(String, String)> = None;
	let mut Browser = false;
	loop {
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let Request = match &Answer {
			None => Request::Create(Setup),
			Some((State, result)) => Request::Continue(Setup, State, result),
		};
		let Note = if Browser { t!("hyperdrive için tarayıcıda oturum açın.") } else { t!("hyperdrive hesabı ayarlanıyor…") };
		(Tracker.on_progress)(0, 0, Some(Note.into()));
		let Some(Output) = submit(Request, Tracker, &mut Call, &Now, &mut Wait)? else { return Ok(false) };
		let Some((State, Question)) = next(&Output)? else { return Ok(true) };
		if Tracker.cancel.load(Ordering::Relaxed) { return Ok(false); }
		let Consent = Question.name == "config_is_local";
		(Tracker.on_progress)(0, 0, Some(t!("hyperdrive yanıtınızı bekliyor…").into()));
		let Some(Value) = Ask(Question) else { return Ok(false) };
		Browser = Consent && Value == "true";
		Answer = Some((State, Value));
	}

}

fn submit(
	Request: Request<'_>, Tracker: &Tracker,
	Call: &mut impl FnMut(Request<'_>, Duration) -> Result<Value, CloudError>,
	Now: &impl Fn() -> Instant, Wait: &mut impl FnMut(Duration),
) -> Result<Option<Value>> {

	let Submitted = Call(Request, REQUEST).map_err(|_| uncertain())?;
	let Id = Submitted["jobid"].as_u64().filter(|N| *N > 0).ok_or_else(uncertain)?;
	let Instance = Submitted["executeId"].as_str();
	let Deadline = Now() + CONSENT;
	let mut Failures = 0;
	let mut Stopping = None;
	loop {
		let Cancel = Tracker.cancel.load(Ordering::Relaxed);
		if Stopping.is_none() && (Cancel || Now() >= Deadline || Failures >= 3) {
			let Stopped = Call(Request::Stop(Id), CONTROL).is_ok_and(|R| R.is_object() && R.get("error").is_none());
			let _ = Call(Request::StopOAuth, CONTROL);
			Stopping = Some((Now() + Duration::from_secs(10), Cancel && Stopped));
		}
		let Reply = Call(Request::Status(Id), CONTROL);
		match Reply.as_ref().ok().and_then(|V| transfer::status(V, Id, Instance)) {
			Some(transfer::State::Finished(true)) => {
				let mut Reply = Reply.map_err(|_| uncertain())?;
				return Ok(Some(Reply["output"].take()));
			}
			Some(transfer::State::Finished(false)) if matches!(Stopping, Some((_, true))) => return Ok(None),
			Some(transfer::State::Finished(false)) => bail!("{}", t!("hyperdrive oturumu açılamadı. Yeniden denemeden önce hesapları kontrol edin.")),
			Some(transfer::State::Running) => Failures = 0,
			None => Failures += 1,
		}
		if Stopping.is_some_and(|(Until, _)| Now() >= Until) { return Err(uncertain()); }
		Wait(Duration::from_millis(500));
	}

}

#[derive(Default)]
struct Question {
	name: String,
	help: String,
	examples: Vec<(String, String)>,
	default: String,
	required: bool,
	exclusive: bool,
	masked: bool,
	retry: bool,
}

impl Question {
	fn valid(&self, Answer: &str) -> bool {

		if Answer.is_empty() { return !self.required && (!self.exclusive || self.default.is_empty()); }
		!self.exclusive || self.examples.iter().any(|(V, _)| V == Answer)

	}
}

fn providers(Reply: &Value) -> Vec<(String, String)> {

	let mut List = Vec::new();
	if Reply.get("error").is_some() { return List; }
	for Item in Reply["providers"].as_array().into_iter().flatten() {
		let Some(Id) = Item["Name"].as_str() else { continue };
		if Id.trim().is_empty() || Id.chars().any(char::is_control) || Id.contains(':')
			|| List.iter().any(|(Key, _)| Key == Id) { continue; }
		let Label = match Id {
			"drive" => "Google Drive",
			"onedrive" => "OneDrive",
			"dropbox" => "Dropbox",
			_ => Item["Description"].as_str().unwrap_or(Id),
		};
		List.push((Id.to_owned(), Label.to_owned()));
	}
	List.sort_by_key(|(Id, Label)| (match Id.as_str() {
		"drive" => 0, "onedrive" => 1, "dropbox" => 2, _ => 3,
	}, Label.to_lowercase()));
	List

}

fn scalar(V: &Value) -> Option<String> {
	match V {
		Value::Bool(_) | Value::Number(_) => Some(V.to_string()),
		Value::String(S) => Some(S.clone()),
		_ => None,
	}
}

fn next(Output: &Value) -> Result<Option<(String, Question)>> {

	let State = Output["State"].as_str().ok_or_else(uncertain)?;
	let Retry = Output["Error"].as_str().is_some_and(|S| !S.is_empty());
	if State.is_empty() {
		if Retry || !Output["Option"].is_null() { return Err(uncertain()); }
		return Ok(None);
	}
	let Opt = &Output["Option"];
	let Name = Opt["Name"].as_str().filter(|S| !S.is_empty()).ok_or_else(uncertain)?;
	let Password = Opt["IsPassword"] == true
		|| ["secret", "password", "token", "private_key", "access_key"].iter().any(|Key| Name.contains(Key));
	let mut Examples = Vec::new();
	for Example in Opt["Examples"].as_array().into_iter().flatten() {
		let Value = scalar(&Example["Value"]).ok_or_else(uncertain)?;
		let Help = Example["Help"].as_str().unwrap_or_default().to_owned();
		Examples.push((Value, Help));
	}
	if Opt["Type"] == "bool" && Examples.is_empty() {
		Examples = vec![("true".into(), t!("Evet").into()), ("false".into(), t!("Hayır").into())];
	}
	let Masked = Password || Opt["Sensitive"] == true && Examples.is_empty();
	let Default = scalar(&Opt["Default"]).or_else(|| scalar(&Opt["DefaultStr"])).unwrap_or_default();
	let Question = Question {
		name: Name.into(), help: Opt["Help"].as_str().unwrap_or_default().into(), examples: Examples, default: Default,
		required: Opt["Required"] == true, exclusive: Opt["Exclusive"] == true || Opt["Type"] == "bool",
		masked: Masked, retry: Retry,
	};
	Ok(Some((State.into(), Question)))

}

pub(super) struct Setup {
	name: String,
	backend: String,
	parameters: Value,
}

impl Setup {
	fn google(Name: &str, ReadOnly: bool, Id: &str, Secret: &str) -> Self {

		let Scope = if ReadOnly { "drive.readonly" } else { "drive" };
		let mut Parameters = json!({"scope":Scope});
		if !Id.is_empty() {
			Parameters["client_id"] = json!(Id);
			Parameters["client_secret"] = json!(Secret);
		}
		Self { name: Name.into(), backend: "drive".into(), parameters: Parameters }

	}

	pub(super) fn body(&self, Answer: Option<(&str, &str)>) -> Value {

		let All = !matches!(self.backend.as_str(), "drive" | "onedrive" | "dropbox");
		let mut Opt = json!({"all":All, "obscure":true, "nonInteractive":true});
		if let Some((State, result)) = Answer {
			Opt["continue"] = json!(true);
			Opt["state"] = json!(State);
			Opt["result"] = json!(result);
		}
		let mut Body = json!({"name":self.name, "parameters":self.parameters, "opt":Opt, "_async":true});
		if Answer.is_none() { Body["type"] = json!(self.backend); }
		Body

	}
}

fn choose(Generation: u64, List: Vec<(String, String)>, window: &mut Window, Cx: &mut App) {

	let Question = Question {
		name: t!("Sağlayıcı").into(), help: t!("hyperdrive ile kullanacağınız sağlayıcıyı seçin.").into(),
		default: List[0].0.clone(), examples: List, required: true, exclusive: true, ..Default::default()
	};
	field::ask(Question, false, move |Backend, window, Cx| {
		window.defer(Cx, move |W, Cx| {
			let Note = match Backend.as_str() {
				"drive" => t!("Google Drive için erişim iznini seçin. Paylaşılan Drive seçimi oturum açtıktan sonra yapılır."),
				"onedrive" => t!("OneDrive oturumunu tarayıcıda açtıktan sonra sürücünüzü seçin."),
				"dropbox" => t!("Tarayıcıda Dropbox oturumunu açıp erişimi onaylayın."),
				_ => t!("Yalnızca güvendiğiniz bir hesap ekleyin. Bazı sağlayıcılar yerel dosyalara erişebilir."),
			};
			prompt::show(title(), Some(format!("{Backend} · {Note}")), Some((String::new(), t!("Hesap adı").into())), vec![
				Button::new(t!("Devam"), Kind::Primary, move |text, W, Cx| {
					let name = text.unwrap_or_default();
					{
						let state = MANAGER.lock();
						let Accounts::Ready(names) = &state.accounts else { return Err(t!("hyperdrive hesapları okunamadı").into()) };
						check_name(&name, names)?;
					}
					if Backend == "drive" {
						W.defer(Cx, move |W, Cx| google(Generation, name, W, Cx));
						Ok(())
					} else {
						start(Generation, Setup { name, backend: Backend.clone(), parameters: json!({}) }, W, Cx)
					}
				}), Button::cancel(),
			], W, Cx);
		});
		Ok(())
	}, window, Cx);

}

fn google(Generation: u64, Name: String, window: &mut Window, Cx: &mut App) {

	let Id = Question {
		name: t!("İstemci kimliği").into(),
		help: t!("1. Google Cloud'da Drive API'yi etkinleştirin.\n2. OAuth izin ekranını ayarlayıp masaüstü istemcisi oluşturun.\n3. Kimliği buraya, gizli anahtarı sonraki ekrana girin. Boş bırakırsanız rclone'un ortak kimliği denenir. Bu kimlik yakında çalışmayabilir.").into(),
		..Default::default()
	};
	field::ask(Id, true, move |ClientId, W, Cx| {
		let Name = Name.clone();
		let ClientId = ClientId.trim().to_owned();
		W.defer(Cx, move |W, Cx| {
			if ClientId.is_empty() {
				google_access(Generation, Name, ClientId, String::new(), W, Cx);
				return;
			}
			prompt::show_secret(t!("hyperdrive ile Google Drive"), Some(t!("Aynı istemcinin gizli anahtarını girin. Google iznini tarayıcıda onaylayın.").into()),
				t!("İstemci gizli anahtarı").into(), vec![
					Button::new(t!("Devam"), Kind::Primary, move |text, W, Cx| {
						let secret = text.filter(|s| !s.trim().is_empty()).ok_or(t!("Bu alan zorunludur."))?;
						let (Name, Id) = (Name.clone(), ClientId.clone());
						W.defer(Cx, move |W, Cx| google_access(Generation, Name, Id, secret, W, Cx));
						Ok(())
					}),
					Button::cancel(),
				], W, Cx);
		});
		Ok(())
	}, window, Cx);

}

fn google_access(Generation: u64, Name: String, Id: String, Secret: String, window: &mut Window, Cx: &mut App) {

	let Access = Rc::new(Cell::new(0));
	let choice = Choice {
		label: t!("İzin").into(), options: vec![t!("Salt okunur").into(), t!("Tam erişim").into()],
		selected: Access.clone(),
	};
	prompt::show_with(t!("hyperdrive ile Google Drive"), None, None, vec![choice], vec![
		Button::new(t!("Devam"), Kind::Primary, move |_, w, Cx| {
			start(Generation, Setup::google(&Name, Access.get() == 0, &Id, &Secret), w, Cx)
		}),
		Button::cancel(),
	], window, Cx);

}

#[cfg(test)]
mod tests {
	use super::{CloudError, Request, Setup, Tracker, check_name, configure, json, next, providers};
	use std::sync::atomic::Ordering;
	use std::time::Instant;

	fn tracker() -> Tracker {
		Tracker::new(Box::new(|_, _, _| {}), Default::default())
	}

	fn setup() -> Setup {
		Setup { name: "Work".into(), backend: "onedrive".into(), parameters: json!({}) }
	}

	#[test]
	fn presets_come_first_and_only_installed_backends_are_offered() {

		assert!(providers(&json!({"error":"private","providers":[{"Name":"drive"}]})).is_empty());
		let List = providers(&json!({"providers":[{"Name":"s3","Description":"S3"}, {"Name":"dropbox"},
			{"Name":"drive"}, {"Name":"drive"}, {"Name":"onedrive"}, {"Name":":bad"}, {}]}));
		assert_eq!(List.iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>(), ["drive","onedrive","dropbox","s3"]);
		let mut Generic = setup();
		Generic.backend = "s3".into();
		assert_eq!(Request::Create(&Generic).parts().1["opt"]["all"], true);
		assert_eq!(Request::Providers.parts().0, "config/providers");

	}

	#[test]
	fn google_uses_only_supplied_credentials_and_keeps_parameters_across_questions() {

		let Shared = Setup::google("My Drive", true, "", "");
		assert_eq!(Shared.body(None)["parameters"], json!({"scope":"drive.readonly"}));
		let Own = Setup::google("My Drive", false, "example", "example-secret");
		let First = Own.body(None);
		let Next = Own.body(Some(("opaque", "true")));
		assert_eq!(First["parameters"], json!({"scope":"drive","client_id":"example","client_secret":"example-secret"}));
		assert_eq!(First["parameters"], Next["parameters"]);
		assert_eq!((&First["opt"]["nonInteractive"], &Next["opt"]["nonInteractive"]), (&json!(true), &json!(true)), "or rclone returns no question");
		assert_eq!(Next["opt"]["obscure"], true);
		assert!(Next.get("type").is_none());

	}

	#[test]
	fn closing_a_question_never_submits_an_answer_or_deletes_a_section() {

		let mut Calls = Vec::new();
		let result = configure(&setup(), &tracker(), |_| None, |Req, _| {
			Calls.push(Req.parts().0);
			match Req {
				Request::Create(_) => Ok(json!({"jobid":2})),
				Request::Status(2) => Ok(json!({"id":2, "finished":true, "success":true,
					"output":{"State":"next","Option":{"Name":"pass","IsPassword":true}}})),
				_ => panic!(),
			}
		}, Instant::now, |_| panic!());
		assert!(!result.unwrap());
		assert_eq!(Calls, ["config/create","job/status"]);

	}

	#[test]
	fn account_names_are_case_sensitive_and_cannot_address_a_drive() {

		let Existing = vec!["Work".into()];
		for Bad in ["", "C", "a", "Work", " x", "a:", "Work,b=1", "RCLONE_ENCRYPT_V0"] {
			assert!(check_name(Bad, &Existing).is_err());
		}
		for Good in ["work", "İzmir 2", "1"] { assert!(check_name(Good, &Existing).is_ok()); }

	}

	#[test]
	fn a_question_preserves_defaults_and_rejects_answers_outside_the_list() {

		let (_, Q) = next(&json!({"State":"opaque", "Option":{"Name":"config_is_local",
			"Type":"bool","Default":true,"Required":true,"Exclusive":true}})).unwrap().unwrap();
		assert_eq!(Q.default, "true");
		assert!(Q.valid("false") && !Q.valid("") && !Q.valid("yes"));
		let (_, Q) = next(&json!({"State":"opaque","Error":"private","Option":{
			"Name":"pass","IsPassword":true,"Required":true}})).unwrap().unwrap();
		assert!(Q.masked && Q.retry && Q.valid("abc") && !Q.valid(""));
		for Invalid in [json!({}), json!({"State":"more"}), json!({"State":"","Error":"private"})] {
			assert!(next(&Invalid).is_err());
		}

	}

	#[test]
	fn each_answer_continues_once_and_only_an_empty_state_finishes() {

		let mut Calls = Vec::new();
		let mut Job = 0;
		let result = configure(&setup(), &tracker(), |Q| {
			assert_eq!(Q.examples, [("id-1".to_string(), "Office".to_string())]);
			Some("id-1".into())
		}, |Request, _| {
			let (Method, Body, _) = Request.parts();
			Calls.push(Method);
			if Method == "job/status" {
				let Output = if Job == 1 {
					json!({"State":"opaque","Option":{"Name":"drive","Examples":[{"Value":"id-1","Help":"Office"}]}})
				} else { json!({"State":""}) };
				return Ok(json!({"id":Job,"finished":true,"success":true,"output":Output}));
			}
			assert_eq!(Body["name"], "Work");
			assert_eq!(Body["_async"], true);
			if Job == 0 {
				assert_eq!(Body["type"], "onedrive");
				assert_eq!(Body["opt"]["nonInteractive"], true);
				assert_eq!(Body["opt"]["all"], false);
			} else {
				assert!(Body.get("type").is_none());
				assert_eq!(Body["opt"]["continue"], true);
				assert_eq!(Body["opt"]["state"], "opaque");
				assert_eq!(Body["opt"]["result"], "id-1");
			}
			Job += 1;
			Ok(json!({"jobid":Job}))
		}, Instant::now, |_| panic!());
		assert!(result.unwrap());
		assert_eq!(Calls, ["config/create", "job/status", "config/update", "job/status"]);

	}

	#[test]
	fn consent_times_out_without_exposing_the_provider_error() {

		let Clock = std::cell::Cell::new(Instant::now());
		let mut Stopped = false;
		let result = configure(&setup(), &tracker(), |_| panic!(), |Req, _| match Req {
			Request::Create(_) => Ok(json!({"jobid":3})),
			Request::Stop(3) => { Stopped = true; Ok(json!({})) }
			Request::StopOAuth => Ok(json!({})),
			Request::Status(3) => Ok(json!({"id":3, "finished":Stopped, "success":false, "error":"private"})),
			_ => panic!(),
		}, || Clock.get(), |_| Clock.set(Clock.get() + super::CONSENT));
		assert!(Stopped);
		assert!(!result.unwrap_err().to_string().contains("private"));

	}

	#[test]
	fn a_lost_write_is_never_replayed_and_cancellation_stops_consent() {

		let mut Writes = 0;
		assert!(configure(&setup(), &tracker(), |_| panic!(), |_, _| {
			Writes += 1;
			Err(CloudError::Timeout)
		}, Instant::now, |_| panic!()).is_err());
		assert_eq!(Writes, 1);
		let tracker = tracker();
		let mut Calls = Vec::new();
		let result = configure(&setup(), &tracker, |_| panic!(), |Req, _| {
			Calls.push(Req.parts().0);
			match Req {
				Request::Create(_) => {
					tracker.cancel.store(true, Ordering::Relaxed);
					Ok(json!({"jobid":5}))
				}
				Request::Stop(5) | Request::StopOAuth => Ok(json!({})),
				Request::Status(5) => Ok(json!({"id":5,"finished":true,"success":false,"error":"private"})),
				_ => panic!(),
			}
		}, Instant::now, |_| panic!());
		assert!(!result.unwrap());
		assert_eq!(Calls, ["config/create","job/stop","config/oauthstop","job/status"]);

	}
}
