use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Weekday};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
	Day(NaiveDate),
	Local(NaiveDateTime),
	Utc(NaiveDateTime),
}

impl When {
	fn local(self, OffsetMinutes: i32) -> (NaiveDate, Option<NaiveTime>) {
		match self {
			When::Day(D) => (D, None),
			When::Local(t) => (t.date(), Some(t.time())),
			When::Utc(t) => {
				let L = t + Duration::minutes(i64::from(OffsetMinutes));
				(L.date(), Some(L.time()))
			}
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
	Daily,
	Weekly,
	Monthly,
	Yearly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
	pub freq: Freq,
	pub interval: u32,
	pub count: Option<u32>,
	pub until: Option<When>,
	pub by_day: Vec<(i32, Weekday)>,
	pub by_month_day: Vec<i32>,
	pub by_month: Vec<u32>,
	pub by_set_pos: Vec<i32>,
	pub week_start: Weekday,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
	pub uid: String,
	pub summary: String,
	pub location: String,
	pub start: When,
	pub end_day: Option<NaiveDate>,
	pub rule: Option<Rule>,
	pub except: Vec<When>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
	pub day: NaiveDate,
	pub time: Option<NaiveTime>,
	pub summary: String,
	pub location: String,
}

pub fn parse(Text: &str) -> Vec<Event> {

	let mut Events = Vec::new();
	let mut Moved: Vec<(String, When)> = Vec::new();
	let mut Cur: Option<Draft> = None;
	let mut Inner: Option<String> = None;
	for Line in unfold(Text) {
		let Some((Name, Params, Value)) = split_property(&Line) else { continue };
		match (Name.as_str(), &mut Cur) {
			("BEGIN", None) if Value.eq_ignore_ascii_case("VEVENT") => Cur = Some(Draft::default()),
			("END", Some(_)) if Value.eq_ignore_ascii_case("VEVENT") => {
				let D = Cur.take().unwrap_or_default();
				Inner = None;
				if D.cancelled {
					if let Some(Day) = D.recurrence_id {
						Moved.push((D.uid.clone(), Day));
					}
					continue;
				}
				if let Some(Day) = D.recurrence_id {
					Moved.push((D.uid.clone(), Day));
				}
				if let Some(Start) = D.start {
					Events.push(Event {
						uid: D.uid,
						summary: D.summary,
						location: D.location,
						start: Start,
						end_day: D.end_day,
						rule: if D.recurrence_id.is_some() { None } else { D.rule },
						except: D.except,
					});
				}
			}
			("END", Some(_)) if Inner.as_ref().is_some_and(|Part| Value.eq_ignore_ascii_case(Part)) => Inner = None,
			(_, Some(_)) if Inner.is_some() => {}
			("BEGIN", Some(_)) if !Value.eq_ignore_ascii_case("VEVENT") => Inner = Some(Value),
			(_, Some(D)) => D.take(&Name, &Params, &Value),
			_ => {}
		}
	}
	for E in Events.iter_mut().filter(|E| E.rule.is_some()) {
		for (Uid, Day) in &Moved {
			if *Uid == E.uid && !E.except.contains(Day) {
				E.except.push(*Day);
			}
		}
	}
	Events

}

#[derive(Default)]
struct Draft {
	uid: String,
	summary: String,
	location: String,
	start: Option<When>,
	end_day: Option<NaiveDate>,
	duration_days: Option<i64>,
	rule: Option<Rule>,
	except: Vec<When>,
	recurrence_id: Option<When>,
	cancelled: bool,
}

impl Draft {
	fn take(&mut self, Name: &str, Params: &str, Value: &str) {
		match Name {
			"UID" => self.uid = Value.to_string(),
			"SUMMARY" => self.summary = unescape(Value),
			"LOCATION" => self.location = unescape(Value),
			"STATUS" => self.cancelled = Value.eq_ignore_ascii_case("CANCELLED"),
			"DTSTART" => {
				self.start = when(Params, Value);
				self.apply_duration();
			}
			"DTEND" => {
				if let Some(When::Day(D)) = when(Params, Value) {
					self.end_day = Some(D);
				}
			}
			"DURATION" => {
				self.duration_days = whole_days(Value);
				self.apply_duration();
			}
			"RRULE" => self.rule = rule(Value),
			"EXDATE" => {
				for Part in Value.split(',') {
					if let Some(W) = when(Params, Part) {
						self.except.push(W);
					}
				}
			}
			"RECURRENCE-ID" => self.recurrence_id = when(Params, Value),
			_ => {}
		}
	}

	fn apply_duration(&mut self) {
		if let (Some(When::Day(D)), Some(n)) = (self.start, self.duration_days) {
			self.end_day = Duration::try_days(n).and_then(|n| D.checked_add_signed(n));
		}
	}
}

pub fn occurrences(Events: &[Event], From: NaiveDate, To: NaiveDate, OffsetMinutes: i32) -> Vec<Occurrence> {

	let mut Out = Vec::new();
	for E in Events {
		let (FirstDay, Time) = E.start.local(OffsetMinutes);
		let Span = match (E.start, E.end_day) {
			(When::Day(S), Some(End)) => (End - S).num_days().clamp(1, 366i64),
			_ => 1,
		};
		let mut Push = |Start: NaiveDate| {
			for K in 0..Span {
				let Day = Start + Duration::days(K);
				if Day >= From && Day <= To {
					Out.push(Occurrence { day: Day, time: Time, summary: E.summary.clone(), location: E.location.clone() });
				}
			}
		};
		match &E.rule {
			None => Push(FirstDay),
			Some(R) => {
				let Except: Vec<NaiveDate> = E.except.iter().map(|W| W.local(OffsetMinutes).0).collect();
				let Until = R.until.map(|U| U.local(OffsetMinutes).0);
				for Start in starts(FirstDay, R, Until, To) {
					if !Except.contains(&Start) && Start + Duration::days(Span - 1) >= From {
						Push(Start);
					}
				}
			}
		}
	}
	Out.sort_by(|A, B| (A.day, A.time.is_some(), A.time).cmp(&(B.day, B.time.is_some(), B.time)));
	Out

}

fn starts(First: NaiveDate, R: &Rule, Until: Option<NaiveDate>, To: NaiveDate) -> Vec<NaiveDate> {

	let mut Out = Vec::new();
	let mut Days = Vec::new();
	let Last = Until.map_or(To, |U| U.min(To));
	for Step in 0..50_000u32 {
		Days.clear();
		let Some(Begin) = period(First, R, i64::from(Step) * i64::from(R.interval.max(1)), &mut Days) else { break };
		if Begin > Last {
			break;
		}
		for (I, &Day) in Days.iter().enumerate() {
			if Day < First || !(R.by_set_pos.is_empty() || R.by_set_pos.iter().any(|&n| is_nth(n, I, Days.len()))) {
				continue;
			}
			if Day > Last || R.count.is_some_and(|C| Out.len() >= C as usize) {
				return Out;
			}
			Out.push(Day);
		}
	}
	Out

}

fn period(First: NaiveDate, R: &Rule, n: i64, Days: &mut Vec<NaiveDate>) -> Option<NaiveDate> {
	match R.freq {
		Freq::Daily => {
			let Day = First.checked_add_signed(Duration::try_days(n)?)?;
			let Kept = (R.by_day.is_empty() || R.by_day.iter().any(|&(_, W)| W == Day.weekday())) && in_months(R, Day) && on_month_days(R, Day);
			Days.extend(Kept.then_some(Day));
			Some(Day)
		}
		Freq::Weekly => {
			let Back = Duration::days(i64::from(First.weekday().days_since(R.week_start)));
			let Week = First.checked_sub_signed(Back)?.checked_add_signed(Duration::try_weeks(n)?)?;
			let Named = |D: Weekday| if R.by_day.is_empty() { D == First.weekday() } else { R.by_day.iter().any(|&(_, W)| W == D) };
			Days.extend(Week.iter_days().take(7).filter(|D| Named(D.weekday()) && in_months(R, *D)));
			Some(Week)
		}
		Freq::Monthly => {
			let Month = add_months(First.with_day(1)?, n)?;
			if in_months(R, Month) {
				name_days(Month, usize::from(Month.num_days_in_month()), First, R, Days);
			}
			Some(Month)
		}
		Freq::Yearly => {
			let Year = add_months(First.with_day(1)?.with_month(1)?, n.checked_mul(12)?)?;
			if R.by_month.is_empty() && !(R.by_day.is_empty() && R.by_month_day.is_empty()) {
				name_days(Year, 365 + usize::from(Year.leap_year()), First, R, Days);
			} else {
				for M in (1..=12).filter(|M| if R.by_month.is_empty() { *M == First.month() } else { R.by_month.contains(M) }) {
					let Month = add_months(Year, i64::from(M) - 1)?;
					name_days(Month, usize::from(Month.num_days_in_month()), First, R, Days);
				}
			}
			Some(Year)
		}
	}
}

fn name_days(Begin: NaiveDate, Len: usize, First: NaiveDate, R: &Rule, Days: &mut Vec<NaiveDate>) {

	if R.by_day.is_empty() && R.by_month_day.is_empty() {
		Days.extend(Begin.with_day(First.day()));
		return;
	}
	for (I, D) in Begin.iter_days().take(Len).enumerate() {
		let (Before, After) = (I / 7, (Len - 1 - I) / 7);
		let OnDay = |&(n, W): &(i32, Weekday)| W == D.weekday() && (n == 0 || is_nth(n, Before, Before + 1 + After));
		if (R.by_day.is_empty() || R.by_day.iter().any(OnDay)) && on_month_days(R, D) {
			Days.push(D);
		}
	}

}

fn is_nth(n: i32, I: usize, Len: usize) -> bool {
	n.unsigned_abs() as usize == if n > 0 { I + 1 } else { Len - I }
}

fn in_months(R: &Rule, D: NaiveDate) -> bool {
	R.by_month.is_empty() || R.by_month.contains(&D.month())
}

fn on_month_days(R: &Rule, D: NaiveDate) -> bool {
	R.by_month_day.is_empty() || R.by_month_day.iter().any(|&n| is_nth(n, D.day0() as usize, usize::from(D.num_days_in_month())))
}

fn add_months(D: NaiveDate, n: i64) -> Option<NaiveDate> {

	let Total = n.checked_add(i64::from(D.year()) * 12 + i64::from(D.month0()))?;
	NaiveDate::from_ymd_opt(i32::try_from(Total.div_euclid(12)).ok()?, Total.rem_euclid(12) as u32 + 1, D.day())

}

fn unfold(Text: &str) -> Vec<String> {

	let mut Out: Vec<String> = Vec::new();
	for Raw in Text.split('\n') {
		let Line = Raw.strip_suffix('\r').unwrap_or(Raw);
		match Line.strip_prefix([' ', '\t']) {
			Some(Rest) if !Out.is_empty() => Out.last_mut().unwrap().push_str(Rest),
			_ => Out.push(Line.to_string()),
		}
	}
	Out

}

fn split_property(Line: &str) -> Option<(String, String, String)> {

	let mut Quoted = false;
	let Colon = Line.char_indices().find(|&(_, C)| {
		if C == '"' {
			Quoted = !Quoted;
		}
		C == ':' && !Quoted
	})?;
	let (Head, Value) = (&Line[..Colon.0], &Line[Colon.0 + 1..]);
	let (Name, Params) = Head.split_once(';').unwrap_or((Head, ""));
	Some((Name.trim().to_ascii_uppercase(), Params.to_string(), Value.trim().to_string()))

}

fn unescape(V: &str) -> String {

	let mut Out = String::with_capacity(V.len());
	let mut Chars = V.chars();
	while let Some(C) = Chars.next() {
		if C != '\\' {
			Out.push(C);
			continue;
		}
		match Chars.next() {
			Some('n' | 'N') => Out.push('\n'),
			Some(Other) => Out.push(Other),
			None => {}
		}
	}
	Out

}

fn when(Params: &str, Value: &str) -> Option<When> {

	let V = Value.trim();
	let DateOnly = Params.to_ascii_uppercase().contains("VALUE=DATE") && !Params.to_ascii_uppercase().contains("VALUE=DATE-TIME");
	if DateOnly || V.len() == 8 {
		return NaiveDate::parse_from_str(V.get(..8.min(V.len()))?, "%Y%m%d").ok().map(When::Day);
	}
	let (Body, Utc) = match V.strip_suffix(['Z', 'z']) {
		Some(B) => (B, true),
		None => (V, false),
	};
	let t = NaiveDateTime::parse_from_str(Body, "%Y%m%dT%H%M%S").ok()?;
	Some(if Utc { When::Utc(t) } else { When::Local(t) })

}

fn whole_days(V: &str) -> Option<i64> {

	let V = V.trim().trim_start_matches('+');
	let Body = V.strip_prefix('P')?;
	if Body.contains('T') {
		return None;
	}
	if let Some(W) = Body.strip_suffix('W') {
		return W.parse::<i64>().ok().and_then(|W| W.checked_mul(7));
	}
	Body.strip_suffix('D')?.parse::<i64>().ok()

}

fn rule(V: &str) -> Option<Rule> {

	let mut Freq = None;
	let (mut Interval, mut Count, mut Until, mut WeekStart) = (1u32, None, None, Weekday::Mon);
	let (mut ByDay, mut ByMonthDay, mut ByMonth, mut BySetPos) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	let mut Unread = false;
	for Part in V.split(';') {
		let (K, Val) = Part.split_once('=')?;
		match K.trim().to_ascii_uppercase().as_str() {
			"FREQ" => {
				Freq = match Val.trim().to_ascii_uppercase().as_str() {
					"DAILY" => Some(Freq::Daily),
					"WEEKLY" => Some(Freq::Weekly),
					"MONTHLY" => Some(Freq::Monthly),
					"YEARLY" => Some(Freq::Yearly),
					_ => None,
				}
			}
			"INTERVAL" => Interval = Val.trim().parse().unwrap_or(1),
			"COUNT" => Count = Val.trim().parse().ok(),
			"UNTIL" => Until = when("", Val),
			"WKST" => WeekStart = weekday(Val.trim()).unwrap_or(Weekday::Mon),
			"BYDAY" => ByDay = nth_weekdays(Val),
			"BYMONTHDAY" => ByMonthDay = numbers(Val, -31..=31),
			"BYMONTH" => ByMonth = numbers(Val, 1..=12),
			"BYSETPOS" => BySetPos = numbers(Val, -366..=366),
			"BYYEARDAY" | "BYWEEKNO" => Unread = true,
			_ => {}
		}
	}
	let Freq = Freq?;
	if Unread && Freq == Freq::Yearly {
		(ByDay, ByMonthDay, ByMonth, BySetPos) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
	}
	Some(Rule { freq: Freq, interval: Interval, count: Count, until: Until, by_day: ByDay, by_month_day: ByMonthDay, by_month: ByMonth, by_set_pos: BySetPos, week_start: WeekStart })

}

fn numbers<T: std::str::FromStr + Ord>(List: &str, Range: std::ops::RangeInclusive<T>) -> Vec<T> {

	let mut Out: Vec<T> = List.split(',').filter_map(|n| n.trim().parse().ok()).filter(|n| Range.contains(n)).collect();
	Out.sort_unstable();
	Out.dedup();
	Out

}

fn nth_weekdays(List: &str) -> Vec<(i32, Weekday)> {

	let mut Out: Vec<(i32, Weekday)> = List.split(',').filter_map(|D| nth_weekday(D.trim())).filter(|(n, _)| (-53..=53).contains(n)).collect();
	Out.sort_unstable_by_key(|(n, W)| (*n, W.num_days_from_monday()));
	Out.dedup();
	Out

}

fn nth_weekday(V: &str) -> Option<(i32, Weekday)> {

	let (n, Day) = V.split_at_checked(V.len().checked_sub(2)?)?;
	Some((if n.is_empty() { 0 } else { n.parse().ok()? }, weekday(Day)?))

}

fn weekday(V: &str) -> Option<Weekday> {
	Some(match V.to_ascii_uppercase().as_str() {
		"MO" => Weekday::Mon,
		"TU" => Weekday::Tue,
		"WE" => Weekday::Wed,
		"TH" => Weekday::Thu,
		"FR" => Weekday::Fri,
		"SA" => Weekday::Sat,
		"SU" => Weekday::Sun,
		_ => return None,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn d(Y: i32, M: u32, Day: u32) -> NaiveDate {
		NaiveDate::from_ymd_opt(Y, M, Day).unwrap()
	}

	fn days(Occ: &[Occurrence]) -> Vec<NaiveDate> {
		Occ.iter().map(|O| O.day).collect()
	}

	#[test]
	fn a_published_calendar_is_read_into_its_days() {

		let Events = parse("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Dentist\\, Dr. Ay\r\nLOCATION:Erzincan\r\nDTSTART:20261207T090000Z\r\nDTEND:20261207T100000Z\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nSUMMARY:Holiday trip that has a long\r\n  name folded\r\nDTSTART;VALUE=DATE:20261210\r\nDTEND;VALUE=DATE:20261213\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Gym\r\nDTSTART;TZID=Europe/Istanbul:20261201T180000\r\nRRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20261231T000000Z\r\nEXDATE;TZID=Europe/Istanbul:20261208T180000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nSUMMARY:Gym (moved)\r\nRECURRENCE-ID;TZID=Europe/Istanbul:20261215T180000\r\nDTSTART;TZID=Europe/Istanbul:20261216T190000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nSUMMARY:Birthday\r\nDTSTART;VALUE=DATE:19920229\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:e\r\nSUMMARY:Called off\r\nSTATUS:CANCELLED\r\nDTSTART:20261209T120000\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n");
		assert_eq!(Events.len(), 5, "the cancelled one is left out");
		let Dec = occurrences(&Events, d(2026, 12, 1), d(2026, 12, 31), 180);
		let Of = |Name: &str| Dec.iter().filter(|O| O.summary == Name).map(|O| O.day).collect::<Vec<_>>();
		let Dentist = Dec.iter().find(|O| O.summary == "Dentist, Dr. Ay").unwrap();
		assert_eq!((Dentist.day, Dentist.time), (d(2026, 12, 7), NaiveTime::from_hms_opt(12, 0, 0)));
		assert_eq!(Dentist.location, "Erzincan");
		assert_eq!(Of("Holiday trip that has a long name folded"), [d(2026, 12, 10), d(2026, 12, 11), d(2026, 12, 12)]);
		assert_eq!(Of("Gym"), [d(2026, 12, 1), d(2026, 12, 3), d(2026, 12, 10), d(2026, 12, 17), d(2026, 12, 22), d(2026, 12, 24), d(2026, 12, 29), d(2026, 12, 31)]);
		assert_eq!(Of("Gym (moved)"), [d(2026, 12, 16)]);
		assert!(Of("Birthday").is_empty(), "29 February: not in 2026");
		let Feb = occurrences(&Events, d(2028, 2, 1), d(2028, 2, 29), 180);
		assert_eq!(days(&Feb.iter().filter(|O| O.summary == "Birthday").cloned().collect::<Vec<_>>()), [d(2028, 2, 29)]);

	}

	#[test]
	fn whole_day_events_come_first_and_counts_and_intervals_hold() {

		let Text = "BEGIN:VEVENT\nSUMMARY:late\nDTSTART:20261205T200000\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:all day\nDTSTART;VALUE=DATE:20261205\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:early\nDTSTART:20261205T080000\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:every other day, 3 times\nDTSTART;VALUE=DATE:20261201\nRRULE:FREQ=DAILY;INTERVAL=2;COUNT=3\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:monthly on the 31st\nDTSTART;VALUE=DATE:20260131\nRRULE:FREQ=MONTHLY\nEND:VEVENT\n";
		let Events = parse(Text);
		let Day = occurrences(&Events, d(2026, 12, 5), d(2026, 12, 5), 0);
		let Names: Vec<&str> = Day.iter().map(|O| O.summary.as_str()).collect();
		assert_eq!(Names, ["all day", "every other day, 3 times", "early", "late"]);
		let Dec = occurrences(&Events, d(2026, 12, 1), d(2026, 12, 31), 0);
		assert_eq!(Dec.iter().filter(|O| O.summary.starts_with("every")).map(|O| O.day).collect::<Vec<_>>(), [d(2026, 12, 1), d(2026, 12, 3), d(2026, 12, 5)]);
		let Year = occurrences(&Events, d(2026, 1, 1), d(2026, 12, 31), 0);
		assert_eq!(Year.iter().filter(|O| O.summary.starts_with("monthly")).count(), 7, "only the months with a 31st");

	}

	#[test]
	fn a_series_in_utc_skips_and_ends_on_the_pcs_own_days() {

		let Text = "BEGIN:VEVENT\nUID:w\nSUMMARY:Choir\nDTSTART;TZID=America/New_York:20261201T210000\n\
RRULE:FREQ=DAILY;UNTIL=20261206T045959Z\nEXDATE:20261203T020000Z\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:w\nSUMMARY:Choir (moved)\nRECURRENCE-ID:20261204T020000Z\nDTSTART;TZID=America/New_York:20261210T210000\nEND:VEVENT\n";
		let Dec = occurrences(&parse(Text), d(2026, 12, 1), d(2026, 12, 31), -300);
		let Of = |Name: &str| Dec.iter().filter(|O| O.summary == Name).map(|O| O.day).collect::<Vec<_>>();
		assert_eq!(Of("Choir"), [d(2026, 12, 1), d(2026, 12, 4), d(2026, 12, 5)]);
		assert_eq!(Of("Choir (moved)"), [d(2026, 12, 10)]);

	}

	#[test]
	fn a_reminder_in_an_event_leaves_the_events_own_texts() {

		let Text = "BEGIN:VEVENT\nUID:g\nSUMMARY:Dentist\nDTSTART;VALUE=DATE:20261201\nRRULE:FREQ=WEEKLY;COUNT=3\n\
BEGIN:VALARM\nACTION:EMAIL\nUID:reminder-1\nSUMMARY:Alarm notification\nDESCRIPTION:This is an event reminder\nTRIGGER:-P1D\nREPEAT:2\nDURATION:P2D\nEND:VALARM\n\
LOCATION:Erzincan\nEND:VEVENT\n\
BEGIN:VEVENT\nUID:g\nSUMMARY:Dentist (moved)\nRECURRENCE-ID;VALUE=DATE:20261208\nDTSTART;VALUE=DATE:20261209\nEND:VEVENT\n";
		let Dec = occurrences(&parse(Text), d(2026, 12, 1), d(2026, 12, 31), 0);
		let Got: Vec<(NaiveDate, &str, &str)> = Dec.iter().map(|O| (O.day, O.summary.as_str(), O.location.as_str())).collect();
		assert_eq!(Got, [(d(2026, 12, 1), "Dentist", "Erzincan"), (d(2026, 12, 9), "Dentist (moved)", ""), (d(2026, 12, 15), "Dentist", "Erzincan")]);
		let Two = parse("BEGIN:VEVENT\nSUMMARY:a\nDTSTART:20261201T090000\nBEGIN:VALARM\nSUMMARY:x\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:b\nDTSTART:20261202T090000\nEND:VEVENT\n");
		assert_eq!(Two.iter().map(|e| e.summary.as_str()).collect::<Vec<_>>(), ["a", "b"]);

	}

	#[test]
	#[ignore]
	fn a_real_feed_from_a_file() {

		let Ok(Path) = std::env::var("FW_ICS_FILE") else { return };
		let Text = std::fs::read_to_string(Path).unwrap();
		let Events = parse(&Text);
		println!("{} events (VEVENTs in the file: {})", Events.len(), Text.matches("BEGIN:VEVENT").count());
		for O in occurrences(&Events, d(2026, 12, 1), d(2027, 1, 31), 180) {
			println!("{} {:?} {}", O.day, O.time, O.summary);
		}

	}

	#[test]
	fn a_series_falls_on_the_days_its_rule_names() {

		let DaysOf = |Start: &str, Rule: &str, To: NaiveDate| {
			let Text = format!("BEGIN:VEVENT\nSUMMARY:x\nDTSTART;VALUE=DATE:{Start}\nRRULE:{Rule}\nEND:VEVENT\n");
			days(&occurrences(&parse(&Text), d(2026, 1, 1), To, 0))
		};
		assert_eq!(DaysOf("20261214", "FREQ=MONTHLY;BYDAY=2MO", d(2027, 3, 31)), [d(2026, 12, 14), d(2027, 1, 11), d(2027, 2, 8), d(2027, 3, 8)]);
		assert_eq!(DaysOf("20261225", "FREQ=MONTHLY;BYDAY=-1FR", d(2027, 2, 28)), [d(2026, 12, 25), d(2027, 1, 29), d(2027, 2, 26)]);
		assert_eq!(DaysOf("20270129", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3", d(2027, 12, 31)), [d(2027, 1, 29), d(2027, 2, 26), d(2027, 3, 31)]);
		assert_eq!(DaysOf("20261231", "FREQ=MONTHLY;BYMONTHDAY=-1", d(2027, 3, 31)), [d(2026, 12, 31), d(2027, 1, 31), d(2027, 2, 28), d(2027, 3, 31)]);
		assert_eq!(DaysOf("20261201", "FREQ=MONTHLY;BYMONTHDAY=1,15", d(2027, 1, 31)), [d(2026, 12, 1), d(2026, 12, 15), d(2027, 1, 1), d(2027, 1, 15)]);
		assert_eq!(DaysOf("20261126", "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", d(2028, 12, 31)), [d(2026, 11, 26), d(2027, 11, 25), d(2028, 11, 23)]);
		assert_eq!(DaysOf("20260610", "FREQ=YEARLY;BYMONTH=6,12", d(2027, 6, 30)), [d(2026, 6, 10), d(2026, 12, 10), d(2027, 6, 10)]);
		assert_eq!(DaysOf("20260105", "FREQ=YEARLY;BYDAY=1MO", d(2027, 12, 31)), [d(2026, 1, 5), d(2027, 1, 4)]);
		assert_eq!(DaysOf("20261203", "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR", d(2026, 12, 8)), [d(2026, 12, 3), d(2026, 12, 4), d(2026, 12, 7), d(2026, 12, 8)]);
		assert_eq!(DaysOf("20261206", "FREQ=WEEKLY;WKST=SU;INTERVAL=2;BYDAY=SU,MO", d(2026, 12, 31)), [d(2026, 12, 6), d(2026, 12, 7), d(2026, 12, 20), d(2026, 12, 21)]);
		assert_eq!(DaysOf("20260511", "FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO", d(2027, 12, 31)), [d(2026, 5, 11), d(2027, 5, 11)]);

	}

	#[test]
	fn a_rule_keeps_each_part_once_and_only_what_a_calendar_has() {

		let Long = format!("FREQ=YEARLY;BYDAY={}-1FR,MO,MO,54TU;BYMONTHDAY=32,1,-31,1,-32;BYMONTH=13,12,0,12;BYSETPOS=367,-1,-1", "99MO,".repeat(1000));
		let R = rule(&Long).unwrap();
		assert_eq!(R.by_day, [(-1, Weekday::Fri), (0, Weekday::Mon)]);
		assert_eq!((R.by_month_day, R.by_month, R.by_set_pos), (vec![-31, 1], vec![12], vec![-1]));

	}

	#[test]
	fn broken_text_never_panics() {

		for t in ["", "BEGIN:VEVENT", "BEGIN:VEVENT\nDTSTART:garbage\nEND:VEVENT", "BEGIN:VEVENT\nDTSTART;VALUE=DATE:2026\nRRULE:FREQ=DAILY;INTERVAL=0\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:29991231\nRRULE:FREQ=WEEKLY;BYDAY=XX,2MO\nEND:VEVENT", "END:VEVENT\nSUMMARY:x",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:€€€\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nRRULE:FREQ=DAILY;INTERVAL=4294967295\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nRRULE:FREQ=YEARLY;INTERVAL=4294967295\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nDURATION:P999999999999999999W\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nRRULE:FREQ=MONTHLY;BYDAY=0MO,9TU,-2147483648WE,MO€,€,M;BYMONTHDAY=0,99,-99;BYSETPOS=0,-400\nEND:VEVENT",
			"BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nRRULE:FREQ=YEARLY;BYMONTH=0,13;BYDAY=;BYMONTHDAY=;WKST=XX\nEND:VEVENT"] {
			let E = parse(t);
			let _ = occurrences(&E, d(2026, 1, 1), d(2026, 12, 31), 0);
		}
		let E = parse("BEGIN:VEVENT\nDTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:29991231\nEND:VEVENT");
		assert_eq!(occurrences(&E, d(2026, 1, 1), d(2030, 12, 31), 0).len(), 366i64 as usize);

	}
}
