use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use fw_win::tasklist::{self, Changes, Task, TaskWatch};

pub type Groups = Vec<(String, Vec<Task>)>;

const FRESH: Duration = Duration::from_secs(1);

struct Feed {
	listeners: Vec<UnboundedSender<()>>,
	watch: Option<TaskWatch>,
}

static FEED: Mutex<Feed> = Mutex::new(Feed { listeners: Vec::new(), watch: None });
static EVENTS: AtomicU64 = AtomicU64::new(0);

static ALL_DESKTOPS: AtomicBool = AtomicBool::new(false);

pub fn set_all_desktops(On: bool) {
	if ALL_DESKTOPS.swap(On, Ordering::SeqCst) != On {
		EVENTS.fetch_add(1, Ordering::SeqCst);
	}
}

fn list() -> Groups {
	fw_win::dock::identity::running_groups_on(ALL_DESKTOPS.load(Ordering::SeqCst))
}

struct Listing {
	events: u64,
	at: Instant,
	groups: Groups,
}

static LISTING: Mutex<Option<Listing>> = Mutex::new(None);

pub fn subscribe(Tx: UnboundedSender<()>) {

	let mut Feed = FEED.lock().unwrap_or_else(|P| P.into_inner());
	Feed.listeners.push(Tx);
	if Feed.watch.is_none() {
		Feed.watch = tasklist::watch(on_change).map_err(|E| log::warn!("dock: cannot watch the task windows: {E:#}")).ok();
		fw_win::dock::attention::start(|| on_change(Changes { list: false, titles: false, active: true }));
		fw_win::dock::badges::on_change(|| on_change(Changes { list: false, titles: false, active: true }));
		fw_win::dock::iconwatch::start(|| on_change(Changes { list: false, titles: false, active: true }));
		fw_win::dock::toastpos::start();
	}

}

fn on_change(changes: Changes) {

	if !(changes.list || changes.active || (changes.titles && super::thin::window_titles())) {
		return;
	}
	EVENTS.fetch_add(1, Ordering::SeqCst);
	{
		let mut Feed = FEED.lock().unwrap_or_else(|P| P.into_inner());
		Feed.listeners.retain(|Tx| Tx.unbounded_send(()).is_ok());
	}
	super::thin::task_changed();
	if changes.list {
		fw_win::dock::system::check_fullscreen_now();
		super::open_here::task_changed();
	}

}

pub fn window_changed_monitor() {
	on_change(Changes { list: false, titles: false, active: true });
}

fn reusable(AtEvents: u64, NowEvents: u64, Age: Duration) -> bool {
	AtEvents == NowEvents && Age < FRESH
}

pub fn running_groups(Shared: bool) -> Groups {

	if !Shared {
		LISTING.lock().unwrap_or_else(|P| P.into_inner()).take();
		return list();
	}
	let mut Cache = LISTING.lock().unwrap_or_else(|P| P.into_inner());
	let Seen = EVENTS.load(Ordering::SeqCst);
	if let Some(L) = Cache.as_ref()
		&& reusable(L.events, Seen, L.at.elapsed())
	{
		return L.groups.clone();
	}
	let Groups = list();
	*Cache = Some(Listing { events: Seen, at: Instant::now(), groups: Groups.clone() });
	Groups

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_listing_is_reused_only_when_no_event_came_and_it_is_young() {

		assert!(reusable(5, 5, Duration::from_millis(30)), "the second dock takes the first one's answer");
		assert!(!reusable(5, 6, Duration::from_millis(30)), "a window event since: list again");
		assert!(!reusable(5, 5, FRESH), "a watch that never speaks does not keep a listing for ever");
		assert!(!reusable(5, 5, Duration::from_secs(30)));

	}

	#[test]
	fn an_island_that_is_gone_drops_out_of_the_listeners() {

		let (TxLive, mut RxLive) = futures::channel::mpsc::unbounded::<()>();
		let (TxGone, RxGone) = futures::channel::mpsc::unbounded::<()>();
		drop(RxGone);
		let mut Listeners = vec![TxLive, TxGone];
		Listeners.retain(|Tx| Tx.unbounded_send(()).is_ok());
		assert_eq!(Listeners.len(), 1);
		assert!(RxLive.try_recv().is_ok(), "the live one was told");

	}
}
