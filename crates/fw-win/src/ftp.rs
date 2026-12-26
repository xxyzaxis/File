use std::collections::HashMap;
use std::cell::OnceCell;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use fw_core::Entry;
use windows::Win32::Networking::WinInet::{
	FTP_FLAGS, FTP_TRANSFER_TYPE_ASCII, FTP_TRANSFER_TYPE_BINARY, FtpCommandA, FtpCreateDirectoryA, FtpCreateDirectoryW, FtpDeleteFileA,
	FtpDeleteFileW, FtpFindFirstFileA, FtpFindFirstFileW, FtpGetFileW, FtpOpenFileA, FtpPutFileW, FtpRemoveDirectoryA, FtpRemoveDirectoryW,
	FtpRenameFileA, FtpRenameFileW, FtpSetCurrentDirectoryA, FtpSetCurrentDirectoryW, INTERNET_DEFAULT_FTP_PORT,
	INTERNET_FLAG_NO_CACHE_WRITE, INTERNET_FLAG_PASSIVE, INTERNET_FLAG_RELOAD, INTERNET_OPEN_TYPE_PRECONFIG,
	INTERNET_SERVICE_FTP, InternetCloseHandle, InternetConnectW, InternetFindNextFileA, InternetFindNextFileW, InternetGetLastResponseInfoA,
	InternetOpenW, InternetReadFile, InternetWriteFile,
};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Globalization::{CP_ACP, CP_UTF8, GetACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte};
use windows::Win32::Storage::FileSystem::{WIN32_FIND_DATAA, WIN32_FIND_DATAW};
use windows::core::{BOOL, PCSTR, PCWSTR, PSTR};

use crate::wide::wide;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpUrl {
	pub host: String,
	pub port: u16,
	pub user: Option<String>,
	pub pass: Option<String>,
	pub path: String,
}

pub fn is_ftp(P: &Path) -> bool {
	P.to_str().is_some_and(|S| S.len() > 6 && S.as_bytes()[..6].eq_ignore_ascii_case(b"ftp://"))
}

pub fn is_remote(P: &Path) -> bool {
	is_ftp(P) || crate::sftp::is_sftp(P)
}

impl FtpUrl {
	pub fn parse(S: &str) -> Option<FtpUrl> {

		let S = S.replace('\\', "/");
		let Rest = S.get(..6).filter(|P| P.eq_ignore_ascii_case("ftp://")).map(|_| &S[6..])?;
		let (Authority, path) = match Rest.find('/') {
			Some(I) => (&Rest[..I], &Rest[I..]),
			None => (Rest, "/"),
		};
		let (Cred, Hostport) = match Authority.rfind('@') {
			Some(I) => (Some(&Authority[..I]), &Authority[I + 1..]),
			None => (None, Authority),
		};
		let (User, Pass) = match Cred {
			Some(c) => match c.split_once(':') {
				Some((U, P)) => (Some(U.to_string()), Some(P.to_string())),
				None => (Some(c.to_string()), None),
			},
			None => (None, None),
		};
		let (Host, Port) = match Hostport.rsplit_once(':') {
			Some((H, P)) if P.chars().all(|c| c.is_ascii_digit()) && !P.is_empty() => (H, P.parse().ok()?),
			_ => (Hostport, INTERNET_DEFAULT_FTP_PORT),
		};
		if Host.is_empty() {
			return None;
		}
		let mut path = path.replace("//", "/");
		while path.len() > 1 && path.ends_with('/') {
			path.pop();
		}
		Some(FtpUrl { host: Host.to_string(), port: Port, user: User, pass: Pass, path })

	}
}

type Login = (String, String);

type Key = (String, u16, Option<String>, Option<String>);

fn logins() -> &'static Mutex<HashMap<Key, Login>> {

	static LOGINS: OnceLock<Mutex<HashMap<Key, Login>>> = OnceLock::new();
	LOGINS.get_or_init(Default::default)

}

impl FtpUrl {
	fn key(&self) -> Key {
		(self.host.to_ascii_lowercase(), self.port, self.user.clone(), self.pass.clone())
	}

	fn server(&self) -> String {
		if self.port == INTERNET_DEFAULT_FTP_PORT { self.host.clone() } else { format!("{}:{}", self.host, self.port) }
	}
}

pub fn set_login(Url: &str, User: String, Password: String) {
	if let Some(U) = FtpUrl::parse(Url) {
		logins().lock().unwrap().insert(U.key(), (User, Password));
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
	pub url: String,
	pub server: String,
	pub user: Option<String>,
	pub refused: Option<String>,
}

const MARK: &str = "\u{1}ftp:";

impl Question {
	pub fn decode(Error: &str, Url: &str) -> Option<Question> {

		let Refused = match Error.strip_prefix(MARK)?.split_once('\n')? {
			("wrong", Answer) => Some(Answer.to_string()),
			_ => None,
		};
		let U = FtpUrl::parse(Url)?;
		Some(Question { url: Url.to_string(), server: U.server(), user: U.user, refused: Refused })

	}
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe {
				let _ = InternetCloseHandle(self.0);
			}
		}
	}
}

struct Conn {
	h: Handle,
	utf8: OnceCell<bool>,
}

impl Conn {
	fn utf8(&self) -> bool {
		*self.utf8.get_or_init(|| unsafe { FtpCommandA(self.h.0, false, FTP_TRANSFER_TYPE_ASCII, PCSTR(c"OPTS UTF8 ON".as_ptr().cast()), None, None) }.is_ok())
	}

	fn utf8_name(&self, path: &str) -> std::io::Result<Option<Vec<u8>>> {

		if path.is_ascii() {
			return Ok(None);
		}
		if self.utf8() {
			return Ok(Some(path.bytes().chain(std::iter::once(0)).collect()));
		}
		if in_system_code_page(path) {
			return Ok(None);
		}
		Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("sunucu bu addaki karakterleri desteklemiyor")))

	}

	fn transfer_result(&self) -> std::io::Result<()> {

		let (mut Code, mut Buf) = (0u32, vec![0u8; 4096]);
		let mut Len = Buf.len() as u32;
		if unsafe { InternetGetLastResponseInfoA(&mut Code, Some(PSTR(Buf.as_mut_ptr())), &mut Len) }.is_err() {
			return Ok(());
		}
		match refusal(&String::from_utf8_lossy(&Buf[..(Len as usize).min(Buf.len())])) {
			Some(Why) => Err(std::io::Error::other(Why)),
			None => Ok(()),
		}

	}
}

fn refusal(Answer: &str) -> Option<String> {

	let Last = Answer.lines().map(str::trim).rfind(|L| !L.is_empty())?;
	let B = Last.as_bytes();
	(B.len() >= 3 && matches!(B[0], b'4' | b'5') && B[1].is_ascii_digit() && B[2].is_ascii_digit()).then(|| Last.to_string())

}

fn in_system_code_page(S: &str) -> bool {

	if unsafe { GetACP() } == CP_UTF8 {
		return true;
	}
	let w: Vec<u16> = S.encode_utf16().collect();
	let mut Lost = BOOL(0);
	let N = unsafe { WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, &w, None, PCSTR::null(), Some(&mut Lost)) };
	N > 0 && !Lost.as_bool()

}

fn wininet_message(Code: i32) -> Option<&'static str> {
	Some(match Code {
		12002 => crate::tr::tr("zaman aşımı"),
		12007 => crate::tr::tr("sunucu adı çözülemedi"),
		12013 => crate::tr::tr("kullanıcı adı yanlış"),
		12014 => crate::tr::tr("parola yanlış"),
		12015 => crate::tr::tr("oturum açılamadı"),
		12029 => crate::tr::tr("sunucuya bağlanılamadı"),
		12030 => crate::tr::tr("bağlantı kesildi"),
		12031 => crate::tr::tr("bağlantı sunucu tarafından sıfırlandı"),
		12003 => crate::tr::tr("sunucu isteği reddetti"),
		12111 => crate::tr::tr("FTP oturumu iptal edildi"),
		_ => return None,
	})
}

fn describe(E: std::io::Error) -> String {
	match E.raw_os_error().and_then(wininet_message) {
		Some(M) => M.to_string(),
		None => E.to_string(),
	}
}

fn last_err(What: &str) -> std::io::Error {

	let E = std::io::Error::last_os_error();
	std::io::Error::new(E.kind(), format!("{What}: {}", describe(E)))

}

enum Refused {
	Server { answer: String, login: bool, error: std::io::Error },
	Other(std::io::Error),
}

impl From<Refused> for std::io::Error {
	fn from(R: Refused) -> Self {
		match R {
			Refused::Server { error: Error, .. } | Refused::Other(Error) => Error,
		}
	}
}

fn wants_login(Code: i32, Answer: &str, Anonymous: bool) -> bool {
	match Code {
		12013 | 12014 => !Answer.starts_with("421"),
		12003 | 12015 => Anonymous && ["530", "430", "332", "532"].iter().any(|c| Answer.starts_with(c)),
		_ => false,
	}
}

fn last_answer() -> String {

	let (mut Code, mut Buf) = (0u32, vec![0u8; 4096]);
	let mut Len = Buf.len() as u32;
	if unsafe { InternetGetLastResponseInfoA(&mut Code, Some(PSTR(Buf.as_mut_ptr())), &mut Len) }.is_err() {
		return String::new();
	}
	let Text = String::from_utf8_lossy(&Buf[..(Len as usize).min(Buf.len())]).into_owned();
	let Last = Text.lines().map(str::trim).rfind(|L| !L.is_empty()).unwrap_or_default();
	Last.chars().filter(|c| !c.is_control()).take(200).collect()

}

fn connect(U: &FtpUrl) -> std::io::Result<(Handle, Conn)> {
	Ok(sign_in(U, logins().lock().unwrap().get(&U.key()).cloned())?)
}

fn sign_in(U: &FtpUrl, Typed: Option<Login>) -> Result<(Handle, Conn), Refused> {

	let Agent = wide("foldwick");
	let Session = Handle(unsafe { InternetOpenW(PCWSTR(Agent.as_ptr()), INTERNET_OPEN_TYPE_PRECONFIG.0, PCWSTR::null(), PCWSTR::null(), 0) });
	if Session.0.is_null() {
		return Err(Refused::Other(last_err("InternetOpen")));
	}
	let Host = wide(&U.host);
	let (User, Pass) = match &Typed {
		Some((User, Pass)) => (Some(User.as_str()), Some(Pass.as_str())),
		None => (U.user.as_deref(), U.pass.as_deref()),
	};
	let (User, Pass) = (User.map(wide), Pass.map(wide));
	let P = |w: &Option<Vec<u16>>| w.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
	let Conn = Handle(unsafe {
		InternetConnectW(Session.0, PCWSTR(Host.as_ptr()), U.port, P(&User), P(&Pass), INTERNET_SERVICE_FTP, INTERNET_FLAG_PASSIVE, None)
	});
	if Conn.0.is_null() {
		let What = crate::tr::tr("FTP bağlantısı");
		let Code = std::io::Error::last_os_error().raw_os_error().unwrap_or_default();
		let Error = last_err(What);
		if !matches!(Code, 12003 | 12013..=12015) {
			return Err(Refused::Other(Error));
		}
		let Answer = last_answer();
		let Login = wants_login(Code, &Answer, User.is_none());
		let Error = if Login || Answer.is_empty() { Error } else { std::io::Error::other(format!("{What}: {Answer}")) };
		return Err(Refused::Server { answer: Answer, login: Login, error: Error });
	}
	Ok((Session, Conn { h: Conn, utf8: OnceCell::new() }))

}

pub fn list(Url: &str) -> std::io::Result<Vec<Entry>> {

	let U = parsed(Url)?;
	let (_s, Conn) = connect(&U)?;
	list_on(&Conn, &U.path)

}

pub fn list_or_ask(Url: &str) -> std::io::Result<Vec<Entry>> {

	let U = parsed(Url)?;
	let Typed = logins().lock().unwrap().get(&U.key()).cloned();
	match sign_in(&U, Typed.clone()) {
		Ok((_s, Conn)) => list_on(&Conn, &U.path),
		Err(Refused::Server { answer: Answer, login: Login, error: Error }) => {
			let mut Kept = logins().lock().unwrap();
			if Typed.is_some() && Kept.get(&U.key()) == Typed.as_ref() {
				Kept.remove(&U.key());
			}
			if !Login {
				return Err(Error);
			}
			let Sent = Typed.is_some() || U.pass.as_ref().is_some_and(|P| !P.is_empty());
			Err(std::io::Error::other(format!("{MARK}{}\n{Answer}", if Sent { "wrong" } else { "ask" })))
		}
		Err(E) => Err(E.into()),
	}

}

fn parsed(Url: &str) -> std::io::Result<FtpUrl> {
	FtpUrl::parse(Url).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("geçersiz FTP adresi")))
}

fn join(Dir: &str, Name: &str) -> String {
	if Dir == "/" { format!("/{Name}") } else { format!("{Dir}/{Name}") }
}

pub fn child_url(DirUrl: &str, Name: &str) -> String {
	format!("{}/{Name}", DirUrl.replace('\\', "/").trim_end_matches('/'))
}

fn failed(What: &str, E: windows::core::Error) -> std::io::Error {
	std::io::Error::other(format!("{What}: {}", describe(std::io::Error::from_raw_os_error(E.code().0 & 0xFFFF))))
}

pub fn delete(Url: &str, IsDir: bool) -> std::io::Result<()> {

	let U = parsed(Url)?;
	let (_s, Conn) = connect(&U)?;
	delete_on(&Conn, &U.path, IsDir, 0)

}

fn delete_on(Conn: &Conn, path: &str, IsDir: bool, Depth: u32) -> std::io::Result<()> {

	let (w, N) = (wide(path), Conn.utf8_name(path)?);
	if !IsDir {
		return match &N {
			Some(N) => unsafe { FtpDeleteFileA(Conn.h.0, PCSTR(N.as_ptr())) },
			None => unsafe { FtpDeleteFileW(Conn.h.0, PCWSTR(w.as_ptr())) },
		}
		.map_err(|E| failed(crate::tr::tr("FTP silme"), E));
	}
	if Depth > 64 {
		return Err(std::io::Error::other(crate::tr::tr("FTP silme: klasörler çok derin")));
	}
	for E in list_on(Conn, path)? {
		delete_on(Conn, &join(path, &E.name), E.is_dir(), Depth + 1)?;
	}
	match &N {
		Some(N) => unsafe { FtpRemoveDirectoryA(Conn.h.0, PCSTR(N.as_ptr())) },
		None => unsafe { FtpRemoveDirectoryW(Conn.h.0, PCWSTR(w.as_ptr())) },
	}
	.map_err(|E| failed(crate::tr::tr("FTP silme"), E))

}

pub fn rename(Url: &str, NewName: &str) -> std::io::Result<()> {

	let U = parsed(Url)?;
	let (_s, Conn) = connect(&U)?;
	let Parent = U.path.rsplit_once('/').map_or("/", |(P, _)| if P.is_empty() { "/" } else { P }).to_string();
	let To = join(&Parent, NewName);
	match (Conn.utf8_name(&U.path)?, Conn.utf8_name(&To)?) {
		(None, None) => {
			let (From, To) = (wide(&U.path), wide(&To));
			unsafe { FtpRenameFileW(Conn.h.0, PCWSTR(From.as_ptr()), PCWSTR(To.as_ptr())) }
		}
		_ => {
			let (From, To) = (format!("{}\0", U.path), format!("{To}\0"));
			unsafe { FtpRenameFileA(Conn.h.0, PCSTR(From.as_ptr()), PCSTR(To.as_ptr())) }
		}
	}
	.map_err(|E| failed(crate::tr::tr("FTP yeniden adlandırma"), E))

}

pub fn make_dir(DirUrl: &str, Name: &str) -> std::io::Result<()> {

	let U = parsed(DirUrl)?;
	let (_s, Conn) = connect(&U)?;
	let path = join(&U.path, Name);
	match Conn.utf8_name(&path)? {
		Some(N) => unsafe { FtpCreateDirectoryA(Conn.h.0, PCSTR(N.as_ptr())) },
		None => {
			let w = wide(&path);
			unsafe { FtpCreateDirectoryW(Conn.h.0, PCWSTR(w.as_ptr())) }
		}
	}
	.map_err(|E| failed(crate::tr::tr("FTP klasör oluşturma"), E))

}

fn safe_leaf_name(Name: &str) -> std::io::Result<&str> {

	if Name.is_empty()
		|| Name == "."
		|| Name == ".."
		|| Name.ends_with(['.', ' '])
		|| Name.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
	{
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("unsafe FTP entry name: {Name:?}")));
	}
	if fw_core::rename::is_device_name(Name) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("reserved FTP entry name: {Name:?}")));
	}
	Ok(Name)

}

pub fn download_into(Url: &str, IsDir: bool, DestDir: &Path) -> std::io::Result<std::path::PathBuf> {

	let U = parsed(Url)?;
	let RawName = U.path.rsplit('/').next().filter(|N| !N.is_empty()).unwrap_or("ftp");
	let Name = safe_leaf_name(RawName)?.to_string();
	let (_s, Conn) = connect(&U)?;
	let Local = DestDir.join(&Name);
	fetch(&Conn, &U.path, IsDir, &Local, 0)?;
	Ok(Local)

}

fn fetch(Conn: &Conn, path: &str, IsDir: bool, Local: &Path, Depth: u32) -> std::io::Result<()> {

	if !IsDir {
		return get_file(Conn, path, Local);
	}
	if Depth > 64 {
		return Err(std::io::Error::other(crate::tr::tr("FTP indirme: klasörler çok derin")));
	}
	std::fs::create_dir_all(Local)?;
	for E in list_on(Conn, path)? {
		let Ok(Leaf) = safe_leaf_name(&E.name) else {
			log::warn!("ftp download: left out {:?} in {path}", E.name);
			continue;
		};
		fetch(Conn, &join(path, Leaf), E.is_dir(), &Local.join(Leaf), Depth + 1)?;
	}
	Ok(())

}

pub fn upload_tree(Local: &Path, DirUrl: &str) -> std::io::Result<()> {

	let Name = Local.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("dosya adı yok")))?.to_string_lossy().into_owned();
	upload_tree_as(Local, DirUrl, &Name)

}

pub fn upload_tree_as(Local: &Path, DirUrl: &str, Name: &str) -> std::io::Result<()> {

	if Name.is_empty() || Name == "." || Name == ".." || Name.contains(['/', '\\']) {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("FTP upload: {Name}: not a name in one folder")));
	}
	if !Local.is_dir() {
		return upload_as(Local, DirUrl, Name);
	}
	let Name = Name.to_string();
	if let Err(E) = make_dir(DirUrl, &Name) {
		log::debug!("ftp mkdir {Name}: {E}");
	}
	let Inner = child_url(DirUrl, &Name);
	for E in std::fs::read_dir(Local)? {
		upload_tree(&E?.path(), &Inner)?;
	}
	Ok(())

}

fn list_plan(path: &str) -> (Option<&str>, String) {
	if path == "/" {
		(None, "/*".to_string())
	} else if path.contains(' ') {
		(Some(path), "*".to_string())
	} else {
		(None, format!("{path}/*"))
	}
}

fn list_on(Conn: &Conn, path: &str) -> std::io::Result<Vec<Entry>> {

	if Conn.utf8() {
		return list_utf8(Conn, path);
	}
	Conn.utf8_name(path)?;
	let (Cd, Pattern) = list_plan(path);
	let Pattern = match Cd.map(|Dir| wide(Dir)) {
		Some(Dir) if unsafe { FtpSetCurrentDirectoryW(Conn.h.0, PCWSTR(Dir.as_ptr())) }.is_ok() => wide(Pattern),
		Some(_) => wide(format!("{path}/*")),
		None => wide(Pattern),
	};
	let mut Data = WIN32_FIND_DATAW::default();
	let Find = Handle(unsafe {
		FtpFindFirstFileW(Conn.h.0, PCWSTR(Pattern.as_ptr()), Some(&mut Data), INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, None)
	});
	let mut Out = Vec::new();
	if Find.0.is_null() {
		return nothing_found();
	}
	loop {
		if let Some(E) = crate::listing::to_entry(&Data) {
			Out.push(E);
		}
		if unsafe { InternetFindNextFileW(Find.0, &mut Data as *mut _ as *mut _) }.is_err() {
			break;
		}
	}
	Ok(Out)

}

fn nothing_found() -> std::io::Result<Vec<Entry>> {

	let E = std::io::Error::last_os_error();
	if E.raw_os_error() == Some(18) {
		return Ok(Vec::new());
	}
	Err(std::io::Error::new(E.kind(), crate::tr::tr("FTP listeleme: {error}").replace("{error}", &describe(E))))

}

fn list_utf8(Conn: &Conn, path: &str) -> std::io::Result<Vec<Entry>> {

	let (Cd, Pattern) = list_plan(path);
	let Pattern = match Cd.map(|Dir| format!("{Dir}\0")) {
		Some(Dir) if unsafe { FtpSetCurrentDirectoryA(Conn.h.0, PCSTR(Dir.as_ptr())) }.is_ok() => format!("{Pattern}\0"),
		Some(_) => format!("{path}/*\0"),
		None => format!("{Pattern}\0"),
	};
	let mut Data = WIN32_FIND_DATAA::default();
	let Find = Handle(unsafe {
		FtpFindFirstFileA(Conn.h.0, PCSTR(Pattern.as_ptr()), Some(&mut Data), INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, None)
	});
	if Find.0.is_null() {
		return nothing_found();
	}
	let mut Out = Vec::new();
	loop {
		Out.extend(crate::listing::to_entry(&wide_find_data(&Data)));
		if unsafe { InternetFindNextFileA(Find.0, &mut Data as *mut _ as *mut _) }.is_err() {
			break;
		}
	}
	Ok(Out)

}

fn wide_find_data(D: &WIN32_FIND_DATAA) -> WIN32_FIND_DATAW {

	let Raw: Vec<u8> = D.cFileName.iter().map(|c| *c as u8).take_while(|c| *c != 0).collect();
	let Name = crate::encoding::decode_ini_ansi(&Raw, CP_ACP);
	let mut w = WIN32_FIND_DATAW {
		dwFileAttributes: D.dwFileAttributes,
		ftCreationTime: D.ftCreationTime,
		ftLastAccessTime: D.ftLastAccessTime,
		ftLastWriteTime: D.ftLastWriteTime,
		nFileSizeHigh: D.nFileSizeHigh,
		nFileSizeLow: D.nFileSizeLow,
		..Default::default()
	};
	for (To, c) in w.cFileName.iter_mut().take(259).zip(Name.encode_utf16()) {
		*To = c;
	}
	w

}

fn get_file(Conn: &Conn, path: &str, Local: &Path) -> std::io::Result<()> {

	let What = crate::tr::tr("FTP indirme");
	if let Some(Name) = Conn.utf8_name(path)? {
		let From = open_file(Conn, &Name, GENERIC_READ.0).map_err(|E| failed(What, E))?;
		let mut To = std::fs::File::create(Local)?;
		let mut Copy = || -> std::io::Result<()> {
			let mut Buf = vec![0u8; BLOCK];
			loop {
				let mut N = 0;
				unsafe { InternetReadFile(From.0, Buf.as_mut_ptr().cast(), BLOCK as u32, &mut N) }.map_err(|E| failed(What, E))?;
				if N == 0 {
					return Ok(());
				}
				To.write_all(&Buf[..N as usize])?;
			}
		};
		let R = Copy();
		drop((From, To));
		let R = R.and_then(|()| Conn.transfer_result());
		if R.is_err() {
			let _ = std::fs::remove_file(Local);
		}
		return R;
	}
	let (Remote, L) = (wide(path), wide(Local));
	unsafe { FtpGetFileW(Conn.h.0, PCWSTR(Remote.as_ptr()), PCWSTR(L.as_ptr()), false, 0, FTP_TRANSFER_TYPE_BINARY.0 | INTERNET_FLAG_RELOAD, None) }
		.map_err(|E| failed(What, E))

}

const BLOCK: usize = 64 * 1024;

fn open_file(Conn: &Conn, Name: &[u8], Access: u32) -> windows::core::Result<Handle> {

	let H = Handle(unsafe { FtpOpenFileA(Conn.h.0, PCSTR(Name.as_ptr()), Access, FTP_FLAGS(FTP_TRANSFER_TYPE_BINARY.0 | INTERNET_FLAG_RELOAD), None) });
	if H.0.is_null() { Err(windows::core::Error::from_thread()) } else { Ok(H) }

}

pub fn download(Url: &str, Dest: &Path) -> std::io::Result<()> {

	let U = parsed(Url)?;
	let (_s, Conn) = connect(&U)?;
	get_file(&Conn, &U.path, Dest)

}

pub fn upload(Local: &Path, DirUrl: &str) -> std::io::Result<()> {

	let Name = Local.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("dosya adı yok")))?;
	upload_as(Local, DirUrl, &Name.to_string_lossy())

}

fn upload_as(Local: &Path, DirUrl: &str, Name: &str) -> std::io::Result<()> {

	let U = FtpUrl::parse(DirUrl).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr::tr("geçersiz FTP adresi")))?;
	let (_s, Conn) = connect(&U)?;
	let RemotePath = if U.path == "/" { format!("/{Name}") } else { format!("{}/{Name}", U.path) };
	let Error = |E: std::io::Error| std::io::Error::other(crate::tr::tr("FTP yükleme: {error}").replace("{error}", &describe(E)));
	let OsError = |E: windows::core::Error| Error(std::io::Error::from_raw_os_error(E.code().0 & 0xFFFF));
	if let Some(Name) = Conn.utf8_name(&RemotePath).map_err(Error)? {
		let mut From = std::fs::File::open(Local)?;
		let To = open_file(&Conn, &Name, GENERIC_WRITE.0).map_err(OsError)?;
		let mut Buf = vec![0u8; BLOCK];
		loop {
			let N = From.read(&mut Buf)?;
			if N == 0 {
				break;
			}
			let mut Sent = 0;
			while Sent < N {
				let mut w = 0;
				unsafe { InternetWriteFile(To.0, Buf[Sent..N].as_ptr().cast(), (N - Sent) as u32, &mut w) }.map_err(OsError)?;
				if w == 0 {
					return Err(Error(std::io::ErrorKind::WriteZero.into()));
				}
				Sent += w as usize;
			}
		}
		drop(To);
		return Conn.transfer_result().map_err(Error);
	}
	let Remote = wide(&RemotePath);
	let L = wide(Local);
	unsafe { FtpPutFileW(Conn.h.0, PCWSTR(L.as_ptr()), PCWSTR(Remote.as_ptr()), FTP_TRANSFER_TYPE_BINARY, None) }.map_err(OsError)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_child_address_has_slashes_whatever_the_folder_had() {

		assert_eq!(child_url(r"ftp://h:21\DCIM", "a b.jpg"), "ftp://h:21/DCIM/a b.jpg");
		assert_eq!(child_url("ftp://h/", "x"), "ftp://h/x");
		assert_eq!(join("/", "x"), "/x");
		assert_eq!(join("/a", "x"), "/a/x");

	}

	#[test]
	fn a_folder_with_a_space_is_listed_from_inside_it() {

		assert_eq!(list_plan("/"), (None, "/*".to_string()));
		assert_eq!(list_plan("/IMPRESSORAS"), (None, "/IMPRESSORAS/*".to_string()));
		assert_eq!(list_plan("/_MODULOS/CAIXA TOTEM ANDROID"), (Some("/_MODULOS/CAIXA TOTEM ANDROID"), "*".to_string()));

	}

	#[test]
	fn a_failed_transfer_is_read_from_the_servers_last_line() {

		assert_eq!(refusal("150 go\r\n552 disk full\r\n").as_deref(), Some("552 disk full"));
		assert_eq!(refusal("421 bye").as_deref(), Some("421 bye"));
		for Fine in ["", "226 done\r\n", "550 no\r\n226 done\r\n", "55", "5 files", "çok"] {
			assert_eq!(refusal(Fine), None, "{Fine:?}");
		}

	}

	#[test]
	fn a_listed_name_is_read_as_utf8() {

		let Data = |Raw: &[u8]| {
			let mut D = WIN32_FIND_DATAA { nFileSizeLow: 7, ..Default::default() };
			for (To, c) in D.cFileName.iter_mut().zip(Raw) {
				*To = *c as _;
			}
			crate::listing::to_entry(&wide_find_data(&D)).unwrap()
		};
		assert_eq!((&*Data("远程 é.txt".as_bytes()).name, Data("远程 é.txt".as_bytes()).size), ("远程 é.txt", 7));
		assert!(Data(b"caf\xE9.txt").name.starts_with("caf"));

	}

	#[test]
	fn a_name_the_code_page_lacks_is_known() {

		assert!(in_system_code_page("report (2).txt"));
		assert_eq!(in_system_code_page("远程 ğ ไทย"), unsafe { GetACP() } == CP_UTF8);

	}

	#[test]
	fn parse_urls() {

		let U = FtpUrl::parse("ftp://user:pw@example.com:2121/pub/dir/").unwrap();
		assert_eq!((U.host.as_str(), U.port, U.user.as_deref(), U.pass.as_deref(), U.path.as_str()), ("example.com", 2121, Some("user"), Some("pw"), "/pub/dir"));
		let U = FtpUrl::parse(r"ftp://example.com\pub\x").unwrap();
		assert_eq!((U.port, U.path.as_str(), U.user), (21, "/pub/x", None));
		assert_eq!(FtpUrl::parse("ftp://h").unwrap().path, "/");
		assert!(FtpUrl::parse("http://h").is_none());
		assert!(is_ftp(Path::new("FTP://h/x")));
		assert!(!is_ftp(Path::new(r"C:\Öğrenci")));
		assert!(!is_ftp(Path::new(r"C:\aaç")));

	}

	#[test]
	fn safe_leaf_name_rejects_traversal_and_reserved_names() {

		assert_eq!(safe_leaf_name("report.pdf").unwrap(), "report.pdf");
		assert_eq!(safe_leaf_name("my folder").unwrap(), "my folder");
		for Bad in ["", ".", "..", "a/b", r"a\b", r"..\..\evil", "C:evil", "CON", "COM²", "conin$.txt", "nul.txt", "foo.", "foo ", "a\0b"] {
			assert!(safe_leaf_name(Bad).is_err(), "expected {Bad:?} to be rejected");
		}

	}

	#[test]
	fn only_a_refused_login_asks_for_one() {

		assert!(wants_login(12014, "530 Login incorrect.", false));
		assert!(wants_login(12015, "530 Login incorrect.", true), "no anonymous login");
		assert!(wants_login(12003, "530 This server does not allow anonymous", true));
		assert!(!wants_login(12015, "421 Too many connections", true));
		assert!(!wants_login(12014, "421 Too many connections", false));
		assert!(!wants_login(12003, "530 Non-anonymous sessions must use encryption.", false), "no password would help");
		assert!(!wants_login(12003, "503 Use AUTH first.", true));
		assert!(!wants_login(12029, "", true), "no server there");

	}

	#[test]
	fn a_question_leaves_the_password_out_of_its_text() {

		let Q = Question::decode(&format!("{MARK}ask\n"), "ftp://me@h:2121/a").unwrap();
		assert_eq!((Q.server.as_str(), Q.user.as_deref(), Q.refused), ("h:2121", Some("me"), None));
		let Q = Question::decode(&format!("{MARK}wrong\n530 No"), "ftp://h/a").unwrap();
		assert_eq!((Q.server.as_str(), Q.user, Q.refused.as_deref()), ("h", None, Some("530 No")));
		assert_eq!(Question::decode("FTP: 530 No", "ftp://h/a"), None);

	}

	fn login_server() -> u16 {

		use std::io::{BufRead, BufReader, Write};
		let L = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let Port = L.local_addr().unwrap().port();
		std::thread::spawn(move || {
			for S in L.incoming().flatten() {
				std::thread::spawn(move || {
					let mut Out = S.try_clone().unwrap();
					let _ = Out.write_all(b"220 hi\r\n");
					let mut User = String::new();
					for Line in BufReader::new(S).lines().map_while(Result::ok) {
						let Answer = match Line.split_once(' ').unwrap_or((&Line, "")) {
							("USER", "stranger") => "530 No such user.",
							("USER", U) => {
								User = U.to_string();
								"331 password please"
							}
							("PASS", "right") if User == "me" => "230 in",
							("PASS", _) => "530 Login incorrect.",
							_ => "500 no",
						};
						if Out.write_all(format!("{Answer}\r\n").as_bytes()).is_err() {
							break;
						}
					}
				});
			}
		});
		Port

	}

	#[test]
	fn a_login_is_asked_for_and_then_used_by_everything() {

		let Port = login_server();
		for Url in [format!("ftp://127.0.0.1:{Port}/d"), format!("ftp://me@127.0.0.1:{Port}/d")] {
			let Asked = || Question::decode(&list_or_ask(&Url).unwrap_err().to_string(), &Url);
			assert_eq!(Asked().expect("asks").refused, None, "{Url}: nothing was typed yet");
			assert!(Question::decode(&list(&Url).unwrap_err().to_string(), &Url).is_none());
			set_login(&Url, "me".into(), "bad".into());
			assert_eq!(Asked().expect("asks again").refused.as_deref(), Some("530 Login incorrect."));
			assert_eq!(Asked().expect("asks").refused, None, "a refused login is not kept");
			set_login(&Url, "stranger".into(), "right".into());
			assert!(list_or_ask(&Url).unwrap_err().to_string().contains("530 No such user."), "the server's own words");
			assert_eq!(Asked().expect("asks again").refused, None, "a name turned away is not kept either");
			set_login(&Url, "me".into(), "right".into());
			assert!(connect(&parsed(&Url).unwrap()).is_ok());
			assert!(connect(&parsed(&child_url(&Url, "a.txt")).unwrap()).is_ok(), "an item of the folder");
			assert!(Asked().is_none(), "signed in: what fails now is the listing, which this server has not");
		}
		assert!(connect(&parsed(&format!("ftp://me:bad@127.0.0.1:{Port}/d")).unwrap()).is_err());

	}

	#[test]
	fn live_server() {

		let Ok(Base) = std::env::var("FW_FTP_TEST") else { return };
		let Entries = list(&Base).expect("list");
		eprintln!("{:?}", Entries.iter().map(|E| E.name.to_string()).collect::<Vec<_>>());
		assert!(!Entries.is_empty());
		let File = Entries.iter().find(|E| !E.is_dir()).expect("a file");
		let Dest = std::env::temp_dir().join(format!("fw-ftp-{}", File.name));
		download(&format!("{Base}/{}", File.name), &Dest).expect("download");
		assert_eq!(std::fs::metadata(&Dest).unwrap().len(), File.size);
		let _ = std::fs::remove_file(Dest);

	}

	#[test]
	fn live_server_names() {

		let Ok(Base) = std::env::var("FW_FTP_TEST") else { return };
		let Dir = std::env::temp_dir().join(format!("fw-ftp-远程-{}", std::process::id()));
		let Tree = Dir.join("文件夹 ğ");
		std::fs::create_dir_all(&Tree).unwrap();
		let Body: Vec<u8> = (0..200_000u32).map(|I| I as u8).collect();
		std::fs::write(Tree.join("远程é.bin"), &Body).unwrap();
		std::fs::write(Tree.join("empty 空.txt"), b"").unwrap();
		let Names = |Url: &str| list(Url).unwrap().iter().map(|E| E.name.to_string()).collect::<std::collections::BTreeSet<_>>();
		let Set = |N: &[&str]| N.iter().map(|N| N.to_string()).collect::<std::collections::BTreeSet<_>>();
		upload_tree(&Tree, &Base).expect("upload");
		let Up = child_url(&Base, "文件夹 ğ");
		assert!(Names(&Base).contains("文件夹 ğ"));
		assert_eq!(Names(&Up), Set(&["远程é.bin", "empty 空.txt"]));
		rename(&child_url(&Up, "远程é.bin"), "plain.bin").expect("rename to ASCII");
		rename(&child_url(&Up, "plain.bin"), "改名.bin").expect("rename from ASCII");
		make_dir(&Up, "新建").expect("make a folder");
		let Back = Dir.join("回来");
		std::fs::create_dir_all(&Back).unwrap();
		let Got = download_into(&Up, true, &Back).expect("download");
		assert_eq!(std::fs::read(Got.join("改名.bin")).unwrap(), Body);
		assert_eq!(std::fs::read(Got.join("empty 空.txt")).unwrap(), b"");
		assert!(Got.join("新建").is_dir());
		delete(&Up, true).expect("delete");
		assert!(!Names(&Base).contains("文件夹 ğ"));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}
