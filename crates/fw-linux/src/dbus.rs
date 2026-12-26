use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const MAX_HEADER_BYTES: usize = 1 << 20;
const MAX_BODY_BYTES: usize = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BusAddress {
	Path(PathBuf),
	Abstract(Vec<u8>),
}

pub(crate) fn parse_bus_address(Raw: &str) -> Option<BusAddress> {

	for Entry in Raw.split(';') {
		let Some(Params) = Entry.trim().strip_prefix("unix:") else { continue };
		for Kv in Params.split(',') {
			if let Some(Val) = Kv.strip_prefix("path=") {
				let Bytes = unescape_addr(Val)?;
				if !Bytes.is_empty() && !Bytes.contains(&0) {
					use std::os::unix::ffi::OsStringExt;
					return Some(BusAddress::Path(PathBuf::from(std::ffi::OsString::from_vec(Bytes))));
				}
			} else if let Some(Val) = Kv.strip_prefix("abstract=") {
				let Bytes = unescape_addr(Val)?;
				if !Bytes.is_empty() {
					return Some(BusAddress::Abstract(Bytes));
				}
			}
		}
	}
	None

}

fn unescape_addr(S: &str) -> Option<Vec<u8>> {

	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'%' {
			let Hi = hex_nibble(*B.get(I + 1)?)?;
			let Lo = hex_nibble(*B.get(I + 2)?)?;
			Out.push((Hi << 4) | Lo);
			I += 3;
		} else {
			Out.push(B[I]);
			I += 1;
		}
	}
	Some(Out)

}

fn hex_nibble(B: u8) -> Option<u8> {
	match B {
		b'0'..=b'9' => Some(B - b'0'),
		b'a'..=b'f' => Some(B - b'a' + 10),
		b'A'..=b'F' => Some(B - b'A' + 10),
		_ => None,
	}
}

fn session_bus_address() -> Option<BusAddress> {

	if let Ok(Addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS")
		&& let Some(Parsed) = parse_bus_address(&Addr)
	{
		return Some(Parsed);
	}
	let Dir = std::env::var_os("XDG_RUNTIME_DIR")?;
	let path = PathBuf::from(Dir).join("bus");
	path.exists().then_some(BusAddress::Path(path))

}

fn connect_address(Addr: &BusAddress) -> io::Result<UnixStream> {
	match Addr {
		BusAddress::Path(P) => UnixStream::connect(P),
		BusAddress::Abstract(Name) => {
			let Sa = SocketAddr::from_abstract_name(Name)?;
			UnixStream::connect_addr(&Sa)
		}
	}
}

#[derive(Default)]
pub(crate) struct Writer {
	buf: Vec<u8>,
}

impl Writer {
	pub(crate) fn new() -> Self {
		Self { buf: Vec::with_capacity(128) }
	}

	pub(crate) fn pad(&mut self, Align: usize) {

		let Rem = self.buf.len() % Align;
		if Rem != 0 {
			self.buf.resize(self.buf.len() + (Align - Rem), 0);
		}

	}

	pub(crate) fn u8(&mut self, V: u8) {
		self.buf.push(V);
	}

	pub(crate) fn u32(&mut self, V: u32) {

		self.pad(4);
		self.buf.extend_from_slice(&V.to_le_bytes());

	}

	pub(crate) fn string(&mut self, S: &str) {

		self.u32(S.len() as u32);
		self.buf.extend_from_slice(S.as_bytes());
		self.buf.push(0);

	}

	pub(crate) fn signature(&mut self, S: &str) {

		self.u8(S.len() as u8);
		self.buf.extend_from_slice(S.as_bytes());
		self.buf.push(0);

	}

	pub(crate) fn array(&mut self, ElemAlign: usize, F: impl FnOnce(&mut Self)) {

		self.pad(4);
		let LenPos = self.buf.len();
		self.buf.extend_from_slice(&0u32.to_le_bytes());
		self.pad(ElemAlign);
		let Start = self.buf.len();
		F(self);
		let ByteLen = (self.buf.len() - Start) as u32;
		self.buf[LenPos..LenPos + 4].copy_from_slice(&ByteLen.to_le_bytes());

	}

	pub(crate) fn into_bytes(self) -> Vec<u8> {
		self.buf
	}
}

pub(crate) enum HeaderField<'a> {
	Path(&'a str),
	Interface(&'a str),
	Member(&'a str),
	ErrorName(&'a str),
	ReplySerial(u32),
	Destination(&'a str),
	Signature(&'a str),
}

pub(crate) fn encode_message(MsgType: u8, Flags: u8, Serial: u32, Fields: &[HeaderField<'_>], Body: &[u8]) -> Vec<u8> {

	let mut W = Writer::new();
	W.u8(b'l');
	W.u8(MsgType);
	W.u8(Flags);
	W.u8(1);
	W.u32(Body.len() as u32);
	W.u32(Serial);
	W.array(8, |W| {
		for Field in Fields {
			W.pad(8);
			match Field {
				HeaderField::Path(S) => {
					W.u8(1u8);
					W.signature("o");
					W.string(S);
				}
				HeaderField::Interface(S) => {
					W.u8(2u8);
					W.signature("s");
					W.string(S);
				}
				HeaderField::Member(S) => {
					W.u8(3u8);
					W.signature("s");
					W.string(S);
				}
				HeaderField::ErrorName(S) => {
					W.u8(4u8);
					W.signature("s");
					W.string(S);
				}
				HeaderField::ReplySerial(N) => {
					W.u8(5u8);
					W.signature("u");
					W.u32(*N);
				}
				HeaderField::Destination(S) => {
					W.u8(6u8);
					W.signature("s");
					W.string(S);
				}
				HeaderField::Signature(S) => {
					W.u8(8u8);
					W.signature("g");
					W.signature(S);
				}
			}
		}
	});
	W.pad(8);
	let mut Bytes = W.into_bytes();
	Bytes.extend_from_slice(Body);
	Bytes

}

pub(crate) struct Reader<'a> {
	buf: &'a [u8],
	pos: usize,
	le: bool,
}

impl<'a> Reader<'a> {
	pub(crate) fn new(Buf: &'a [u8], Le: bool) -> Self {
		Self { buf: Buf, pos: 0, le: Le }
	}

	pub(crate) fn pad(&mut self, Align: usize) -> Option<()> {

		let Rem = self.pos % Align;
		if Rem != 0 {
			let Next = self.pos.checked_add(Align - Rem)?;
			if Next > self.buf.len() {
				return None;
			}
			self.pos = Next;
		}
		Some(())

	}

	pub(crate) fn u8(&mut self) -> Option<u8> {

		let V = *self.buf.get(self.pos)?;
		self.pos += 1;
		Some(V)

	}

	pub(crate) fn u32(&mut self) -> Option<u32> {

		self.pad(4)?;
		let Bytes: [u8; 4] = self.buf.get(self.pos..self.pos + 4)?.try_into().ok()?;
		self.pos += 4;
		Some(if self.le { u32::from_le_bytes(Bytes) } else { u32::from_be_bytes(Bytes) })

	}

	pub(crate) fn string(&mut self) -> Option<&'a str> {

		let Len = self.u32()? as usize;
		let End = self.pos.checked_add(Len)?;
		let S = std::str::from_utf8(self.buf.get(self.pos..End)?).ok()?;
		if *self.buf.get(End)? != 0 {
			return None;
		}
		self.pos = End + 1;
		Some(S)

	}

	pub(crate) fn signature(&mut self) -> Option<&'a str> {

		let Len = self.u8()? as usize;
		let End = self.pos.checked_add(Len)?;
		let S = std::str::from_utf8(self.buf.get(self.pos..End)?).ok()?;
		if *self.buf.get(End)? != 0 {
			return None;
		}
		self.pos = End + 1;
		Some(S)

	}

	pub(crate) fn string_array(&mut self) -> Option<Vec<String>> {

		let ByteLen = self.u32()? as usize;
		self.pad(4)?;
		let End = self.pos.checked_add(ByteLen)?;
		if End > self.buf.len() {
			return None;
		}
		let mut Out = Vec::new();
		while self.pos < End {
			Out.push(self.string()?.to_string());
		}
		(self.pos == End).then_some(Out)

	}
}

#[derive(Debug, Clone)]
pub(crate) struct Message {
	pub msg_type: u8,
	pub flags: u8,
	pub serial: u32,
	pub le: bool,
	pub path: Option<String>,
	pub interface: Option<String>,
	pub member: Option<String>,
	pub sender: Option<String>,
	pub reply_serial: Option<u32>,
	pub body: Vec<u8>,
}

pub(crate) fn read_message(R: &mut impl Read) -> io::Result<Message> {

	let mut Fixed = [0u8; 16];
	R.read_exact(&mut Fixed)?;
	let Le = match Fixed[0] {
		b'l' => true,
		b'B' => false,
		_ => return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid D-Bus endianness")),
	};
	let MsgType = Fixed[1];
	let Flags = Fixed[2];
	if Fixed[3] != 1 {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported D-Bus protocol version"));
	}
	let ReadU32 = |B: [u8; 4]| if Le { u32::from_le_bytes(B) } else { u32::from_be_bytes(B) };
	let BodyLen = ReadU32([Fixed[4], Fixed[5], Fixed[6], Fixed[7]]) as usize;
	let Serial = ReadU32([Fixed[8], Fixed[9], Fixed[10], Fixed[11]]);
	let FieldsLen = ReadU32([Fixed[12], Fixed[13], Fixed[14], Fixed[15]]) as usize;
	if FieldsLen > MAX_HEADER_BYTES || BodyLen > MAX_BODY_BYTES {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "D-Bus message exceeds size limit"));
	}
	let HeaderUnpadded = 16 + FieldsLen;
	let HeaderPad = (8 - (HeaderUnpadded % 8)) % 8;
	let mut FieldsAndPad = vec![0u8; FieldsLen + HeaderPad];
	R.read_exact(&mut FieldsAndPad)?;
	let mut Body = vec![0u8; BodyLen];
	R.read_exact(&mut Body)?;

	let mut path = None;
	let mut Interface = None;
	let mut Member = None;
	let mut Sender = None;
	let mut ReplySerial = None;

	let mut Hr = Reader::new(&FieldsAndPad[..FieldsLen], Le);
	while Hr.pos < FieldsLen {
		let Some(()) = Hr.pad(8) else { break };
		if Hr.pos >= FieldsLen {
			break;
		}
		let Some(Code) = Hr.u8() else { break };
		let Some(Sig) = Hr.signature() else { break };
		match (Code, Sig) {
			(1u8, "o") => path = Hr.string().map(str::to_string),
			(2u8, "s") => Interface = Hr.string().map(str::to_string),
			(3u8, "s") => Member = Hr.string().map(str::to_string),
			(7u8, "s") => Sender = Hr.string().map(str::to_string),
			(5u8, "u") => ReplySerial = Hr.u32(),
			(_, "s" | "o") => {
				if Hr.string().is_none() {
					break;
				}
			}
			(_, "g") => {
				if Hr.signature().is_none() {
					break;
				}
			}
			(_, "u") => {
				if Hr.u32().is_none() {
					break;
				}
			}
			(_, "y") => {
				if Hr.u8().is_none() {
					break;
				}
			}
			_ => break,
		}
	}

	Ok(Message {
		msg_type: MsgType,
		flags: Flags,
		serial: Serial,
		le: Le,
		path,
		interface: Interface,
		member: Member,
		sender: Sender,
		reply_serial: ReplySerial,
		body: Body,
	})

}

pub(crate) struct SessionBus {
	pub(crate) stream: UnixStream,
	next_serial: u32,
	pub(crate) pending: VecDeque<Message>,
}

impl SessionBus {
	pub(crate) fn connect() -> io::Result<Self> {

		let Addr = session_bus_address().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no D-Bus session bus address"))?;
		let Stream = connect_address(&Addr)?;
		Self::handshake(Stream)

	}

	pub(crate) fn handshake(mut Stream: UnixStream) -> io::Result<Self> {

		let _ = Stream.set_read_timeout(Some(Duration::from_secs(3)));
		let _ = Stream.set_write_timeout(Some(Duration::from_secs(3)));
		let Uid = unsafe { libc::getuid() }.to_string();
		let UidHex: String = Uid.bytes().map(|B| format!("{B:02x}")).collect();
		let Auth = format!("\0AUTH EXTERNAL {UidHex}\r\n");
		Stream.write_all(Auth.as_bytes())?;
		Stream.flush()?;

		let Line = read_crlf_line(&mut Stream)?;
		if !Line.starts_with("OK ") {
			return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("D-Bus auth failed: {Line}")));
		}
		Stream.write_all(b"BEGIN\r\n")?;
		Stream.flush()?;

		let mut Bus = Self { stream: Stream, next_serial: 1, pending: VecDeque::new() };
		let HelloSerial = Bus.send_call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", None, &[])?;
		Bus.wait_reply(HelloSerial)?;
		Ok(Bus)

	}

	pub(crate) fn next_serial(&mut self) -> u32 {

		let S = self.next_serial;
		self.next_serial = self.next_serial.wrapping_add(1).max(1);
		S

	}

	pub(crate) fn send_call(
		&mut self,
		Dest: &str,
		path: &str,
		Iface: &str,
		Member: &str,
		Sig: Option<&str>,
		Body: &[u8],
	) -> io::Result<u32> {

		let Serial = self.next_serial();
		let mut Fields = vec![
			HeaderField::Path(path),
			HeaderField::Interface(Iface),
			HeaderField::Member(Member),
			HeaderField::Destination(Dest),
		];
		if let Some(S) = Sig {
			Fields.push(HeaderField::Signature(S));
		}
		let Msg = encode_message(1u8, 0, Serial, &Fields, Body);
		self.stream.write_all(&Msg)?;
		self.stream.flush()?;
		Ok(Serial)

	}

	pub(crate) fn send_reply(&mut self, ReplySerial: u32, Dest: Option<&str>, Sig: Option<&str>, Body: &[u8]) -> io::Result<()> {

		let Serial = self.next_serial();
		let mut Fields = vec![HeaderField::ReplySerial(ReplySerial)];
		if let Some(D) = Dest {
			Fields.push(HeaderField::Destination(D));
		}
		if let Some(S) = Sig {
			Fields.push(HeaderField::Signature(S));
		}
		let Msg = encode_message(2u8, 0x01u8, Serial, &Fields, Body);
		self.stream.write_all(&Msg)?;
		self.stream.flush()

	}

	pub(crate) fn send_error(&mut self, ReplySerial: u32, Dest: Option<&str>, ErrorName: &str, Text: &str) -> io::Result<()> {

		let Serial = self.next_serial();
		let mut Fields = vec![HeaderField::ErrorName(ErrorName), HeaderField::ReplySerial(ReplySerial)];
		if let Some(D) = Dest {
			Fields.push(HeaderField::Destination(D));
		}
		Fields.push(HeaderField::Signature("s"));
		let mut Bw = Writer::new();
		Bw.string(Text);
		let Msg = encode_message(3u8, 0x01u8, Serial, &Fields, &Bw.into_bytes());
		self.stream.write_all(&Msg)?;
		self.stream.flush()

	}

	pub(crate) fn request_name(&mut self, Name: &str, Flags: u32) -> io::Result<u32> {

		let mut Bw = Writer::new();
		Bw.string(Name);
		Bw.u32(Flags);
		let Serial = self.send_call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", Some("su"), &Bw.into_bytes())?;
		let Reply = self.wait_reply(Serial)?;
		let mut R = Reader::new(&Reply.body, Reply.le);
		R.u32().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid RequestName reply"))

	}

	pub(crate) fn release_name(&mut self, Name: &str) -> io::Result<()> {

		let mut Bw = Writer::new();
		Bw.string(Name);
		let Serial = self.send_call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ReleaseName", Some("s"), &Bw.into_bytes())?;
		let _ = self.wait_reply(Serial)?;
		Ok(())

	}

	pub(crate) fn wait_reply(&mut self, Serial: u32) -> io::Result<Message> {
		loop {
			let Msg = read_message(&mut self.stream)?;
			if Msg.reply_serial == Some(Serial) {
				if Msg.msg_type == 3u8 {
					return Err(io::Error::other("D-Bus method call returned an error"));
				}
				return Ok(Msg);
			}
			if Msg.msg_type == 1u8 {
				self.pending.push_back(Msg);
			}
		}
	}
}

fn read_crlf_line(R: &mut impl Read) -> io::Result<String> {

	let mut Out = Vec::with_capacity(64);
	let mut Byte = [0u8; 1];
	while Out.len() < 4096 {
		R.read_exact(&mut Byte)?;
		Out.push(Byte[0]);
		if Out.ends_with(b"\r\n") {
			Out.truncate(Out.len() - 2);
			return String::from_utf8(Out).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 SASL reply"));
		}
	}
	Err(io::Error::new(io::ErrorKind::InvalidData, "SASL line too long"))

}

pub mod filemanager1 {
	use super::*;

	pub const BUS_NAME: &str = "org.freedesktop.FileManager1";
	pub const OBJECT_PATH: &str = "/org/freedesktop/FileManager1";
	pub const SERVICE_FILE: &str = "org.foldwick.FileManager1.service";

	const INTROSPECT_XML: &str = concat!(
		"<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n",
		" \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n",
		"<node name=\"/org/freedesktop/FileManager1\">\n",
		"  <interface name=\"org.freedesktop.FileManager1\">\n",
		"    <method name=\"ShowFolders\">\n",
		"      <arg type=\"as\" name=\"URIs\" direction=\"in\"/>\n",
		"      <arg type=\"s\" name=\"StartupId\" direction=\"in\"/>\n",
		"    </method>\n",
		"    <method name=\"ShowItems\">\n",
		"      <arg type=\"as\" name=\"URIs\" direction=\"in\"/>\n",
		"      <arg type=\"s\" name=\"StartupId\" direction=\"in\"/>\n",
		"    </method>\n",
		"    <method name=\"ShowItemProperties\">\n",
		"      <arg type=\"as\" name=\"URIs\" direction=\"in\"/>\n",
		"      <arg type=\"s\" name=\"StartupId\" direction=\"in\"/>\n",
		"    </method>\n",
		"  </interface>\n",
		"  <interface name=\"org.freedesktop.DBus.Peer\">\n",
		"    <method name=\"Ping\"/>\n",
		"    <method name=\"GetMachineId\">\n",
		"      <arg type=\"s\" name=\"machine_uuid\" direction=\"out\"/>\n",
		"    </method>\n",
		"  </interface>\n",
		"  <interface name=\"org.freedesktop.DBus.Introspectable\">\n",
		"    <method name=\"Introspect\">\n",
		"      <arg type=\"s\" name=\"xml_data\" direction=\"out\"/>\n",
		"    </method>\n",
		"  </interface>\n",
		"</node>\n",
	);

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum Request {
		ShowItems(Vec<PathBuf>),
		ShowFolders(Vec<PathBuf>),
		ShowItemProperties(Vec<PathBuf>),
	}

	type Handler = Arc<dyn Fn(Request) + Send + Sync>;

	struct Control {
		handler: Option<Handler>,
		wanted: bool,
		running: bool,
		wake_wr: Option<RawFd>,
	}

	static CONTROL: OnceLock<Mutex<Control>> = OnceLock::new();

	fn control() -> &'static Mutex<Control> {
		CONTROL.get_or_init(|| Mutex::new(Control { handler: None, wanted: false, running: false, wake_wr: None }))
	}

	pub fn service_text(Exe: &str) -> String {

		let Cmd = if Exe.bytes().any(|B| B.is_ascii_whitespace() || matches!(B, b'"' | b'\'' | b'\\')) {
			let Escaped = Exe.replace('\\', "\\\\").replace('"', "\\\"");
			format!("\"{Escaped}\" --no-window")
		} else {
			format!("{Exe} --no-window")
		};
		format!("[D-BUS Service]\nName={BUS_NAME}\nExec={Cmd}\n")

	}

	fn service_path() -> Option<PathBuf> {
		dirs::data_dir().map(|D| D.join("dbus-1").join("services").join(SERVICE_FILE))
	}

	pub fn install_service(Exe: &str) -> io::Result<()> {

		let Some(path) = service_path() else { return Ok(()) };
		if let Some(Dir) = path.parent() {
			std::fs::create_dir_all(Dir)?;
		}
		std::fs::write(path, service_text(Exe))

	}

	pub fn remove_service() {
		if let Some(path) = service_path() {
			let _ = std::fs::remove_file(path);
		}
	}

	pub fn should_serve() -> bool {

		if std::env::var_os("FOLDWICK_DBUS_FILEMANAGER1").is_some() {
			return true;
		}
		is_current_default()

	}

	fn is_current_default() -> bool {
		default_dir_handler_in_config().as_deref() == Some(crate::default_fm::DESKTOP_ID)
	}

	fn default_dir_handler_in_config() -> Option<String> {

		let Desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
		let SysCfg = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
		let SysData = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
		default_dir_handler_in(
			dirs::config_dir().as_deref(),
			dirs::data_dir().as_deref(),
			&Desktops,
			&SysCfg,
			&SysData,
		)

	}

	pub(crate) fn default_dir_handler_in(
		CfgDir: Option<&Path>,
		DataDir: Option<&Path>,
		DesktopsEnv: &str,
		SysCfgDirs: &str,
		SysDataDirs: &str,
	) -> Option<String> {

		let Desktops: Vec<String> = DesktopsEnv
			.split(':')
			.filter(|S| !S.is_empty())
			.map(|S| S.to_ascii_lowercase())
			.collect();
		let mut Files = Vec::with_capacity(8);
		let PushDir = |Files: &mut Vec<PathBuf>, Dir: PathBuf| {
			for D in &Desktops {
				Files.push(Dir.join(format!("{D}-mimeapps.list")));
			}
			Files.push(Dir.join("mimeapps.list"));
		};
		if let Some(Cfg) = CfgDir {
			PushDir(&mut Files, Cfg.to_path_buf());
		}
		for Dir in SysCfgDirs.split(':').filter(|S| !S.is_empty()) {
			PushDir(&mut Files, PathBuf::from(Dir));
		}
		if let Some(Data) = DataDir {
			PushDir(&mut Files, Data.join("applications"));
		}
		for Dir in SysDataDirs.split(':').filter(|S| !S.is_empty()) {
			PushDir(&mut Files, PathBuf::from(Dir).join("applications"));
		}
		for File in Files {
			let Ok(Text) = std::fs::read_to_string(File) else { continue };
			if let Some(First) = parse_default_dir_handler(&Text) {
				return Some(First);
			}
		}
		None

	}

	pub(crate) fn reconcile_service(Forced: bool, IsDefault: bool, ServiceFile: Option<&Path>) -> bool {

		if Forced {
			return true;
		}
		if IsDefault {
			return true;
		}
		if let Some(path) = ServiceFile {
			let _ = std::fs::remove_file(path);
		}
		false

	}

	pub(crate) fn parse_default_dir_handler(Text: &str) -> Option<String> {

		let mut InDefault = false;
		for Line in Text.lines() {
			let Trimmed = Line.trim();
			if Trimmed.starts_with('[') && Trimmed.ends_with(']') {
				InDefault = Trimmed == "[Default Applications]";
				continue;
			}
			if InDefault
				&& let Some(Val) = Trimmed.strip_prefix("inode/directory=")
				&& let Some(First) = Val.split(';').map(str::trim).find(|S| !S.is_empty())
			{
				return Some(First.to_string());
			}
		}
		None

	}

	pub fn start(Handler: impl Fn(Request) + Send + Sync + 'static) {

		let Handler: Handler = Arc::new(Handler);
		let Forced = std::env::var_os("FOLDWICK_DBUS_FILEMANAGER1").is_some();
		let IsDefault = !Forced && is_current_default();
		let ServeNow = reconcile_service(Forced, IsDefault, service_path().as_deref());
		let mut St = control().lock().unwrap_or_else(|E| E.into_inner());
		St.handler = Some(Handler);
		St.wanted = ServeNow;
		if ServeNow && !St.running {
			spawn_locked(&mut St);
		}

	}

	pub fn sync_registration(Enabled: bool) {

		let mut St = control().lock().unwrap_or_else(|E| E.into_inner());
		St.wanted = Enabled;
		if Enabled {
			if !St.running && St.handler.is_some() {
				spawn_locked(&mut St);
			}
		} else if let Some(Fd) = St.wake_wr {
			let Byte = [1u8];
			unsafe {
				let _ = libc::write(Fd, Byte.as_ptr().cast(), 1);
			}
		}

	}

	fn spawn_locked(St: &mut Control) {

		let Some(Handler) = St.handler.clone() else { return };
		let mut Fds = [-1 as libc::c_int; 2];
		if unsafe { libc::pipe2(Fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
			return;
		}
		let (WakeRd, WakeWr) = (Fds[0], Fds[1]);
		St.running = true;
		St.wake_wr = Some(WakeWr);
		let Spawned = std::thread::Builder::new().name("fw-filemanager1".into()).spawn(move || {
			serve_thread(Handler, WakeRd);
			let mut St = control().lock().unwrap_or_else(|E| E.into_inner());
			St.running = false;
			if St.wake_wr == Some(WakeWr) {
				St.wake_wr = None;
			}
			unsafe {
				libc::close(WakeRd);
				libc::close(WakeWr);
			}
		});
		if Spawned.is_err() {
			St.running = false;
			St.wake_wr = None;
			unsafe {
				libc::close(WakeRd);
				libc::close(WakeWr);
			}
		}

	}

	fn serve_thread(Handler: Handler, WakeRd: RawFd) {

		let mut Bus = match SessionBus::connect() {
			Ok(B) => B,
			Err(E) => {
				log::debug!("filemanager1: session bus unavailable ({E})");
				return;
			}
		};
		let Flags = 0x1u32 | 0x2u32 | 0x4u32;
		match Bus.request_name(BUS_NAME, Flags) {
			Ok(1 | 4) => log::info!("filemanager1: serving {BUS_NAME}"),
			Ok(Code) => {
				log::info!("filemanager1: could not claim {BUS_NAME} (reply={Code})");
				return;
			}
			Err(E) => {
				log::debug!("filemanager1: RequestName failed ({E})");
				return;
			}
		}
		while let Some(Msg) = Bus.pending.pop_front() {
			if !handle_message(&mut Bus, &Msg, &*Handler) {
				return;
			}
		}
		let BusFd = Bus.stream.as_raw_fd();
		loop {
			let mut Pfds = [
				libc::pollfd { fd: BusFd, events: libc::POLLIN, revents: 0 },
				libc::pollfd { fd: WakeRd, events: libc::POLLIN, revents: 0 },
			];
			let Rc = unsafe { libc::poll(Pfds.as_mut_ptr(), 2, -1) };
			if Rc < 0 {
				if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
					continue;
				}
				break;
			}
			if Pfds[1].revents != 0 {
				let mut Drain = [0u8; 32];
				unsafe {
					while libc::read(WakeRd, Drain.as_mut_ptr().cast(), Drain.len()) > 0 {}
				}
				let Wanted = control().lock().unwrap_or_else(|E| E.into_inner()).wanted;
				if !Wanted {
					let _ = Bus.release_name(BUS_NAME);
					log::info!("filemanager1: released {BUS_NAME}");
					break;
				}
			}
			if Pfds[0].revents != 0 {
				let Msg = match read_message(&mut Bus.stream) {
					Ok(M) => M,
					Err(_) => break,
				};
				if !handle_message(&mut Bus, &Msg, &*Handler) {
					break;
				}
			}
		}

	}

	pub(crate) fn handle_message(Bus: &mut SessionBus, Msg: &Message, Handler: &dyn Fn(Request)) -> bool {

		if Msg.msg_type == 4u8
			&& Msg.interface.as_deref() == Some("org.freedesktop.DBus")
			&& Msg.member.as_deref() == Some("NameLost")
		{
			let mut R = Reader::new(&Msg.body, Msg.le);
			if R.string() == Some(BUS_NAME) {
				log::info!("filemanager1: lost {BUS_NAME}");
				return false;
			}
			return true;
		}
		if Msg.msg_type != 1u8 {
			return true;
		}
		let NeedsReply = Msg.flags & 0x01u8 == 0;
		let Dest = Msg.sender.as_deref();
		let path = Msg.path.as_deref().unwrap_or("");
		let Iface = Msg.interface.as_deref();
		let Member = Msg.member.as_deref().unwrap_or("");
		match (Iface, Member) {
			(Some("org.freedesktop.FileManager1") | None, "ShowItems" | "ShowFolders" | "ShowItemProperties") if path == OBJECT_PATH => {
				let Some(Uris) = decode_uris_arg(&Msg.body, Msg.le) else {
					if NeedsReply {
						let _ = Bus.send_error(Msg.serial, Dest, "org.freedesktop.DBus.Error.InvalidArgs", "expected (as, s)");
					}
					return true;
				};
				if NeedsReply {
					let _ = Bus.send_reply(Msg.serial, Dest, None, &[]);
				}
				let Paths = decode_local_paths(&Uris);
				if !Paths.is_empty() {
					let Req = match Member {
						"ShowItems" => Request::ShowItems(Paths),
						"ShowFolders" => Request::ShowFolders(Paths),
						_ => Request::ShowItemProperties(Paths),
					};
					Handler(Req);
				}
			}
			(Some("org.freedesktop.DBus.Peer") | None, "Ping") => {
				if NeedsReply {
					let _ = Bus.send_reply(Msg.serial, Dest, None, &[]);
				}
			}
			(Some("org.freedesktop.DBus.Peer") | None, "GetMachineId") => {
				if NeedsReply {
					let Id = std::fs::read_to_string("/etc/machine-id")
						.or_else(|_| std::fs::read_to_string("/var/lib/dbus/machine-id"))
						.map(|S| S.trim().to_string())
						.unwrap_or_default();
					let mut Bw = Writer::new();
					Bw.string(&Id);
					let _ = Bus.send_reply(Msg.serial, Dest, Some("s"), &Bw.into_bytes());
				}
			}
			(Some("org.freedesktop.DBus.Introspectable") | None, "Introspect") => {
				if NeedsReply {
					let Xml = match path {
						"/" => "<node><node name=\"org\"/></node>",
						"/org" => "<node><node name=\"freedesktop\"/></node>",
						"/org/freedesktop" => "<node><node name=\"FileManager1\"/></node>",
						OBJECT_PATH => INTROSPECT_XML,
						_ => "<node/>",
					};
					let mut Bw = Writer::new();
					Bw.string(Xml);
					let _ = Bus.send_reply(Msg.serial, Dest, Some("s"), &Bw.into_bytes());
				}
			}
			_ => {
				if NeedsReply {
					let _ = Bus.send_error(
						Msg.serial,
						Dest,
						"org.freedesktop.DBus.Error.UnknownMethod",
						&format!("unknown method {Member}"),
					);
				}
			}
		}
		true

	}

	pub(crate) fn decode_uris_arg(Body: &[u8], Le: bool) -> Option<Vec<String>> {

		let mut R = Reader::new(Body, Le);
		R.string_array()

	}

	pub(crate) fn decode_local_paths(Uris: &[String]) -> Vec<PathBuf> {
		Uris.iter().filter_map(|U| decode_local_uri(U)).collect()
	}

	fn decode_local_uri(Uri: &str) -> Option<PathBuf> {

		if Uri.contains('\0') {
			return None;
		}
		if let Some(P) = crate::recent::file_uri_path(Uri) {
			return (!P.as_os_str().as_encoded_bytes().contains(&0)).then_some(P);
		}
		let P = Path::new(Uri);
		P.is_absolute().then(|| P.to_path_buf())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_unix_path_and_abstract_bus_addresses() {

		assert_eq!(
			parse_bus_address("unix:path=/run/user/1000/bus"),
			Some(BusAddress::Path(PathBuf::from("/run/user/1000/bus")))
		);
		assert_eq!(
			parse_bus_address("unix:path=/tmp/my%20bus,guid=abcd"),
			Some(BusAddress::Path(PathBuf::from("/tmp/my bus")))
		);
		assert_eq!(
			parse_bus_address("tcp:host=127.0.0.1;unix:abstract=/tmp/dbus-abc,guid=1234"),
			Some(BusAddress::Abstract(b"/tmp/dbus-abc".to_vec()))
		);
		assert_eq!(parse_bus_address("unix:path=/tmp/bad%00bus"), None);
		assert_eq!(parse_bus_address("tcp:host=127.0.0.1"), None);

	}

	#[test]
	fn filemanager1_dispatches_show_items_folders_and_properties() {

		let (Client, mut Server) = UnixStream::pair().unwrap();
		let ServerThread = std::thread::spawn(move || {
			let mut Nul = [0u8; 1];
			Server.read_exact(&mut Nul).unwrap();
			let _ = read_crlf_line(&mut Server).unwrap();
			Server.write_all(b"OK 0123456789abcdef0123456789abcdef\r\n").unwrap();
			let _ = read_crlf_line(&mut Server).unwrap();
			let Hello = read_message(&mut Server).unwrap();
			let mut Bw = Writer::new();
			Bw.string(":1.50");
			Server
				.write_all(&encode_message(
					2u8,
					0,
					1,
					&[HeaderField::ReplySerial(Hello.serial), HeaderField::Signature("s")],
					&Bw.into_bytes(),
				))
				.unwrap();

			let SendFm = |S: &mut UnixStream, Serial: u32, Member: &str, Uris: &[&str]| {
				let mut B = Writer::new();
				B.array(4, |W| {
					for U in Uris {
						W.string(U);
					}
				});
				B.string("");
				S.write_all(&encode_message(
					1u8,
					0,
					Serial,
					&[
						HeaderField::Path(filemanager1::OBJECT_PATH),
						HeaderField::Interface(filemanager1::BUS_NAME),
						HeaderField::Member(Member),
						HeaderField::Signature("ass"),
					],
					&B.into_bytes(),
				))
				.unwrap();
			};

			SendFm(&mut Server, 10, "ShowItems", &["file:///tmp/my%20doc.pdf", "https://ignored.example/x"]);
			let R1 = read_message(&mut Server).unwrap();
			assert_eq!(R1.msg_type, 2u8);
			assert_eq!(R1.reply_serial, Some(10));

			SendFm(&mut Server, 11, "ShowFolders", &["file://localhost/tmp/dir"]);
			let R2 = read_message(&mut Server).unwrap();
			assert_eq!(R2.msg_type, 2u8);
			assert_eq!(R2.reply_serial, Some(11));

			SendFm(&mut Server, 12, "ShowItemProperties", &["/tmp/direct.txt"]);
			let R3 = read_message(&mut Server).unwrap();
			assert_eq!(R3.msg_type, 2u8);
			assert_eq!(R3.reply_serial, Some(12));

			Server
				.write_all(&encode_message(
					1u8,
					0,
					13,
					&[
						HeaderField::Path(filemanager1::OBJECT_PATH),
						HeaderField::Interface("org.freedesktop.DBus.Introspectable"),
						HeaderField::Member("Introspect"),
					],
					&[],
				))
				.unwrap();
			let R4 = read_message(&mut Server).unwrap();
			assert_eq!(R4.msg_type, 2u8);
			assert_eq!(R4.reply_serial, Some(13));
			let mut R = Reader::new(&R4.body, R4.le);
			assert!(R.string().unwrap().contains("org.freedesktop.FileManager1"));
		});

		let mut Bus = SessionBus::handshake(Client).unwrap();
		let Seen = Mutex::new(Vec::new());
		for _ in 0..4 {
			let Msg = read_message(&mut Bus.stream).unwrap();
			assert!(filemanager1::handle_message(&mut Bus, &Msg, &|req| {
				Seen.lock().unwrap().push(req);
			}));
		}
		ServerThread.join().unwrap();
		let Seen = Seen.into_inner().unwrap();
		assert_eq!(
			Seen,
			vec![
				filemanager1::Request::ShowItems(vec![PathBuf::from("/tmp/my doc.pdf")]),
				filemanager1::Request::ShowFolders(vec![PathBuf::from("/tmp/dir")]),
				filemanager1::Request::ShowItemProperties(vec![PathBuf::from("/tmp/direct.txt")]),
			]
		);

	}

	#[test]
	fn filemanager1_service_file_quotes_only_when_needed() {

		assert_eq!(
			filemanager1::service_text("/usr/bin/foldwick"),
			"[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/bin/foldwick --no-window\n"
		);
		assert_eq!(
			filemanager1::service_text("/home/u/My Apps/foldwick.AppImage"),
			"[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=\"/home/u/My Apps/foldwick.AppImage\" --no-window\n"
		);
		let Mimeapps = "[Added Associations]\ninode/directory=other.desktop;\n[Default Applications]\ninode/directory=com.foldwick.linux.desktop;org.kde.dolphin.desktop;\n";
		assert_eq!(filemanager1::parse_default_dir_handler(Mimeapps).as_deref(), Some("com.foldwick.linux.desktop"));
		assert_eq!(filemanager1::parse_default_dir_handler("[Added Associations]\ninode/directory=com.foldwick.linux.desktop;\n"), None);

	}

	#[test]
	fn filemanager1_drops_stale_service_file_when_another_fm_is_default() {

		let Dir = std::env::temp_dir().join(format!("fw-fm1-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let Cfg = Dir.join("config");
		let Data = Dir.join("data");
		std::fs::create_dir_all(&Cfg).unwrap();
		let Service = Data.join("dbus-1/services/org.foldwick.FileManager1.service");
		std::fs::create_dir_all(Service.parent().unwrap()).unwrap();
		std::fs::write(&Service, filemanager1::service_text("/usr/bin/foldwick")).unwrap();

		std::fs::write(Cfg.join("mimeapps.list"), "[Default Applications]\ninode/directory=com.foldwick.linux.desktop;\n").unwrap();
		let IsDefault = filemanager1::default_dir_handler_in(Some(&Cfg), Some(&Data), "KDE", "", "").as_deref()
			== Some(crate::default_fm::DESKTOP_ID);
		assert!(filemanager1::reconcile_service(false, IsDefault, Some(&Service)));
		assert!(Service.exists());

		std::fs::write(Cfg.join("mimeapps.list"), "[Default Applications]\ninode/directory=org.kde.dolphin.desktop;\n").unwrap();
		let IsDefault = filemanager1::default_dir_handler_in(Some(&Cfg), Some(&Data), "KDE", "", "").as_deref()
			== Some(crate::default_fm::DESKTOP_ID);
		assert!(!IsDefault);
		assert!(!filemanager1::reconcile_service(false, IsDefault, Some(&Service)));
		assert!(!Service.exists());

		let _ = std::fs::remove_dir_all(&Dir);

	}
}
