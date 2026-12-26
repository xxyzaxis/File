use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::RwLock;
use fw_core::ical::{self, Event, Occurrence};

const EVERY: Duration = Duration::from_secs(30 * 60);

const MAX_BYTES: usize = 8 * 1024 * 1024;

struct State {
	urls: Vec<String>,
	colours: Vec<Option<u32>>,
	feeds: Vec<Vec<Event>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedDay {
	pub feeds: Vec<usize>,
	pub event: Occurrence,
}

static STATE: RwLock<State> = RwLock::new(State { urls: Vec::new(), colours: Vec::new(), feeds: Vec::new() });
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn parse_urls(Text: &str) -> Vec<String> {
	parse_feeds(Text).into_iter().map(|(Url, _)| Url).collect()
}

fn parse_feeds(Text: &str) -> Vec<(String, Option<u32>)> {

	let mut Feeds: Vec<(String, Option<u32>)> = Vec::new();
	for Line in Text.lines() {
		let Line = Line.trim();
		let (Url, Colour) = match Line.rsplit_once(char::is_whitespace) {
			Some((Url, Colour)) if Colour.starts_with('#') => (Url.trim_end(), fw_win::accent::parse_hex(Colour)),
			_ => (Line, None),
		};
		if !Url.is_empty() && !Feeds.iter().any(|(U, _)| U == Url) {
			Feeds.push((Url.to_string(), Colour));
		}
	}
	Feeds

}

pub fn has_feed() -> bool {
	!STATE.read().urls.is_empty()
}

pub fn several() -> bool {
	STATE.read().urls.len() > 1
}

pub fn colours() -> Vec<Option<u32>> {
	STATE.read().colours.clone()
}

pub fn events(From: fw_win::dock::calendar::Date, To: fw_win::dock::calendar::Date) -> Vec<FeedDay> {

	let (Some(From), Some(To)) = (naive(From), naive(To)) else { return Vec::new() };
	let Offset = chrono::Local::now().offset().local_minus_utc() / 60;
	let St = STATE.read();
	if St.urls.is_empty() {
		return Vec::new();
	}
	merge(St.feeds.iter().map(|events| ical::occurrences(events, From, To, Offset)).collect())

}

fn merge(Lists: Vec<Vec<Occurrence>>) -> Vec<FeedDay> {

	let mut Out: Vec<FeedDay> = Vec::new();
	let mut Seen = std::collections::HashMap::new();
	for (Feed, List) in Lists.into_iter().enumerate() {
		for O in List {
			let At = *Seen.entry((O.day, O.time, O.summary.clone(), O.location.clone())).or_insert(Out.len());
			match Out.get_mut(At) {
				Some(There) if There.feeds.contains(&Feed) => {}
				Some(There) => There.feeds.push(Feed),
				None => Out.push(FeedDay { feeds: vec![Feed], event: O }),
			}
		}
	}
	Out.sort_by(|A, B| (A.event.day, A.event.time.is_some(), A.event.time).cmp(&(B.event.day, B.event.time.is_some(), B.event.time)));
	Out

}

fn naive(D: fw_win::dock::calendar::Date) -> Option<chrono::NaiveDate> {
	chrono::NaiveDate::from_ymd_opt(D.year, u32::from(D.month), u32::from(D.day))
}

pub fn sync(UrlsText: &str) {

	let (Urls, Colours): (Vec<String>, Vec<Option<u32>>) = parse_feeds(UrlsText).into_iter().unzip();
	let mut St = STATE.write();
	St.colours = Colours;
	if St.urls == Urls {
		return;
	}
	let Generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
	let Old = std::mem::replace(&mut St.urls, Urls.clone());
	St.feeds = Urls.iter().enumerate().map(|(I, U)| read_cache(U, I == 0)).collect();
	drop(St);
	for (I, OldUrl) in Old.iter().enumerate() {
		if Urls.get(I) != Some(OldUrl) {
			let _ = cache_path(OldUrl, I == 0).map(std::fs::remove_file);
		}
	}
	for (I, Url) in Urls.into_iter().enumerate() {
		let Primary = I == 0;
		let _ = std::thread::Builder::new().name("fw-calendar-feed".into()).spawn(move || {
			while GENERATION.load(Ordering::SeqCst) == Generation {
				match fetch(&Url) {
					Ok(Text) => {
						let Events = ical::parse(&Text);
						log::info!("calendar: {} events read", Events.len());
						let Updated = {
							let mut St = STATE.write();
							if GENERATION.load(Ordering::SeqCst) == Generation {
								if let Some(Slot) = St.feeds.get_mut(I) {
									*Slot = Events;
								}
								true
							} else {
								false
							}
						};
						if Updated {
							write_cache(&Url, Primary, &Text);
						}
					}
					Err(E) => log::warn!("calendar: the published calendar could not be fetched: {E:#}"),
				}
				for _ in 0..(EVERY.as_secs() / 5) {
					if GENERATION.load(Ordering::SeqCst) != Generation {
						return;
					}
					std::thread::sleep(Duration::from_secs(5));
				}
			}
		});
	}

}

fn https_of(Url: &str) -> Option<String> {

	let Lower = Url.to_ascii_lowercase();
	if let Some(Rest) = Lower.strip_prefix("webcal://").map(|_| &Url["webcal://".len()..]) {
		return Some(format!("https://{Rest}"));
	}
	Lower.starts_with("https://").then(|| Url.to_string())

}

fn fetch(Url: &str) -> anyhow::Result<String> {

	let Some(Https) = https_of(Url) else { anyhow::bail!("the address is not an https:// or webcal:// address") };
	fw_win::weather::http_get_limited(&Https, 20_000u32, MAX_BYTES)

}

fn url_hash(Url: &str) -> u64 {

	use std::hash::{Hash, Hasher};
	let mut H = std::collections::hash_map::DefaultHasher::new();
	Url.hash(&mut H);
	H.finish()

}

fn tag(Url: &str) -> String {
	format!("X-FOLDWICK-FEED:{:016x}", url_hash(Url))
}

fn cache_path(Url: &str, Primary: bool) -> Option<std::path::PathBuf> {

	let Dir = crate::settings::app_dir()?;
	Some(if Primary { Dir.join("calendar.ics") } else { Dir.join(format!("calendar-{:016x}.ics", url_hash(Url))) })

}

fn read_cache(Url: &str, Primary: bool) -> Vec<Event> {

	let Some(Text) = cache_path(Url, Primary).and_then(|P| std::fs::read_to_string(P).ok()) else { return Vec::new() };
	match Text.split_once('\n') {
		Some((First, Rest)) if First.trim_end() == tag(Url) => ical::parse(Rest),
		_ => Vec::new(),
	}

}

fn write_cache(Url: &str, Primary: bool, Text: &str) {
	if let Some(P) = cache_path(Url, Primary) {
		let _ = std::fs::write(P, format!("{}\n{Text}", tag(Url)));
	}
}

#[cfg(test)]
mod tests {
	use super::{https_of, merge, parse_feeds, parse_urls};
	use chrono::{NaiveDate, NaiveTime};
	use fw_core::ical::Occurrence;

	#[test]
	fn a_webcal_address_is_fetched_over_https_and_nothing_else_is_taken() {

		assert_eq!(https_of("webcal://p01-calendars.icloud.com/x.ics").as_deref(), Some("https://p01-calendars.icloud.com/x.ics"));
		assert_eq!(https_of("WEBCAL://Host/Path.ics").as_deref(), Some("https://Host/Path.ics"), "the path keeps its case");
		assert_eq!(https_of("https://calendar.google.com/calendar/ical/a/private-b/basic.ics").as_deref(), Some("https://calendar.google.com/calendar/ical/a/private-b/basic.ics"));
		assert_eq!(https_of("http://plain.example/x.ics"), None);
		assert_eq!(https_of("file:///C:/x.ics"), None);

	}

	#[test]
	fn the_calendar_setting_holds_one_address_per_line_in_order() {

		assert!(parse_urls("").is_empty());
		assert!(parse_urls(" \n\t\n\r\n").is_empty());
		assert_eq!(parse_urls("https://a.example/a.ics"), ["https://a.example/a.ics"], "one address, as before");
		assert_eq!(
			parse_urls("  https://a.example/a.ics  \n\n https://b.example/b.ics\n\t\r\nhttps://c.example/c.ics\r\n"),
			["https://a.example/a.ics", "https://b.example/b.ics", "https://c.example/c.ics"]
		);
		assert_eq!(parse_urls("https://a.example/a.ics\nhttps://a.example/a.ics\n"), ["https://a.example/a.ics"], "an address written twice is fetched once");

	}

	#[test]
	fn a_colour_after_an_address_is_the_calendars_own() {

		let Feeds = parse_feeds("https://a.example/a.ics\nhttps://b.example/b.ics #30D158\r\nwebcal://c.example/c.ics\t#ff453a \n");
		assert_eq!(
			Feeds,
			[("https://a.example/a.ics".to_string(), None), ("https://b.example/b.ics".to_string(), Some(0x30D158)), ("webcal://c.example/c.ics".to_string(), Some(0xFF453A))]
		);
		assert_eq!(parse_feeds("https://a.example/a.ics #green"), [("https://a.example/a.ics".to_string(), None)], "a colour that can't be read does not lose the calendar");
		assert_eq!(parse_feeds("https://a.example/a.ics#30D158"), [("https://a.example/a.ics#30D158".to_string(), None)], "without a space it is part of the address");
		assert_eq!(parse_urls("https://a.example/a.ics #30D158\nhttps://a.example/a.ics"), ["https://a.example/a.ics"], "the same calendar, once");

	}

	fn occ(Day: u32, Hour: Option<u32>, Summary: &str, Location: &str) -> Occurrence {
		Occurrence {
			day: NaiveDate::from_ymd_opt(2026, 12, Day).unwrap(),
			time: Hour.map(|H| NaiveTime::from_hms_opt(H, 0, 0).unwrap()),
			summary: Summary.to_string(),
			location: Location.to_string(),
		}
	}

	#[test]
	fn events_of_several_feeds_are_merged_in_time_order_and_shown_once() {

		let Personal = vec![occ(18, Some(12), "Team lunch", ""), occ(16, Some(10), "Dentist appointment", "Clinic")];
		let Holidays = vec![occ(16, None, "Winter holiday", ""), occ(16, Some(10), "Dentist appointment", "Clinic")];
		let Merged = merge(vec![Personal, Holidays]);
		assert_eq!(
			Merged.iter().map(|d| d.event.summary.as_str()).collect::<Vec<_>>(),
			["Winter holiday", "Dentist appointment", "Team lunch"],
			"all-day first, then by time, the shared event once"
		);
		assert_eq!(Merged.iter().map(|d| d.feeds.clone()).collect::<Vec<_>>(), [vec![1], vec![0, 1], vec![0]], "each knows its calendars (issue 3589)");
		assert!(merge(Vec::new()).is_empty());
		assert_eq!(merge(vec![Vec::new(), vec![occ(16, None, "Winter holiday", "")]]).len(), 1, "an empty feed does not hide the others");

	}
}
