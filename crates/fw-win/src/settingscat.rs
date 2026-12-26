use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Launch {
	Page(String),
	Control(String),
	Command(String),
	Shell(String),
}

impl Launch {
	pub fn encode(&self) -> String {
		match self {
			Launch::Page(p) => format!("page:{p}"),
			Launch::Control(c) => format!("cpl:{c}"),
			Launch::Command(c) => format!("cmd:{c}"),
			Launch::Shell(S) => format!("shell:{S}"),
		}
	}

	pub fn decode(S: &str) -> Option<Launch> {

		let (Kind, Rest) = S.split_once(':')?;
		if Rest.is_empty() {
			return None;
		}
		Some(match Kind {
			"page" => Launch::Page(Rest.to_string()),
			"cpl" => Launch::Control(Rest.to_string()),
			"cmd" => Launch::Command(Rest.to_string()),
			"shell" => Launch::Shell(Rest.to_string()),
			_ => return None,
		})

	}

	pub fn is_classic(&self) -> bool {
		!matches!(self, Launch::Page(_))
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
	pub name: String,
	pub place: String,
	pub keywords: String,
	pub launch: Launch,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Raw {
	pub name_ref: String,
	pub keyword_refs: Vec<String>,
	pub page: Option<String>,
	pub depth: usize,
	pub deep_link: Option<String>,
	pub page_id: Option<String>,
}

fn unescape(S: &str) -> String {
	S.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn tag<'a>(Block: &'a str, Name: &str) -> Option<&'a str> {

	let Open = format!("<{Name}");
	let mut From = 0;
	while let Some(I) = Block[From..].find(&Open) {
		let At = From + I + Open.len();
		let Next = Block[At..].chars().next()?;
		if Next == '>' || Next == ' ' {
			let Start = At + Block[At..].find('>')? + 1;
			let End = Start + Block[Start..].find(&format!("</{Name}>"))?;
			return Some(Block[Start..End].trim());
		}
		From = At;
	}
	None

}

pub fn parse(Xml: &str) -> Vec<Raw> {

	let mut Out = Vec::new();
	for Block in Xml.split("<SearchableContent").skip(1) {
		let Block = Block.split("</SearchableContent>").next().unwrap_or("");
		let Some(NameRef) = tag(Block, "Description").filter(|D| !D.is_empty()) else { continue };
		let mut Raw = Raw { name_ref: unescape(NameRef), ..Raw::default() };
		for Key in ["HighKeywords", "Keywords"] {
			if let Some(K) = tag(Block, Key).filter(|K| !K.is_empty()) {
				Raw.keyword_refs.push(unescape(K));
			}
		}
		if let Some(path) = tag(Block, "Path") {
			let Nodes: Vec<(&str, &str)> = path
				.split("<Node").skip(1)
				.filter_map(|N| {
					let Kind = N.split("Type=\"").nth(1)?.split('"').next()?;
					let Text = N.split('>').nth(1)?.split('<').next()?.trim();
					(!Text.is_empty()).then_some((Kind, Text))
				})
				.collect();
			Raw.depth = Nodes.len();
			Raw.page = Nodes.first().filter(|(Kind, _)| *Kind == "Page").map(|(_, Text)| unescape(Text));
		}
		let RawPageId = tag(Block, "PageID").filter(|D| !D.is_empty()).map(unescape);
		Raw.deep_link = tag(Block, "DeepLink").filter(|D| !D.is_empty()).map(unescape);
		Raw.page_id = RawPageId.as_ref().map(|p| p.to_ascii_uppercase());
		if Raw.page.is_none()
			&& Raw.deep_link.is_none()
			&& let Some(Pid) = RawPageId
			&& !Pid.starts_with('{')
			&& !Pid.eq_ignore_ascii_case("{6E6DDBCB-9C89-434B-A994-D5F22239523B}")
		{
			Raw.page = Some(Pid);
			Raw.depth = if tag(Block, "GroupID").filter(|G| !G.is_empty()).is_some() { 2 } else { 1 };
		}
		Out.push(Raw);
	}
	Out

}

pub fn classify(Raw: &Raw) -> Option<Launch> {

	if let Some(Link) = Raw.deep_link.as_deref().map(str::trim) {
		if Raw.page_id.as_deref() == Some("{6E6DDBCB-9C89-434B-A994-D5F22239523B}") {
			return None;
		}
		let Lower = Link.to_ascii_lowercase();
		if Lower.contains(".exe") {
			return Some(Launch::Command(Link.to_string()));
		}
		if Lower.starts_with("shell:") {
			return Some(Launch::Shell(Link.to_string()));
		}
		let Name = Link.split('\\').next().unwrap_or("");
		if Name.starts_with("Microsoft.") && Name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
			return Some(Launch::Control(Link.to_string()));
		}
		return None;
	}
	Raw.page.clone().filter(|p| p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).map(Launch::Page)

}

pub fn keyword_parts(Field: &str) -> Vec<String> {
	match Field.strip_prefix("@@") {
		Some(Rest) => Rest.split('@').filter(|p| !p.is_empty()).map(|p| format!("@{p}")).collect(),
		None => vec![Field.to_string()],
	}
}

pub fn build(Raws: &[Raw], resolve: &dyn Fn(&str) -> Option<String>) -> Vec<Entry> {

	let Text = |R: &str| if R.starts_with('@') { resolve(R) } else { Some(R.to_string()) }.map(|S| S.trim().to_string()).filter(|S| !S.is_empty());
	let mut Pages: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
	for R in Raws.iter().filter(|R| R.depth == 1 && R.deep_link.is_none()) {
		if let (Some(Page), Some(Name)) = (R.page.as_deref(), Text(&R.name_ref)) {
			Pages.entry(Page).or_insert(Name);
		}
	}
	let mut Seen = std::collections::HashSet::new();
	let mut Out = Vec::new();
	for R in Raws {
		let Some(Launch) = classify(R) else { continue };
		let Some(Name) = Text(&R.name_ref) else { continue };
		if !Seen.insert((Name.to_lowercase(), Launch.clone())) {
			continue;
		}
		let Keywords: Vec<String> = R.keyword_refs.iter().flat_map(|K| keyword_parts(K)).filter_map(|K| Text(&K)).collect();
		let Place = match (&Launch, R.depth) {
			(Launch::Page(p), D) if D > 1 => Pages.get(p.as_str()).cloned().unwrap_or_default(),
			_ => String::new(),
		};
		Out.push(Entry { name: clean(&Name), place: clean(&Place), keywords: clean(&Keywords.join(";")), launch: Launch });
	}
	Out

}

fn clean(S: &str) -> String {
	S.replace(['\t', '\n', '\r'], " ")
}

const CACHE_VERSION: &str = "2";

pub fn to_text(Key: &str, Entries: &[Entry]) -> String {

	let mut S = format!("foldwick-settings-catalogue\t{CACHE_VERSION}\t{}\n", clean(Key));
	for E in Entries {
		S.push_str(&format!("{}\t{}\t{}\t{}\n", clean(&E.name), clean(&E.place), clean(&E.keywords), clean(&E.launch.encode())));
	}
	S

}

pub fn from_text(Key: &str, Text: &str) -> Option<Vec<Entry>> {

	let mut Lines = Text.lines();
	let Head: Vec<&str> = Lines.next()?.split('\t').collect();
	if Head.len() != 3 || Head[0] != "foldwick-settings-catalogue" || Head[1] != CACHE_VERSION || Head[2] != clean(Key) {
		return None;
	}
	let mut Out = Vec::new();
	for Line in Lines {
		let F: Vec<&str> = Line.split('\t').collect();
		if F.len() != 4 {
			continue;
		}
		let Some(Launch) = Launch::decode(F[3]) else { continue };
		Out.push(Entry { name: F[0].to_string(), place: F[1].to_string(), keywords: F[2].to_string(), launch: Launch });
	}
	Some(Out)

}

fn catalogue_dir() -> Option<PathBuf> {
	std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot")).map(|W| PathBuf::from(W).join("ImmersiveControlPanel").join("Settings"))
}

fn catalogue_files() -> Vec<PathBuf> {

	let Some(Dir) = catalogue_dir() else { return Vec::new() };
	let mut V: Vec<PathBuf> = std::fs::read_dir(Dir)
		.into_iter()
		.flatten()
		.flatten()
		.map(|E| E.path())
		.filter(|p| p.file_name().is_some_and(|N| { let N = N.to_string_lossy().to_ascii_lowercase(); N.starts_with("allsystemsettings_") && N.ends_with(".xml") }))
		.collect();
	V.sort();
	V

}

fn key_now(Files: &[PathBuf]) -> String {

	let Lang = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
	let mut Key = format!("lang{Lang}");
	for F in Files {
		let (Len, Time) = std::fs::metadata(F)
			.map(|M| (M.len(), M.modified().ok().and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_secs())))
			.unwrap_or((0, 0));
		Key.push_str(&format!("|{}:{Len}:{Time}", F.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
	}
	Key

}

fn resolve(Reference: &str) -> Option<String> {

	use windows::Win32::UI::Shell::SHLoadIndirectString;
	use windows::core::PCWSTR;
	let From = crate::wide::wide(Reference);
	let mut Buf = vec![0u16; 4096];
	unsafe { SHLoadIndirectString(PCWSTR(From.as_ptr()), &mut Buf, None).ok()? };
	let End = Buf.iter().position(|c| *c == 0).unwrap_or(Buf.len());
	let S = String::from_utf16_lossy(&Buf[..End]);
	(!S.is_empty() && !S.starts_with('@')).then_some(S)

}

struct ComGuard(bool);

impl ComGuard {
	fn init() -> Self {

		use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
		let Hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
		ComGuard(Hr.is_ok())

	}
}

impl Drop for ComGuard {
	fn drop(&mut self) {
		if self.0 {
			unsafe { windows::Win32::System::Com::CoUninitialize() };
		}
	}
}

pub fn load(CacheDir: &Path) -> Vec<Entry> {

	let Files = catalogue_files();
	if Files.is_empty() {
		return Vec::new();
	}
	let Key = key_now(&Files);
	let Cache = CacheDir.join("settings-catalogue.tsv");
	if let Some(Entries) = std::fs::read_to_string(&Cache).ok().and_then(|T| from_text(&Key, &T)) {
		return Entries;
	}
	let _com = ComGuard::init();
	let Began = std::time::Instant::now();
	let mut Raws = Vec::new();
	for F in &Files {
		if std::fs::metadata(F).is_ok_and(|M| M.len() <= 32 * 1024 * 1024) && let Ok(Bytes) = std::fs::read(F) {
			Raws.extend(parse(&String::from_utf8_lossy(&Bytes)));
		}
	}
	let Entries = build(&Raws, &resolve);
	log::info!("settings catalogue: {} entries from {} raw ones of {} file(s) in {} ms", Entries.len(), Raws.len(), Files.len(), Began.elapsed().as_millis());
	if !Entries.is_empty() {
		let Tmp = Cache.with_extension("tsv.tmp");
		if std::fs::write(&Tmp, to_text(&Key, &Entries)).is_ok() {
			let _ = std::fs::rename(&Tmp, &Cache);
		}
	}
	Entries

}

enum State {
	Idle,
	Loading,
	Ready(Arc<Vec<Entry>>),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

pub fn get_or_start(CacheDir: &Path) -> Option<Arc<Vec<Entry>>> {

	let mut St = STATE.lock().unwrap_or_else(|p| p.into_inner());
	match &*St {
		State::Ready(V) => return Some(V.clone()),
		State::Loading => return None,
		State::Idle => {}
	}
	*St = State::Loading;
	let Dir = CacheDir.to_path_buf();
	let Spawned = std::thread::Builder::new().name("fw-settings-catalogue".into()).spawn(move || {
		use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
		let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
		let Entries = Arc::new(load(&Dir));
		*STATE.lock().unwrap_or_else(|p| p.into_inner()) = State::Ready(Entries);
	});
	if Spawned.is_err() {
		*St = State::Idle;
	}
	None

}

const PAGE_URIS: &[(&str, &str)] = &[
	("SettingsPageA9", "ms-settings:a9"),
	("SettingsPageAbout", "ms-settings:about"),
	("SettingsPageAccountsEmailApp", "ms-settings:emailandaccounts"),
	("SettingsPageAccountsPicture", "ms-settings:yourinfo"),
	("SettingsPageAccountsSync", "ms-settings:backup"),
	("SettingsPageAccountsUsers", "ms-settings:otherusers"),
	("SettingsPageActivate", "ms-settings:activation"),
	("SettingsPageAdvancedApps", "ms-settings:advanced-apps"),
	("SettingsPageAdvancedSystemSettings", "ms-settings:developers"),
	("SettingsPageAIComponents", "ms-settings:aicomponents"),
	("SettingsPageAppActions", "ms-settings:appactions"),
	("SettingsPageAppBrowserProtection", "ms-settings:apps-appbrowserprotection"),
	("SettingsPageAppsDefaults", "ms-settings:defaultapps"),
	("SettingsPageAppsForWebsites", "ms-settings:appsforwebsites"),
	("SettingsPageAppsNotifications", "ms-settings:notifications"),
	("SettingsPageAppsSizes", "ms-settings:appsfeatures"),
	("SettingsPageAppUpdates", "ms-settings:appupdate"),
	("SettingsPageAudio", "ms-settings:sound"),
	("SettingsPageBackground", "ms-settings:personalization-background"),
	("SettingsPageBackground2", "ms-settings:personalization-background"),
	("SettingsPageBatterySaver", "ms-settings:batterysaver"),
	("SettingsPageC2D", "ms-settings:clicktodo"),
	("SettingsPageClipboard", "ms-settings:clipboard"),
	("SettingsPageCloudPC", "ms-settings:privacy-cloudpc"),
	("SettingsPageCloudPC2", "ms-settings:privacy-cloudpc"),
	("SettingsPageColors", "ms-settings:colors"),
	("SettingsPageColors2", "ms-settings:colors"),
	("SettingsPageContinuum", "ms-settings:project"),
	("SettingsPageDeviceEncryption", "ms-settings:deviceencryption"),
	("SettingsPageDeviceEncryption2", "ms-settings:deviceencryption"),
	("SettingsPageDevices", "ms-settings:bluetooth"),
	("SettingsPageDevicesCameras", "ms-settings:camera"),
	("SettingsPageDevicesDL", "ms-settings:personalization-lighting"),
	("SettingsPageDevicesKeyboard", "ms-settings:devices-keyboard"),
	("SettingsPageDevicesMobileDevices", "ms-settings:mobile-devices"),
	("SettingsPageDevicesPen", "ms-settings:pen"),
	("SettingsPageDevicesPrinters", "ms-settings:printers"),
	("SettingsPageDevicesTouch", "ms-settings:devices-touch"),
	("SettingsPageDevicesTouchpad", "ms-settings:devices-touchpad"),
	("SettingsPageDisplay", "ms-settings:display"),
	("SettingsPageEaseOfAccessAudio", "ms-settings:easeofaccess-audio"),
	("SettingsPageEaseOfAccessClosedCaptioning", "ms-settings:easeofaccess-closedcaptioning"),
	("SettingsPageEaseOfAccessColorFilter", "ms-settings:easeofaccess-colorfilter"),
	("SettingsPageEaseOfAccessEyeGaze", "ms-settings:easeofaccess-eyecontrol"),
	("SettingsPageEaseOfAccessHearingAids", "ms-settings:easeofaccess-hearingaids"),
	("SettingsPageEaseOfAccessHighContrast", "ms-settings:easeofaccess-highcontrast"),
	("SettingsPageEaseOfAccessKeyboard", "ms-settings:easeofaccess-keyboard"),
	("SettingsPageEaseOfAccessMagnifier", "ms-settings:easeofaccess-magnifier"),
	("SettingsPageEaseOfAccessMouse", "ms-settings:easeofaccess-mouse"),
	("SettingsPageEaseOfAccessMousePointer", "ms-settings:easeofaccess-mousepointer"),
	("SettingsPageEaseOfAccessNarrator", "ms-settings:easeofaccess-narrator"),
	("SettingsPageEaseOfAccessNarratorNS", "ms-settings:easeofaccess-narrator"),
	("SettingsPageEaseOfAccessReadingAssist", "ms-settings:easeofaccess-readingassist"),
	("SettingsPageEaseOfAccessScreenTint", "ms-settings:easeofaccess-screentint"),
	("SettingsPageEaseOfAccessSpeechRecognition", "ms-settings:easeofaccess-speechrecognition"),
	("SettingsPageEaseOfAccessTextCursor", "ms-settings:easeofaccess-cursor"),
	("SettingsPageEaseOfAccessTextSize", "ms-settings:easeofaccess-display"),
	("SettingsPageEaseOfAccessVisualEffects", "ms-settings:easeofaccess-visualeffects"),
	("SettingsPageFindMyDevice", "ms-settings:findmydevice"),
	("SettingsPageFlights", "ms-settings:windowsinsider"),
	("SettingsPageFocus", "ms-settings:quiethours"),
	("SettingsPageFonts", "ms-settings:fonts"),
	("SettingsPageGameBar", "ms-settings:gaming-gamebar"),
	("SettingsPageGameDVR", "ms-settings:gaming-gamedvr"),
	("SettingsPageGameMode", "ms-settings:gaming-gamemode"),
	("SettingsPageGamingPosture", "ms-settings:gaming-fullscreen"),
	("SettingsPageInstalledApps", "ms-settings:appsfeatures"),
	("SettingsPageLockScreen", "ms-settings:lockscreen"),
	("SettingsPageLockScreenOld", "ms-settings:lockscreen"),
	("SettingsPageMaps", "ms-settings:maps"),
	("SettingsPageMouse", "ms-settings:mousetouchpad"),
	("SettingsPageMultiTasking", "ms-settings:multitasking"),
	("SettingsPageNetworkAirplaneMode", "ms-settings:network-airplanemode"),
	("SettingsPageNetworkDataUsage", "ms-settings:datausage"),
	("SettingsPageNetworkDialup", "ms-settings:network-dialup"),
	("SettingsPageNetworkDirectAccess", "ms-settings:network-directaccess"),
	("SettingsPageNetworkEthernet", "ms-settings:network-ethernet"),
	("SettingsPageNetworkManageAdapterOptions", "ms-settings:network-advancedsettings"),
	("SettingsPageNetworkMobileBroadband", "ms-settings:network-cellular"),
	("SettingsPageNetworkMobileHotspot", "ms-settings:network-mobilehotspot"),
	("SettingsPageNetworkProxy", "ms-settings:network-proxy"),
	("SettingsPageNetworkStatus", "ms-settings:network-status"),
	("SettingsPageNetworkVPN", "ms-settings:network-vpn"),
	("SettingsPageNetworkWiFi", "ms-settings:network-wifi"),
	("SettingsPageNetworkWorkplace", "ms-settings:workplace"),
	("SettingsPageOptionalFeatures", "ms-settings:optionalfeatures"),
	("SettingsPageOtherUsers", "ms-settings:otherusers"),
	("SettingsPagePasskeysManagement", "ms-settings:passkeys-advancedoptions"),
	("SettingsPagePCSystemAutoPlay", "ms-settings:autoplay"),
	("SettingsPagePCSystemBluetooth", "ms-settings:bluetooth"),
	("SettingsPagePCSystemDevices", "ms-settings:connecteddevices"),
	("SettingsPagePCSystemDeviceSettings", "ms-settings:mousetouchpad"),
	("SettingsPagePCSystemDisplay", "ms-settings:display"),
	("SettingsPagePCSystemDisplayRemote", "ms-settings:display"),
	("SettingsPagePCSystemPower", "ms-settings:powersleep"),
	("SettingsPagePersonalization60813048", "ms-settings:personalization-contextmenu"),
	("SettingsPagePersonalizationTextInput", "ms-settings:personalization-textinput"),
	("SettingsPagePersonalizeCopilot", "ms-settings:personalization-copilot"),
	("SettingsPagePowerAndBattery", "ms-settings:powersleep"),
	("SettingsPagePrivacyAccountInfo", "ms-settings:privacy-accountinfo"),
	("SettingsPagePrivacyActivityHistory", "ms-settings:privacy-activityhistory"),
	("SettingsPagePrivacyAppDiagnostics", "ms-settings:privacy-appdiagnostics"),
	("SettingsPagePrivacyAppDiagnostics2", "ms-settings:privacy-appdiagnostics"),
	("SettingsPagePrivacyAppRequestedDownloads", "ms-settings:privacy-automaticfiledownloads"),
	("SettingsPagePrivacyBackgroundApps", "ms-settings:privacy-backgroundapps"),
	("SettingsPagePrivacyBroadFileSystemAccess", "ms-settings:privacy-broadfilesystemaccess"),
	("SettingsPagePrivacyCalendar", "ms-settings:privacy-calendar"),
	("SettingsPagePrivacyCallHistory", "ms-settings:privacy-callhistory"),
	("SettingsPagePrivacyContacts", "ms-settings:privacy-contacts"),
	("SettingsPagePrivacyCustomPeripherals", "ms-settings:privacy-customdevices"),
	("SettingsPagePrivacyDocuments", "ms-settings:privacy-documents"),
	("SettingsPagePrivacyDownloadsFolder", "ms-settings:privacy-downloadsfolder"),
	("SettingsPagePrivacyEmail", "ms-settings:privacy-email"),
	("SettingsPagePrivacyForegroundTextAccess", "ms-settings:privacy-foregroundtextaccess"),
	("SettingsPagePrivacyGaze", "ms-settings:privacy-eyetracker"),
	("SettingsPagePrivacyGeneral", "ms-settings:privacy-general"),
	("SettingsPagePrivacyGraphicsCaptureProgrammatic", "ms-settings:privacy-graphicscaptureprogrammatic"),
	("SettingsPagePrivacyGraphicsCaptureWithoutBorder", "ms-settings:privacy-graphicscapturewithoutborder"),
	("SettingsPagePrivacyHumanPresence", "ms-settings:privacy-presencesensing"),
	("SettingsPagePrivacyLocation", "ms-settings:privacy-location"),
	("SettingsPagePrivacyMessaging", "ms-settings:privacy-messaging"),
	("SettingsPagePrivacyMicrophone", "ms-settings:privacy-microphone"),
	("SettingsPagePrivacyMotionData", "ms-settings:privacy-motion"),
	("SettingsPagePrivacyMusicLibrary", "ms-settings:privacy-musiclibrary"),
	("SettingsPagePrivacyNotifications", "ms-settings:privacy-notifications"),
	("SettingsPagePrivacyPasskeys", "ms-settings:privacy-passkeys"),
	("SettingsPagePrivacyPasskeys2", "ms-settings:privacy-passkeys"),
	("SettingsPagePrivacyPersonalization", "ms-settings:privacy-speechtyping"),
	("SettingsPagePrivacyPhoneCall", "ms-settings:privacy-phonecalls"),
	("SettingsPagePrivacyPictures", "ms-settings:privacy-pictures"),
	("SettingsPagePrivacyRadios", "ms-settings:privacy-radios"),
	("SettingsPagePrivacySIUFSettings", "ms-settings:privacy-feedback"),
	("SettingsPagePrivacySpeech", "ms-settings:privacy-speech"),
	("SettingsPagePrivacySystemAIModels", "ms-settings:privacy-systemaimodels"),
	("SettingsPagePrivacyTasks", "ms-settings:privacy-tasks"),
	("SettingsPagePrivacyVideos", "ms-settings:privacy-videos"),
	("SettingsPagePrivacyVoiceActivation", "ms-settings:privacy-voiceactivation"),
	("SettingsPagePrivacyWebcam", "ms-settings:privacy-webcam"),
	("SettingsPageRadialController", "ms-settings:wheel"),
	("SettingsPageRationalizedSearchSettings", "ms-settings:cortana-windowssearch"),
	("SettingsPageRemoteDesktop", "ms-settings:remotedesktop"),
	("SettingsPageRestoreActivation", "ms-settings:activation"),
	("SettingsPageRestoreBackup", "ms-settings:backup"),
	("SettingsPageRestoreDeveloperOptions", "ms-settings:developers"),
	("SettingsPageRestoreMusUpdate", "ms-settings:windowsupdate"),
	("SettingsPageRestoreOneBackup", "ms-settings:backup"),
	("SettingsPageRestoreRecovery", "ms-settings:recovery"),
	("SettingsPageRestoreRestore", "ms-settings:recovery"),
	("SettingsPageRestoreTroubleshoot", "ms-settings:troubleshoot"),
	("SettingsPageRestoreWindowsInsider", "ms-settings:windowsinsider"),
	("SettingsPageResume", "ms-settings:system-resume"),
	("SettingsPageSearchIndex", "ms-settings:cortana-windowssearch"),
	("SettingsPageSearchPermissionsAndHistory", "ms-settings:search-permissions"),
	("SettingsPageSecurityBaselineCheck", "ms-settings:security-baseline"),
	("SettingsPageSecurityDeviceProtection", "ms-settings:security-deviceprotection"),
	("SettingsPageSecurityVirusThreat", "ms-settings:security-virusandthreatprotection"),
	("SettingsPageSharedExperiences", "ms-settings:crossdevice"),
	("SettingsPageSharedExperiences2", "ms-settings:crossdevice"),
	("SettingsPageSignInOptions", "ms-settings:signinoptions"),
	("SettingsPageSound", "ms-settings:sound"),
	("SettingsPageSpeech", "ms-settings:speech"),
	("SettingsPageStart", "ms-settings:personalization-start"),
	("SettingsPageStart2", "ms-settings:personalization-start"),
	("SettingsPageStartup", "ms-settings:startupapps"),
	("SettingsPageStorageSense", "ms-settings:storagesense"),
	("SettingsPageStorageSenseStorageOverview", "ms-settings:storagesense"),
	("SettingsPageSystemComponents", "ms-settings:systemcomponents"),
	("SettingsPageTaskbar", "ms-settings:taskbar"),
	("SettingsPageThemes", "ms-settings:themes"),
	("SettingsPageTimeRegionDateTime", "ms-settings:dateandtime"),
	("SettingsPageTimeRegionKeyboard", "ms-settings:typing"),
	("SettingsPageTimeRegionLanguage", "ms-settings:regionlanguage"),
	("SettingsPageTimeRegionRegion", "ms-settings:regionformatting"),
	("SettingsPageTimeRegionSpelling", "ms-settings:typing"),
	("SettingsPageTroubleshoot", "ms-settings:troubleshoot"),
	("SettingsPageUsb", "ms-settings:usb"),
	("SettingsPageUserIntent", "ms-settings:deviceusage"),
	("SettingsPageVideo", "ms-settings:videoplayback"),
	("SettingsPageWindowsDefender", "ms-settings:windowsdefender"),
	("SettingsPageWindowsUpdate", "ms-settings:windowsupdate"),
	("SettingsPageWorkAccess", "ms-settings:workplace"),
	("SettingsPageYourFamilyGroup", "ms-settings:family-group"),
];

pub fn settings_uri(Page: &str) -> Option<&'static str> {

	let Page = Page.trim();
	PAGE_URIS.iter().find(|(Id, _)| Id.eq_ignore_ascii_case(Page)).map(|(_, Uri)| *Uri)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageTarget {
	Uri(&'static str),
	ActivateArg(String),
}

pub fn page_target(Page: &str) -> PageTarget {
	match settings_uri(Page) {
		Some(Uri) => PageTarget::Uri(Uri),
		None => PageTarget::ActivateArg(format!("page={Page}")),
	}
}

pub fn split_command(Line: &str) -> (String, String) {

	let Lower = Line.to_ascii_lowercase();
	match Lower.find(".exe") {
		Some(I) => {
			let End = I + 4;
			(Line[..End].trim().trim_matches('"').to_string(), Line[End..].trim_start_matches('"').trim().to_string())
		}
		None => (Line.trim().to_string(), String::new()),
	}

}

pub fn split_control(Link: &str) -> (&str, Option<&str>) {
	match Link.split_once('\\') {
		Some((Name, Page)) if !Page.is_empty() => (Name, Some(Page)),
		Some((Name, _)) => (Name, None),
		None => (Link, None),
	}
}

fn exec(File: &str, Params: &str) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
	use windows::core::PCWSTR;
	let (F, p) = (crate::wide::wide(File), crate::wide::wide(Params));
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOASYNC,
		lpFile: PCWSTR(F.as_ptr()),
		lpParameters: if Params.is_empty() { PCWSTR::null() } else { PCWSTR(p.as_ptr()) },
		nShow: SW_SHOWNORMAL.0,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn open(Launch: &Launch) -> anyhow::Result<()> {
	match Launch {
		Launch::Page(Page) => match page_target(Page) {
			PageTarget::Uri(Uri) => crate::shell::open(Path::new(Uri)),
			PageTarget::ActivateArg(Arg) => crate::activate::packaged("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", &Arg),
		},
		Launch::Control(Link) => {
			let (Name, Page) = split_control(Link);
			exec("control.exe", &match Page {
				Some(p) => format!("/name {Name} /page {p}"),
				None => format!("/name {Name}"),
			})
		}
		Launch::Command(Line) => {
			let Line = fw_core::addrcmd::expand_vars(Line, &|N| std::env::var(N).ok());
			let (Program, Args) = split_command(&Line);
			exec(&Program, &Args)
		}
		Launch::Shell(What) => crate::shell::open(Path::new(What)),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn table(R: &str) -> Option<String> {
		Some(
			match R {
				"@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}" => "Yüklü uygulamalar",
				"@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}" => "uygulama kaldır;program kaldır",
				"@uninstall" => "Uygulama kaldır",
				"@devmgr.dll,-4" => "Aygıt Yöneticisi",
				"@a.dll,-1" => "donanım;sürücü",
				"@b.dll,-2" => "device;driver",
				"@defender" => "Fidye yazılımı koruması",
				_ => return None,
			}
			.to_string(),
		)
	}

	#[test]
	fn the_files_entries_are_read_with_their_pages_links_and_references() {

		let Raws = parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#);
		assert_eq!(Raws.len(), 6, "the entry without a name is left out");
		assert_eq!(Raws[0].page.as_deref(), Some("SettingsPageInstalledApps"));
		assert_eq!((Raws[0].depth, Raws[0].keyword_refs.len()), (1, 1));
		assert_eq!((Raws[1].depth, Raws[1].page.as_deref()), (2, Some("SettingsPageInstalledApps")), "the first path counts");
		assert_eq!(Raws[2].deep_link.as_deref(), Some(r"%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc"));
		assert_eq!(Raws[2].page_id.as_deref(), Some("{74246BFC-4C96-11D0-ABEF-0020AF6B0B7A}"));
		assert_eq!(Raws[3].name_ref, "Plain & simple", "entities are decoded");
		assert!(parse("").is_empty() && parse("<html><SearchableContent").is_empty() && parse("<SearchableContent><Description>").is_empty());

	}

	#[test]
	fn an_entry_is_opened_by_its_kind_and_the_unknown_ones_are_left_out() {

		let Raws = parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#);
		assert_eq!(classify(&Raws[0]), Some(Launch::Page("SettingsPageInstalledApps".into())));
		assert_eq!(classify(&Raws[2]), Some(Launch::Command(r"%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc".into())));
		assert_eq!(classify(&Raws[3]), Some(Launch::Control(r"Microsoft.DefaultPrograms\pageFileAssoc".into())));
		assert_eq!(classify(&Raws[4]), None, "Windows Security's own pages");
		assert_eq!(classify(&Raws[5]), Some(Launch::Shell("shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}".into())));
		assert_eq!(classify(&Raw { deep_link: Some("SomethingElse /x".into()), ..Raw::default() }), None);
		assert_eq!(classify(&Raw { page: Some("a b&c".into()), depth: 1, ..Raw::default() }), None);
		assert_eq!(classify(&Raw::default()), None);

	}

	#[test]
	fn names_are_resolved_settings_carry_their_pages_name_and_what_does_not_resolve_is_left_out() {

		let Entries = build(&parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#), &table);
		let Names: Vec<&str> = Entries.iter().map(|E| E.name.as_str()).collect();
		assert_eq!(Names, ["Yüklü uygulamalar", "Uygulama kaldır", "Aygıt Yöneticisi", "Plain & simple"], "the unresolved shell entry and the Defender page are out");
		assert_eq!(Entries[0].place, "", "a page itself");
		assert_eq!(Entries[0].keywords, "uygulama kaldır;program kaldır");
		assert_eq!(Entries[1].place, "Yüklü uygulamalar", "a setting says which page it is on");
		assert_eq!(Entries[1].launch, Launch::Page("SettingsPageInstalledApps".into()), "and opens that page");
		assert_eq!(Entries[2].keywords, "donanım;sürücü;device;driver", "several references are joined");
		assert!(Entries[2].launch.is_classic() && !Entries[0].launch.is_classic());
		let Twice = [parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#), parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#)].concat();
		assert_eq!(build(&Twice, &table).len(), 4);

	}

	#[test]
	fn the_small_file_gives_back_what_was_written_and_only_for_its_key() {

		let Entries = build(&parse(r#"<?xml version="1.0" encoding="utf-8"?>
<PCSettings>
  <SearchableContent ExcludeWithFeature="X">
    <Filename>AAA_SettingsPageApps</Filename>
    <ApplicationInformation><Glyph>x</Glyph></ApplicationInformation>
    <SettingIdentity><SettingPaths><Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
        </Path></SettingPaths></SettingIdentity>
    <SettingInformation>
      <Description>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/Description}</Description>
      <HighKeywords>@{windows?ms-resource://A/SearchResources/SettingsPageInstalledApps/HighKeywords}</HighKeywords>
    </SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AAA_Uninstall</Filename>
    <SettingIdentity><SettingPaths>
        <Path>
          <Node Type="Page">SettingsPageInstalledApps</Node>
          <Node Type="Group">G1</Node>
        </Path>
        <Path><Node Type="Page">Other</Node></Path>
      </SettingPaths></SettingIdentity>
    <SettingInformation><Description>@uninstall</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_DevMgr</Filename>
    <ApplicationInformation><DeepLink>%windir%\system32\mmc.exe %windir%\system32\devmgmt.msc</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{74246bfc-4c96-11d0-abef-0020af6b0b7a}</PageID></SettingIdentity>
    <SettingInformation><Description>@devmgr.dll,-4</Description><Keywords>@@a.dll,-1@b.dll,-2</Keywords></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Classic_Assoc</Filename>
    <ApplicationInformation><DeepLink>Microsoft.DefaultPrograms\pageFileAssoc</DeepLink></ApplicationInformation>
    <SettingInformation><Description>Plain &amp; simple</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>Defender_X</Filename>
    <ApplicationInformation><DeepLink>RansomwareProtection</DeepLink></ApplicationInformation>
    <SettingIdentity><PageID>{6E6DDBCB-9C89-434B-A994-D5F22239523B}</PageID></SettingIdentity>
    <SettingInformation><Description>@defender</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent><Filename>NoName</Filename></SearchableContent>
  <SearchableContent>
    <Filename>Shell_X</Filename>
    <ApplicationInformation><DeepLink>shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}</DeepLink></ApplicationInformation>
    <SettingInformation><Description>@unknown</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#), &table);
		let Text = to_text("lang1055|a.xml:1:2", &Entries);
		assert_eq!(from_text("lang1055|a.xml:1:2", &Text), Some(Entries.clone()));
		assert_eq!(from_text("lang1033|a.xml:1:2", &Text), None, "another language");
		assert_eq!(from_text("lang1055|a.xml:1:3", &Text), None, "a changed file");
		assert_eq!(from_text("k", "something else\n"), None);
		assert_eq!(from_text("k", ""), None);
		let Broken = format!("{}garbage\n", to_text("k", &Entries[..1]));
		assert_eq!(from_text("k", &Broken).map(|v| v.len()), Some(1));
		let Odd = vec![Entry { name: "a\tb\nc".into(), place: String::new(), keywords: String::new(), launch: Launch::Page("P".into()) }];
		assert_eq!(from_text("k", &to_text("k", &Odd)).unwrap()[0].name, "a b c");
		assert_eq!(from_text("k", "foldwick-settings-catalogue\t1\tk\n"), None);

	}

	#[test]
	fn windows_10_page_id_entries_without_path_resolve_to_settings_pages() {

		let Xml = r#"<PCSettings>
  <SearchableContent>
    <Filename>Bluetooth.xml</Filename>
    <SettingIdentity><PageID>SettingsPageDevices</PageID></SettingIdentity>
    <SettingInformation><Description>Bluetooth and other devices settings</Description></SettingInformation>
  </SearchableContent>
  <SearchableContent>
    <Filename>AddRemove.xml</Filename>
    <SettingIdentity><PageID>SettingsPageAppsSizes</PageID><GroupID>AppsGroup</GroupID></SettingIdentity>
    <SettingInformation><Description>Add or remove programs</Description></SettingInformation>
  </SearchableContent>
</PCSettings>"#;
		let Raws = parse(Xml);
		assert_eq!(Raws.len(), 2);
		assert_eq!((Raws[0].page.as_deref(), Raws[0].depth), (Some("SettingsPageDevices"), 1));
		assert_eq!((Raws[1].page.as_deref(), Raws[1].depth), (Some("SettingsPageAppsSizes"), 2));
		let Entries = build(&Raws, &table);
		assert_eq!(Entries.len(), 2);
		assert_eq!(Entries[0].launch, Launch::Page("SettingsPageDevices".into()));
		assert_eq!(Entries[1].place, "");
		assert_eq!(Entries[1].launch, Launch::Page("SettingsPageAppsSizes".into()));

	}

	#[test]
	fn a_launch_is_one_string_and_comes_back_from_it() {

		for L in [Launch::Page("SettingsPageX".into()), Launch::Control(r"Microsoft.Sound\1".into()), Launch::Command(r"%windir%\system32\mmc.exe a.msc".into()), Launch::Shell("shell:::{A}".into())] {
			assert_eq!(Launch::decode(&L.encode()), Some(L));
		}
		assert_eq!(Launch::decode("page:"), None);
		assert_eq!(Launch::decode("other:x"), None);
		assert_eq!(Launch::decode("nothing"), None);

	}

	#[test]
	fn a_command_line_and_a_control_panel_link_are_taken_apart() {

		assert_eq!(split_command(r"C:\Windows\system32\mmc.exe C:\Windows\system32\devmgmt.msc"), (r"C:\Windows\system32\mmc.exe".into(), r"C:\Windows\system32\devmgmt.msc".into()));
		assert_eq!(split_command(r"C:\Windows\system32\rundll32.exe shell32.dll,Control_RunDLL x.cpl"), (r"C:\Windows\system32\rundll32.exe".into(), "shell32.dll,Control_RunDLL x.cpl".into()));
		assert_eq!(split_command(r#""C:\Program Files\a.exe" /x"#), (r"C:\Program Files\a.exe".into(), "/x".into()));
		assert_eq!(split_command(r"C:\Windows\system32\dfrgui.exe"), (r"C:\Windows\system32\dfrgui.exe".into(), String::new()));
		assert_eq!(split_control(r"Microsoft.DefaultPrograms\pageFileAssoc"), ("Microsoft.DefaultPrograms", Some("pageFileAssoc")));
		assert_eq!(split_control("Microsoft.System"), ("Microsoft.System", None));
		assert_eq!(keyword_parts("@@a.dll,-1@b.dll,-2"), ["@a.dll,-1", "@b.dll,-2"]);
		assert_eq!(keyword_parts("@{x?ms-resource://y}"), ["@{x?ms-resource://y}"]);

	}

	#[test]
	fn known_settings_pages_resolve_to_ms_settings_uris_and_unknown_pages_fall_back() {

		assert_eq!(page_target("SettingsPagePCSystemBluetooth"), PageTarget::Uri("ms-settings:bluetooth"));
		assert_eq!(page_target("settingspagepcsystembluetooth"), PageTarget::Uri("ms-settings:bluetooth"));
		assert_eq!(page_target("SettingsPageInstalledApps"), PageTarget::Uri("ms-settings:appsfeatures"));
		assert_eq!(page_target("SettingsPagePersonalizeCopilot"), PageTarget::Uri("ms-settings:personalization-copilot"));
		assert_eq!(page_target("SettingsPageBackground2"), PageTarget::Uri("ms-settings:personalization-background"));
		assert_eq!(page_target("SettingsPageColors2"), PageTarget::Uri("ms-settings:colors"));
		assert_eq!(page_target("SettingsPageStart2"), PageTarget::Uri("ms-settings:personalization-start"));
		assert_eq!(page_target("SettingsPageRestoreMusUpdate"), PageTarget::Uri("ms-settings:windowsupdate"));
		assert_eq!(page_target("SettingsPageAudio"), PageTarget::Uri("ms-settings:sound"));
		assert_eq!(page_target("SettingsPageFutureUnknown"), PageTarget::ActivateArg("page=SettingsPageFutureUnknown".into()));

		let mut Seen = std::collections::HashSet::new();
		for &(Id, Uri) in PAGE_URIS {
			assert!(Seen.insert(Id.to_ascii_lowercase()), "duplicate page id {Id}");
			assert!(Uri.starts_with("ms-settings:") && Uri.len() > "ms-settings:".len(), "bad uri for {Id}: {Uri}");
			assert!(!Uri.chars().any(char::is_whitespace), "whitespace in uri for {Id}: {Uri}");
		}

	}

	#[test]
	#[ignore]
	fn probe_the_real_catalogue() {

		let Dir = std::env::temp_dir().join(format!("fw-settingscat-probe-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let T = std::time::Instant::now();
		let First = load(&Dir);
		let Built = T.elapsed();
		let T = std::time::Instant::now();
		let Again = load(&Dir);
		println!("entries {} (classic {}), built in {Built:?}, from the small file in {:?}, file {} KB", First.len(), First.iter().filter(|e| e.launch.is_classic()).count(), T.elapsed(), std::fs::metadata(Dir.join("settings-catalogue.tsv")).map_or(0, |m| m.len() / 1024));
		assert_eq!(First, Again);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
