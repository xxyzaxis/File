use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, Weak};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::{Inner, LinkKind};

pub const SERVICE: &str = "_foldwick._udp.local.";

#[derive(Clone, Debug)]
pub struct Seen {
	pub id: String,
	pub name: String,
	pub os: String,
	pub proto: u32,
	pub vis: String,
	pub addrs: Vec<IpAddr>,
	pub port: u16,
	pub link_kind: LinkKind,
	pub link_mbps: u32,
}

pub struct Discovery {
	daemon: ServiceDaemon,
	registered: Mutex<Option<String>>,
}

impl Discovery {
	pub fn start(Inner: Weak<Inner>) -> anyhow::Result<Discovery> {

		let Daemon = ServiceDaemon::new()?;
		let Rx = Daemon.browse(SERVICE)?;
		listen(Rx, Inner)?;
		Ok(Discovery { daemon: Daemon, registered: Mutex::new(None) })

	}

	pub fn browse_again(&self, Inner: Weak<Inner>) -> anyhow::Result<()> {

		let _ = self.daemon.stop_browse(SERVICE);
		let Rx = self.daemon.browse(SERVICE)?;
		listen(Rx, Inner)

	}

	pub fn advertise(&self, Id: &str, Name: &str, Os: &str, Port: u16, Vis: Option<&str>, Link: Option<&str>) -> anyhow::Result<()> {

		let mut Reg = self.registered.lock().unwrap_or_else(|E| E.into_inner());
		let Some(Vis) = Vis else {
			if let Some(Full) = Reg.take() {
				let _ = self.daemon.unregister(&Full);
			}
			return Ok(());
		};
		let mut Props = HashMap::new();
		Props.insert("id".to_string(), Id.to_string());
		Props.insert("name".to_string(), Name.to_string());
		Props.insert("os".to_string(), Os.to_string());
		Props.insert("proto".to_string(), crate::proto::PROTOCOL.to_string());
		Props.insert("vis".to_string(), Vis.to_string());
		if let Some(Link) = Link {
			Props.insert("link".to_string(), Link.to_string());
		}
		let Info = ServiceInfo::new(SERVICE, Id, &format!("{Id}.local."), "", Port, Props)?.enable_addr_auto();
		let Full = Info.get_fullname().to_string();
		self.daemon.register(Info)?;
		*Reg = Some(Full);
		Ok(())

	}

	pub fn shutdown(&self) {

		let _ = self.advertise("", "", "", 0, None, None);
		let _ = self.daemon.shutdown();

	}
}

fn listen(Rx: mdns_sd::Receiver<ServiceEvent>, Inner: Weak<Inner>) -> anyhow::Result<()> {

	std::thread::Builder::new().name("fw-nearby-mdns".into()).spawn(move || {
		while let Ok(Event) = Rx.recv() {
			let Some(Inner) = Inner.upgrade() else { break };
			match Event {
				ServiceEvent::ServiceResolved(Info) => {
					if let Some(Seen) = parse(&Info) {
						Inner.peer_seen(Seen);
					}
				}
				ServiceEvent::ServiceRemoved(_, Fullname) => {
					let Id = Fullname.split('.').next().unwrap_or_default().to_string();
					Inner.peer_gone(&Id);
				}
				ServiceEvent::SearchStopped(_) => break,
				_ => {}
			}
		}
	})?;
	Ok(())

}

pub fn parse_link(S: &str) -> (LinkKind, u32) {

	let (Kind, Mbps) = S.split_once(':').unwrap_or((S, "0"));
	let Kind = match Kind {
		"wifi" => LinkKind::Wifi,
		"ethernet" => LinkKind::Ethernet,
		"other" => LinkKind::Other,
		_ => return (LinkKind::Unknown, 0),
	};
	(Kind, Mbps.parse().unwrap_or(0))

}

pub fn link_text(Kind: LinkKind, Mbps: u32) -> Option<String> {

	let K = match Kind {
		LinkKind::Wifi => "wifi",
		LinkKind::Ethernet => "ethernet",
		LinkKind::Other => "other",
		LinkKind::Unknown => return None,
	};
	(Mbps > 0).then(|| format!("{K}:{Mbps}"))

}

fn parse(Info: &ServiceInfo) -> Option<Seen> {

	let Get = |K: &str| Info.get_property_val_str(K).map(str::to_string);
	let Id = Get("id")?;
	let Link = Get("link").map(|L| parse_link(&L)).unwrap_or_default();
	Some(Seen {
		name: Get("name").unwrap_or_else(|| Id.clone()),
		os: Get("os").unwrap_or_default(),
		proto: Get("proto").and_then(|P| P.parse().ok()).unwrap_or(0),
		vis: Get("vis").unwrap_or_else(|| "everyone".into()),
		link_kind: Link.0,
		link_mbps: Link.1,
		addrs: Info.get_addresses().iter().copied().collect(),
		port: Info.get_port(),
		id: Id,
	})

}
