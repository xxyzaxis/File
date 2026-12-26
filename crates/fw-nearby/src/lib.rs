mod discovery;
mod identity;
mod proto;
mod tls;
mod transfer;
mod trust;

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;

pub use transfer::PART;

#[derive(Clone, Debug)]
pub struct Config {
	pub name: String,
	pub os: String,
	pub state_dir: String,
	pub inbox: String,
	pub auto_accept_trusted: bool,
	pub port: u16,
	pub discovery: bool,
	pub everyone_minutes: u32,
	pub local_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
	Off,
	Trusted,
	Everyone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
	pub id: String,
	pub name: String,
	pub os: String,
	pub trusted: bool,
	pub link_kind: LinkKind,
	pub link_mbps: u32,
	pub estimate_bps: u64,
	pub estimate_source: EstimateSource,
	pub rtt_ms: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkKind {
	#[default]
	Unknown,
	Wifi,
	Ethernet,
	Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EstimateSource {
	#[default]
	Unknown,
	Link,
	Transfer,
	Measured,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpeedResult {
	pub ok: bool,
	pub up_bps: u64,
	pub down_bps: u64,
	pub rtt_ms: u32,
	pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
	pub id: u64,
	pub transfer: u64,
	pub from_id: String,
	pub from_name: String,
	pub from_os: String,
	pub trusted: bool,
	pub names: Vec<String>,
	pub file_count: u64,
	pub total_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferResult {
	pub ok: bool,
	pub cancelled: bool,
	pub error: Option<String>,
	pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetStatus {
	Ready,
	DiscoveryUnavailable { reason: String },
}

pub trait NearbyListener: Send + Sync {
	fn peers_changed(&self, Peers: Vec<Peer>);
	fn offer(&self, Offer: Offer);
	fn receiving(&self, Offer: Offer);
	fn progress(&self, Transfer: u64, Done: u64, Total: u64);
	fn finished(&self, Transfer: u64, Result: TransferResult);
	fn pairing_code(&self, Peer: String, Code: String);
	fn paired(&self, Peer: String, IsOk: bool);
	fn visibility_changed(&self, Visibility: Visibility);
	fn speed_measured(&self, Peer: String, Result: SpeedResult);
	fn status(&self, Status: NetStatus);
}

#[derive(Debug, thiserror::Error)]
pub enum NearbyError {
	#[error("the network could not be used: {0}")]
	Network(String),
	#[error("no device {0} is known")]
	UnknownPeer(String),
	#[error("{0}")]
	Io(String),
}

pub struct Nearby {
	inner: Arc<Inner>,
	rt: Mutex<Option<tokio::runtime::Runtime>>,
}

impl Nearby {
	pub fn start(Config: Config, Listener: Arc<dyn NearbyListener>) -> Result<Arc<Nearby>, NearbyError> {

		let Net = |E: anyhow::Error| NearbyError::Network(format!("{E:#}"));
		let Dir = PathBuf::from(&Config.state_dir);
		let Me = identity::Identity::load_or_create(&Dir).map_err(|E| NearbyError::Io(format!("{E:#}")))?;
		let Rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("fw-nearby").enable_all().build().map_err(|E| NearbyError::Io(E.to_string()))?;
		let Server = tls::server_config(&Me).map_err(Net)?;
		let Client = tls::client_config(&Me).map_err(Net)?;
		let Endpoint = {
			let _guard = Rt.enter();
			quinn::Endpoint::server(Server, SocketAddr::from((if Config.local_only { [127, 0, 0, 1] } else { [0, 0, 0, 0] }, Config.port))).map_err(|E| NearbyError::Network(E.to_string()))?
		};
		let Inner = Arc::new(Inner {
			trust: Mutex::new(trust::TrustStore::load(&Dir)),
			vis: AtomicU8::new(Visibility::Trusted as u8),
			vis_epoch: AtomicU64::new(0),
			peers: Mutex::new(HashMap::new()),
			offers: Mutex::new(HashMap::new()),
			pairings: Mutex::new(HashMap::new()),
			asking: Mutex::new(HashSet::new()),
			link: Mutex::new((LinkKind::Unknown, 0)),
			known: Mutex::new(HashMap::new()),
			measuring: Mutex::new(HashSet::new()),
			speed_tests: Mutex::new(SpeedTests::default()),
			conns: Mutex::new(HashMap::new()),
			cancelled: Mutex::new(HashSet::new()),
			next: AtomicU64::new(1),
			discovery: Mutex::new(None),
			cfg: Config,
			me: Me,
			listener: Listener,
			endpoint: Endpoint,
			client: Client,
		});
		let Accept = Inner.clone();
		Rt.spawn(async move {
			let BeforeHello = Arc::new(tokio::sync::Semaphore::new(16usize));
			while let Some(Incoming) = Accept.endpoint.accept().await {
				if Accept.visibility() == Visibility::Off {
					Incoming.refuse();
					continue;
				}
				let Ok(Permit) = BeforeHello.clone().try_acquire_owned() else {
					Incoming.refuse();
					continue;
				};
				let Inner = Accept.clone();
				tokio::spawn(async move {
					if let Err(E) = transfer::incoming(Inner, Incoming, Permit).await {
						log::info!("nearby: an incoming connection ended: {E:#}");
					}
				});
			}
		});
		if Inner.cfg.discovery {
			match discovery::Discovery::start(Arc::downgrade(&Inner)) {
				Ok(D) => {
					*Inner.discovery.lock().unwrap_or_else(|E| E.into_inner()) = Some(D);
					Inner.advertise();
					Inner.listener.status(NetStatus::Ready);
				}
				Err(E) => Inner.listener.status(NetStatus::DiscoveryUnavailable { reason: format!("{E:#}") }),
			}
		} else {
			Inner.listener.status(NetStatus::Ready);
		}
		Ok(Arc::new(Nearby { inner: Inner, rt: Mutex::new(Some(Rt)) }))

	}

	pub fn id(&self) -> String {
		self.inner.me.id.clone()
	}

	pub fn fingerprint(&self) -> String {
		self.inner.me.fingerprint.clone()
	}

	pub fn port(&self) -> u16 {
		self.inner.endpoint.local_addr().map(|A| A.port()).unwrap_or(0)
	}

	pub fn visibility(&self) -> Visibility {
		self.inner.visibility()
	}

	pub fn set_visibility(&self, V: Visibility) {

		let Epoch = self.inner.vis_epoch.fetch_add(1, Ordering::Relaxed) + 1;
		self.inner.vis.store(V as u8, Ordering::Relaxed);
		self.inner.advertise();
		let Minutes = self.inner.cfg.everyone_minutes;
		if V == Visibility::Everyone && Minutes > 0 {
			let Inner = self.inner.clone();
			self.spawn(async move {
				tokio::time::sleep(std::time::Duration::from_secs(u64::from(Minutes) * 60)).await;
				if Inner.vis_epoch.compare_exchange(Epoch, Epoch + 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
					Inner.vis.store(Visibility::Trusted as u8, Ordering::Relaxed);
					Inner.advertise();
					Inner.listener.visibility_changed(Visibility::Trusted);
				}
			});
		}

	}

	pub fn refresh(&self) {

		self.inner.peers.lock().unwrap_or_else(|E| E.into_inner()).clear();
		self.inner.notify_peers();
		if let Some(D) = self.inner.discovery.lock().unwrap_or_else(|E| E.into_inner()).as_ref()
			&& let Err(E) = D.browse_again(Arc::downgrade(&self.inner))
		{
			log::warn!("nearby: cannot look again: {E:#}");
		}
		self.inner.advertise();

	}

	pub fn peers(&self) -> Vec<Peer> {
		self.inner.peer_list()
	}

	pub fn trusted(&self) -> Vec<Peer> {

		let T = self.inner.trust.lock().unwrap_or_else(|E| E.into_inner());
		T.devices()
			.iter()
			.map(|D| Peer {
				id: D.id.clone(),
				name: D.name.clone(),
				trusted: true,
				estimate_bps: D.speed_bps,
				estimate_source: match (D.speed_bps, D.speed_measured) {
					(0, _) => EstimateSource::Unknown,
					(_, true) => EstimateSource::Measured,
					(_, false) => EstimateSource::Transfer,
				},
				..Default::default()
			})
			.collect()

	}

	pub fn send(&self, PeerId: String, Paths: Vec<String>) -> Result<u64, NearbyError> {

		let Addrs = self.inner.addrs_of(&PeerId).ok_or_else(|| NearbyError::UnknownPeer(PeerId.clone()))?;
		Ok(self.spawn_send(Addrs, PeerId, Paths))

	}

	pub fn send_to_address(&self, Address: String, Paths: Vec<String>) -> Result<u64, NearbyError> {

		let Addr: SocketAddr = Address.parse().map_err(|_| NearbyError::UnknownPeer(Address.clone()))?;
		Ok(self.spawn_send(vec![Addr], String::new(), Paths))

	}

	fn spawn_send(&self, Addrs: Vec<SocketAddr>, PeerId: String, Paths: Vec<String>) -> u64 {

		let Tid = self.inner.next_id();
		let Inner = self.inner.clone();
		let Paths: Vec<PathBuf> = Paths.into_iter().map(PathBuf::from).collect();
		self.spawn(async move {
			let Result = transfer::send(Inner.clone(), Tid, Addrs, PeerId, Paths).await;
			Inner.listener.finished(Tid, Result);
		});
		Tid

	}

	pub fn accept(&self, OfferId: u64, DestDir: String) {
		self.inner.decide(OfferId, Some(PathBuf::from(DestDir)));
	}

	pub fn reject(&self, OfferId: u64) {
		self.inner.decide(OfferId, None);
	}

	pub fn pair(&self, PeerId: String) -> Result<(), NearbyError> {

		let Addrs = self.inner.addrs_of(&PeerId).ok_or_else(|| NearbyError::UnknownPeer(PeerId.clone()))?;
		let Name = self.inner.peers.lock().unwrap_or_else(|E| E.into_inner()).get(&PeerId).map(|S| S.name.clone()).unwrap_or_default();
		let Inner = self.inner.clone();
		self.spawn(transfer::pair_with(Inner, Addrs, PeerId, Name));
		Ok(())

	}

	pub fn set_link(&self, Kind: LinkKind, Mbps: u32) {

		let Moved = {
			let mut L = self.inner.link.lock().unwrap_or_else(|E| E.into_inner());
			let (K0, M0) = *L;
			let Moved = K0 != Kind || (M0 == 0) != (Mbps == 0) || (f64::from(M0) - f64::from(Mbps)).abs() > f64::from(M0) * 0.2;
			if Moved {
				*L = (Kind, Mbps);
			}
			Moved
		};
		if Moved {
			self.inner.advertise();
			self.inner.notify_peers();
		}

	}

	pub fn measure_speed(&self, PeerId: String) -> Result<u64, NearbyError> {

		let Addrs = self.inner.addrs_of(&PeerId).ok_or_else(|| NearbyError::UnknownPeer(PeerId.clone()))?;
		Ok(self.spawn_speed(Addrs, PeerId))

	}

	pub fn measure_speed_address(&self, Address: String, PeerId: String) -> Result<u64, NearbyError> {

		let Addr: SocketAddr = Address.parse().map_err(|_| NearbyError::UnknownPeer(Address.clone()))?;
		Ok(self.spawn_speed(vec![Addr], PeerId))

	}

	fn spawn_speed(&self, Addrs: Vec<SocketAddr>, PeerId: String) -> u64 {

		let Id = self.inner.next_id();
		let Inner = self.inner.clone();
		self.spawn(async move {
			let Result = transfer::speed_test(Inner.clone(), Addrs, PeerId.clone()).await;
			Inner.listener.speed_measured(PeerId, Result);
			Inner.notify_peers();
		});
		Id

	}

	pub fn pair_with_address(&self, Address: String, PeerId: String) -> Result<(), NearbyError> {

		let Addr: SocketAddr = Address.parse().map_err(|_| NearbyError::UnknownPeer(Address.clone()))?;
		let Inner = self.inner.clone();
		self.spawn(transfer::pair_with(Inner, vec![Addr], PeerId, String::new()));
		Ok(())

	}

	pub fn confirm_pairing(&self, Peer: String, IsOk: bool) {
		if let Some(W) = self.inner.pairings.lock().unwrap_or_else(|E| E.into_inner()).remove(&Peer) {
			let _ = W.tx.send(IsOk);
		}
	}

	pub fn forget(&self, PeerId: String) -> Result<(), NearbyError> {

		let mut T = self.inner.trust.lock().unwrap_or_else(|E| E.into_inner());
		T.remove(&PeerId).map_err(|E| NearbyError::Io(E.to_string()))?;
		drop(T);
		self.inner.notify_peers();
		Ok(())

	}

	pub fn cancel(&self, Transfer: u64) {

		self.inner.cancelled.lock().unwrap_or_else(|E| E.into_inner()).insert(Transfer);
		if let Some(C) = self.inner.conns.lock().unwrap_or_else(|E| E.into_inner()).get(&Transfer) {
			C.close(3u32.into(), b"cancelled");
		}

	}

	pub fn stop(&self) {

		if let Some(D) = self.inner.discovery.lock().unwrap_or_else(|E| E.into_inner()).take() {
			D.shutdown();
		}
		self.inner.endpoint.close(0u32.into(), b"stopped");
		if let Some(Rt) = self.rt.lock().unwrap_or_else(|E| E.into_inner()).take() {
			Rt.shutdown_timeout(std::time::Duration::from_secs(2));
		}

	}

	fn spawn(&self, Fut: impl std::future::Future<Output = ()> + Send + 'static) {
		if let Some(Rt) = self.rt.lock().unwrap_or_else(|E| E.into_inner()).as_ref() {
			Rt.spawn(Fut);
		}
	}
}

impl Drop for Nearby {
	fn drop(&mut self) {
		self.stop();
	}
}

#[derive(Clone, Copy)]
pub(crate) struct Known {
	bps: u64,
	source: EstimateSource,
	rtt_ms: u32,
}

#[derive(Default)]
pub(crate) struct SpeedTests {
	running: HashSet<String>,
	last: HashMap<String, std::time::Instant>,
}

struct PairingWait {
	tx: oneshot::Sender<bool>,
	outgoing: bool,
	ticket: u64,
}

pub(crate) fn crossing_winner(Me: &str, Peer: &str, Outgoing: bool) -> bool {
	if Outgoing { Me < Peer } else { Peer < Me }
}

pub(crate) struct Inner {
	pub(crate) cfg: Config,
	pub(crate) me: identity::Identity,
	pub(crate) listener: Arc<dyn NearbyListener>,
	pub(crate) endpoint: quinn::Endpoint,
	pub(crate) client: quinn::ClientConfig,
	trust: Mutex<trust::TrustStore>,
	vis: AtomicU8,
	vis_epoch: AtomicU64,
	peers: Mutex<HashMap<String, discovery::Seen>>,
	offers: Mutex<HashMap<u64, oneshot::Sender<Option<PathBuf>>>>,
	pairings: Mutex<HashMap<String, PairingWait>>,
	asking: Mutex<HashSet<String>>,
	link: Mutex<(LinkKind, u32)>,
	known: Mutex<HashMap<String, Known>>,
	measuring: Mutex<HashSet<String>>,
	speed_tests: Mutex<SpeedTests>,
	conns: Mutex<HashMap<u64, quinn::Connection>>,
	cancelled: Mutex<HashSet<u64>>,
	next: AtomicU64,
	discovery: Mutex<Option<discovery::Discovery>>,
}

impl Inner {
	pub(crate) fn next_id(&self) -> u64 {
		self.next.fetch_add(1, Ordering::Relaxed)
	}

	pub(crate) fn visibility(&self) -> Visibility {
		match self.vis.load(Ordering::Relaxed) {
			0 => Visibility::Off,
			2 => Visibility::Everyone,
			_ => Visibility::Trusted,
		}
	}

	fn advertise(&self) {

		let Vis = match self.visibility() {
			Visibility::Off => None,
			Visibility::Trusted => Some("trusted"),
			Visibility::Everyone => Some("everyone"),
		};
		let Port = self.endpoint.local_addr().map(|A| A.port()).unwrap_or(0);
		let (Kind, Mbps) = *self.link.lock().unwrap_or_else(|E| E.into_inner());
		let Link = discovery::link_text(Kind, Mbps);
		if let Some(D) = self.discovery.lock().unwrap_or_else(|E| E.into_inner()).as_ref()
			&& let Err(E) = D.advertise(&self.me.id, &self.cfg.name, &self.cfg.os, Port, Vis, Link.as_deref())
		{
			log::warn!("nearby: cannot advertise: {E:#}");
		}

	}

	pub(crate) fn trusts(&self, Fingerprint: &str) -> bool {
		self.trust.lock().unwrap_or_else(|E| E.into_inner()).trusts(Fingerprint)
	}

	pub(crate) fn trust_device(&self, Id: &str, Name: &str, Fingerprint: &str) {

		let Name = if Name.is_empty() { self.peers.lock().unwrap_or_else(|E| E.into_inner()).get(Id).map(|S| S.name.clone()).unwrap_or_else(|| Id.to_string()) } else { Name.to_string() };
		let Device = trust::TrustedDevice { id: Id.to_string(), name: Name, fingerprint: Fingerprint.to_string(), ..Default::default() };
		if let Err(E) = self.trust.lock().unwrap_or_else(|E| E.into_inner()).add(Device) {
			log::warn!("nearby: cannot keep the trusted device: {E}");
		}
		self.notify_peers();

	}

	pub(crate) fn ask(&self, Offer: Offer) -> oneshot::Receiver<Option<PathBuf>> {

		let (Tx, Rx) = oneshot::channel();
		self.offers.lock().unwrap_or_else(|E| E.into_inner()).insert(Offer.id, Tx);
		self.listener.offer(Offer);
		Rx

	}

	fn decide(&self, OfferId: u64, Dest: Option<PathBuf>) {
		if let Some(Tx) = self.offers.lock().unwrap_or_else(|E| E.into_inner()).remove(&OfferId) {
			let _ = Tx.send(Dest);
		}
	}

	pub(crate) fn begin_asking(&self, Device: &str) -> bool {

		let mut Asking = self.asking.lock().unwrap_or_else(|E| E.into_inner());
		if Asking.contains(Device) || Asking.len() >= 4usize {
			return false;
		}
		Asking.insert(Device.to_string())

	}

	pub(crate) fn end_asking(&self, Device: &str) {
		self.asking.lock().unwrap_or_else(|E| E.into_inner()).remove(Device);
	}

	pub(crate) fn ask_pairing(&self, Peer: &str, Outgoing: bool) -> Option<(u64, oneshot::Receiver<bool>)> {

		let mut Map = self.pairings.lock().unwrap_or_else(|E| E.into_inner());
		if let Some(W) = Map.get(Peer)
			&& !W.tx.is_closed()
		{
			let NewWins = W.outgoing == Outgoing || crossing_winner(&self.me.id, Peer, Outgoing);
			if !NewWins {
				return None;
			}
		}
		let Others = Map.iter().filter(|(P, W)| P.as_str() != Peer && !W.outgoing && !W.tx.is_closed()).count();
		if !Outgoing && Others >= 4usize {
			return None;
		}
		let (Tx, Rx) = oneshot::channel();
		let Ticket = self.next_id();
		Map.insert(Peer.to_string(), PairingWait { tx: Tx, outgoing: Outgoing, ticket: Ticket });
		Some((Ticket, Rx))

	}

	pub(crate) fn end_pairing(&self, Peer: &str, Ticket: u64) {

		let mut Map = self.pairings.lock().unwrap_or_else(|E| E.into_inner());
		if Map.get(Peer).is_some_and(|W| W.ticket == Ticket) {
			Map.remove(Peer);
		}

	}

	pub(crate) fn track(&self, Tid: u64, Conn: quinn::Connection) {

		self.conns.lock().unwrap_or_else(|E| E.into_inner()).insert(Tid, Conn.clone());
		if self.was_cancelled(Tid) {
			Conn.close(3u32.into(), b"cancelled");
		}

	}

	pub(crate) fn forget_transfer(&self, Tid: u64) {

		self.conns.lock().unwrap_or_else(|E| E.into_inner()).remove(&Tid);
		self.cancelled.lock().unwrap_or_else(|E| E.into_inner()).remove(&Tid);

	}

	pub(crate) fn was_cancelled(&self, Tid: u64) -> bool {
		self.cancelled.lock().unwrap_or_else(|E| E.into_inner()).contains(&Tid)
	}

	pub(crate) fn addrs_of(&self, PeerId: &str) -> Option<Vec<SocketAddr>> {

		let Peers = self.peers.lock().unwrap_or_else(|E| E.into_inner());
		let S = Peers.get(PeerId)?;
		let V6 = self.endpoint.local_addr().is_ok_and(|A| A.is_ipv6());
		Some(usable_addrs(&S.addrs, S.port, V6))

	}

	pub(crate) fn peer_seen(&self, Seen: discovery::Seen) {

		if Seen.id == self.me.id || Seen.proto != proto::PROTOCOL {
			return;
		}
		let Trusted = self.trust.lock().unwrap_or_else(|E| E.into_inner()).is_trusted_id(&Seen.id);
		{
			let mut Peers = self.peers.lock().unwrap_or_else(|E| E.into_inner());
			if !Trusted && Peers.len() >= 256usize && !Peers.contains_key(&Seen.id) {
				return;
			}
			Peers.insert(Seen.id.clone(), Seen);
		}
		self.notify_peers();

	}

	pub(crate) fn peer_gone(&self, Id: &str) {
		if self.peers.lock().unwrap_or_else(|E| E.into_inner()).remove(Id).is_some() {
			self.notify_peers();
		}
	}

	fn peer_list(&self) -> Vec<Peer> {

		let Trust = self.trust.lock().unwrap_or_else(|E| E.into_inner());
		let Peers = self.peers.lock().unwrap_or_else(|E| E.into_inner());
		let mut List: Vec<Peer> = Peers
			.values()
			.map(|S| {
				let (EstimateBps, EstimateSource, RttMs) = self.estimate(&S.id, (S.link_kind, S.link_mbps), &Trust);
				Peer {
					id: S.id.clone(),
					name: S.name.clone(),
					os: S.os.clone(),
					trusted: Trust.is_trusted_id(&S.id),
					link_kind: S.link_kind,
					link_mbps: S.link_mbps,
					estimate_bps: EstimateBps,
					estimate_source: EstimateSource,
					rtt_ms: RttMs,
				}
			})
			.filter(|P| P.trusted || Peers.get(&P.id).is_some_and(|S| S.vis != "trusted"))
			.collect();
		List.sort_by(|A, B| B.trusted.cmp(&A.trusted).then_with(|| A.name.to_lowercase().cmp(&B.name.to_lowercase())));
		List

	}

	fn estimate(&self, Id: &str, Link: (LinkKind, u32), Trust: &trust::TrustStore) -> (u64, EstimateSource, u32) {

		let Known = self.known.lock().unwrap_or_else(|E| E.into_inner()).get(Id).copied();
		let Rtt = Known.map(|K| K.rtt_ms).unwrap_or(0);
		if let Some(K) = Known
			&& K.bps > 0
		{
			return (K.bps, K.source, Rtt);
		}
		if let Some(D) = Trust.devices().iter().find(|D| D.id == Id)
			&& D.speed_bps > 0
		{
			return (D.speed_bps, if D.speed_measured { EstimateSource::Measured } else { EstimateSource::Transfer }, Rtt);
		}
		let Own = *self.link.lock().unwrap_or_else(|E| E.into_inner());
		let Eff = |K: LinkKind| match K {
			LinkKind::Wifi => Some(0.5),
			LinkKind::Ethernet => Some(0.9),
			LinkKind::Other => Some(0.6),
			LinkKind::Unknown => None,
		};
		if let (Some(A), Some(B)) = (Eff(Own.0), Eff(Link.0))
			&& Own.1 > 0
			&& Link.1 > 0
		{
			let Mbps = (f64::from(Own.1) * A).min(f64::from(Link.1) * B) * 0.85f64;
			return ((Mbps * 1e6 / 8.0) as u64, EstimateSource::Link, Rtt);
		}
		(0, EstimateSource::Unknown, Rtt)

	}

	pub(crate) fn note_speed(&self, Id: &str, Bps: u64, Source: EstimateSource, RttMs: u32) {

		if Bps == 0 {
			return;
		}
		self.known.lock().unwrap_or_else(|E| E.into_inner()).insert(Id.to_string(), Known { bps: Bps, source: Source, rtt_ms: RttMs });
		if let Err(E) = self.trust.lock().unwrap_or_else(|E| E.into_inner()).set_speed(Id, Bps, Source == EstimateSource::Measured) {
			log::warn!("nearby: cannot keep a speed: {E}");
		}
		self.notify_peers();

	}

	pub(crate) fn note_rtt(&self, Id: &str, RttMs: u32) {

		let mut Known = self.known.lock().unwrap_or_else(|E| E.into_inner());
		Known.entry(Id.to_string()).or_insert(Known { bps: 0, source: EstimateSource::Unknown, rtt_ms: RttMs }).rtt_ms = RttMs;

	}

	pub(crate) fn begin_measuring(&self, Peer: &str) -> bool {
		self.measuring.lock().unwrap_or_else(|E| E.into_inner()).insert(Peer.to_string())
	}

	pub(crate) fn end_measuring(&self, Peer: &str) {
		self.measuring.lock().unwrap_or_else(|E| E.into_inner()).remove(Peer);
	}

	pub(crate) fn begin_speed_test(&self, Peer: &str) -> bool {

		let mut T = self.speed_tests.lock().unwrap_or_else(|E| E.into_inner());
		if T.running.contains(Peer) || T.running.len() >= transfer::SPEED_AT_ONCE || T.last.get(Peer).is_some_and(|At| At.elapsed() < transfer::SPEED_SPACING) {
			return false;
		}
		T.last.insert(Peer.to_string(), std::time::Instant::now());
		T.running.insert(Peer.to_string())

	}

	pub(crate) fn end_speed_test(&self, Peer: &str) {
		self.speed_tests.lock().unwrap_or_else(|E| E.into_inner()).running.remove(Peer);
	}

	fn notify_peers(&self) {
		self.listener.peers_changed(self.peer_list());
	}
}

fn usable_addrs(Addrs: &[IpAddr], Port: u16, EndpointV6: bool) -> Vec<SocketAddr> {

	let mut Addrs: Vec<IpAddr> = Addrs.iter().copied().filter(|A| EndpointV6 || A.is_ipv4()).collect();
	Addrs.sort_by_key(|A| A.is_ipv6());
	Addrs.into_iter().map(|A| SocketAddr::new(A, Port)).collect()

}

#[cfg(test)]
mod addr_tests {
	use super::usable_addrs;
	use std::net::{IpAddr, SocketAddr};

	#[test]
	fn an_ipv4_endpoint_is_given_ipv4_addresses_only() {

		let V6: IpAddr = "2a02:ff0:2a10:6bc:4816:8fd:ee8f:95a7".parse().unwrap();
		let V4: IpAddr = "192.168.1.20".parse().unwrap();
		assert!(usable_addrs(&[V6], 55771, false).is_empty());
		assert_eq!(usable_addrs(&[V6, V4], 55771, false), vec![SocketAddr::new(V4, 55771)]);
		assert_eq!(usable_addrs(&[V6, V4], 1, true), vec![SocketAddr::new(V4, 1), SocketAddr::new(V6, 1)]);

	}
}

#[cfg(test)]
mod crossing_tests {
	use super::crossing_winner;

	#[test]
	fn both_devices_keep_the_same_pairing() {

		let (A, B) = ("aaa", "bbb");
		assert!(crossing_winner(A, B, true));
		assert!(crossing_winner(B, A, false));
		assert!(!crossing_winner(B, A, true));
		assert!(!crossing_winner(A, B, false));

	}
}
