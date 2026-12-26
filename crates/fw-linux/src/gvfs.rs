use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SCHEMES: [&str; 5] = ["smb://", "dav://", "davs://", "nfs://", "afp://"];

pub fn is_uri(Text: &str) -> bool {

	let T = Text.trim();
	SCHEMES.iter().any(|S| T.len() > S.len() && T[..S.len()].eq_ignore_ascii_case(S))

}

fn root() -> Option<PathBuf> {
	std::env::var_os("XDG_RUNTIME_DIR").filter(|V| !V.is_empty()).map(|D| PathBuf::from(D).join("gvfs"))
}

pub fn mount(Uri: &str, Limit: Duration) -> anyhow::Result<PathBuf> {

	let Uri = Uri.trim();
	anyhow::ensure!(is_uri(Uri), "not a network address: {Uri}");
	if let Some(P) = local_path(Uri, Limit) {
		return Ok(P);
	}
	let mut Guest = String::new();
	for Args in [vec!["mount", "-a", Uri], vec!["mount", Uri]] {
		match run_gio(&Args, Limit) {
			Ok(_) => {
				if let Some(P) = local_path(Uri, Limit) {
					return Ok(P);
				}
			}
			Err(E) if Guest.is_empty() => Guest = E,
			Err(_) => {}
		}
	}
	if let Some(P) = local_path(Uri, Limit) {
		return Ok(P);
	}
	anyhow::bail!("{Uri}: {}", why_not(&Guest, host_resolves(Uri)))

}

fn why_not(Guest: &str, Resolves: Option<bool>) -> String {

	if Resolves == Some(false) {
		return "server name not resolved".to_string();
	}
	if Guest == NO_GIO {
		return NO_GIO.to_string();
	}
	if Guest == "the server asks for a user name and password" || Guest.to_ascii_lowercase().contains("denied") {
		return "the server asks for a user name and password".to_string();
	}
	let Reason = Guest.rsplit(": ").next().unwrap_or("").trim();
	if Reason.is_empty() { "could not connect".to_string() } else { Reason.to_string() }

}

fn host_resolves(Uri: &str) -> Option<bool> {

	use std::net::ToSocketAddrs;
	let Rest = Uri.split_once("://")?.1;
	let Authority = Rest.split('/').next()?;
	let HostPort = Authority.rsplit_once('@').map_or(Authority, |(_, H)| H);
	let Host = match HostPort.strip_prefix('[') {
		Some(V6) => V6.split_once(']')?.0,
		None => HostPort.split(':').next()?,
	};
	if Host.is_empty() {
		return None;
	}
	Some((Host, 0).to_socket_addrs().map(|mut A| A.next().is_some()).unwrap_or(false))

}

const NO_GIO: &str = "GVfs is not installed (the gio command was not found)";

pub fn wants_login(E: &anyhow::Error) -> bool {

	let S = E.to_string();
	S.ends_with("the server asks for a user name and password") || S.ends_with("the user name or password was not accepted")

}

pub fn login_refused(E: &anyhow::Error) -> bool {
	E.to_string().ends_with("the user name or password was not accepted")
}

pub fn login_target(Uri: &str) -> String {

	let Authority = Uri.split_once("://").map_or("", |(_, R)| R).split('/').next().unwrap_or("");
	let (User, HostPort) = match Authority.rsplit_once('@') {
		Some((U, H)) => (U.to_string(), H),
		None => (std::env::var("USER").unwrap_or_default(), Authority),
	};
	let Host = HostPort.strip_prefix('[').and_then(|V6| V6.split_once(']')).map_or_else(|| HostPort.split(':').next().unwrap_or(""), |(H, _)| H);
	if User.is_empty() { Host.to_string() } else { format!("{User}@{Host}") }

}

pub fn mount_with_password(Uri: &str, Password: &str, Limit: Duration) -> anyhow::Result<PathBuf> {

	let Uri = Uri.trim();
	anyhow::ensure!(is_uri(Uri), "not a network address: {Uri}");
	if let Some(P) = local_path(Uri, Limit) {
		return Ok(P);
	}
	let mut child = Command::new("gio")
		.args(["mount", Uri])
		.env("LC_ALL", "C")
		.stdin(Stdio::piped())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.map_err(|E| if E.kind() == std::io::ErrorKind::NotFound { anyhow::anyhow!("{Uri}: {NO_GIO}") } else { anyhow::anyhow!("gio: {E}") })?;
	let (Some(mut Stdin), Some(mut Stdout)) = (child.stdin.take(), child.stdout.take()) else { anyhow::bail!("gio: no pipes") };
	let (Tx, Rx) = std::sync::mpsc::channel::<Vec<u8>>();
	std::thread::spawn(move || {
		let mut Buf = [0u8; 512];
		while let Ok(N) = Stdout.read(&mut Buf) {
			if N == 0 || Tx.send(Buf[..N].to_vec()).is_err() {
				break;
			}
		}
	});
	let Stop = |child: &mut Child, Why: &str| {
		let _ = child.kill();
		let _ = child.wait();
		anyhow::anyhow!("{Uri}: {Why}")
	};
	let Began = Instant::now();
	let mut Printed = String::new();
	let mut Passwords = 0;
	loop {
		if Began.elapsed() > Limit {
			return Err(Stop(&mut child, "the server did not answer in time"));
		}
		match Rx.recv_timeout(Duration::from_millis(50)) {
			Ok(Chunk) => Printed.push_str(&String::from_utf8_lossy(&Chunk)),
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
			Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
		}
		let Some(Q) = question(&Printed) else { continue };
		let Answer = match &Q {
			Question::User | Question::Domain => String::new(),
			Question::Password if Passwords == 0 => Password.to_string(),
			Question::Password => return Err(Stop(&mut child, "the user name or password was not accepted")),
			Question::Other(Line) => return Err(Stop(&mut child, &format!("gio asked what foldwick cannot answer yet: {Line}"))),
		};
		Passwords += usize::from(Q == Question::Password);
		Printed.clear();
		if writeln!(Stdin, "{Answer}").is_err() {
			break;
		}
	}
	drop(Stdin);
	let Status = loop {
		match child.try_wait() {
			Ok(Some(S)) => break S,
			Ok(None) if Began.elapsed() < Limit => std::thread::sleep(Duration::from_millis(50)),
			Ok(None) => return Err(Stop(&mut child, "the server did not answer in time")),
			Err(E) => return Err(Stop(&mut child, &E.to_string())),
		}
	};
	let mut Failure = String::new();
	if let Some(mut E) = child.stderr.take() {
		let _ = E.read_to_string(&mut Failure);
	}
	if Status.success()
		&& let Some(P) = local_path(Uri, Limit)
	{
		return Ok(P);
	}
	let Reason = Failure.trim().rsplit(": ").next().unwrap_or("").trim();
	anyhow::bail!("{Uri}: {}", if Reason.is_empty() { "could not connect" } else { Reason })

}

#[derive(Debug, PartialEq, Eq)]
enum Question {
	User,
	Domain,
	Password,
	Other(String),
}

fn question(Printed: &str) -> Option<Question> {

	if !Printed.ends_with(": ") {
		return None;
	}
	let Line = Printed.trim_end().rsplit('\n').next().unwrap_or("").trim();
	Some(if Line.starts_with("User") {
		Question::User
	} else if Line.starts_with("Domain") {
		Question::Domain
	} else if Line.starts_with("Password") {
		Question::Password
	} else {
		Question::Other(Line.to_string())
	})

}

pub fn unmount(Dir: &Path, Limit: Duration) -> anyhow::Result<()> {

	let List = run_gio(&["mount", "-l"], Limit).map_err(|E| anyhow::anyhow!("gio: {E}"))?;
	let Uri = List
		.lines()
		.filter_map(|L| L.trim().strip_prefix("Mount(").and_then(|R| R.split_once(" -> ")).map(|(_, U)| U.trim()))
		.find(|U| local_path(U, Limit).as_deref() == Some(Dir))
		.ok_or_else(|| anyhow::anyhow!("{}: not a connected network place", Dir.display()))?
		.to_string();
	run_gio(&["mount", "-u", &Uri], Limit).map(|_| ()).map_err(|E| anyhow::anyhow!("{Uri}: {E}"))

}

pub fn mount_label(P: &Path) -> Option<String> {

	let root = root()?;
	let Name = P.file_name()?;
	(P.parent()? == root).then(|| mount_name(&Name.to_string_lossy()))

}

fn local_path(Uri: &str, Limit: Duration) -> Option<PathBuf> {

	let Out = run_gio(&["info", "-a", "standard::name", Uri], Limit).ok()?;
	Out.lines().find_map(|L| L.trim().strip_prefix("local path: ")).map(PathBuf::from).filter(|P| P.is_absolute())

}

fn run_gio(Args: &[&str], Limit: Duration) -> Result<String, String> {

	let mut child = Command::new("gio")
		.args(Args)
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
		.map_err(|E| if E.kind() == std::io::ErrorKind::NotFound { NO_GIO.to_string() } else { format!("gio: {E}") })?;
	let Began = Instant::now();
	loop {
		match child.try_wait() {
			Ok(Some(Status)) => {
				let Out = child.wait_with_output().map_err(|E| E.to_string())?;
				let Text = String::from_utf8_lossy(&Out.stdout).into_owned();
				if Status.success() {
					return Ok(Text);
				}
				let Failure = String::from_utf8_lossy(&Out.stderr).trim().to_string();
				return Err(if Text.contains("Authentication Required") { "the server asks for a user name and password".to_string() } else { Failure });
			}
			Ok(None) if Began.elapsed() < Limit => std::thread::sleep(Duration::from_millis(50)),
			Ok(None) => {
				let _ = child.kill();
				let _ = child.wait();
				return Err("the server did not answer in time".into());
			}
			Err(E) => return Err(E.to_string()),
		}
	}

}

pub fn mounts() -> Vec<(String, PathBuf)> {

	let Some(root) = root() else { return Vec::new() };
	let Ok(Rd) = std::fs::read_dir(&root) else { return Vec::new() };
	let mut Out: Vec<(String, PathBuf)> = Rd.flatten().map(|E| (mount_name(&E.file_name().to_string_lossy()), E.path())).collect();
	Out.sort_by(|A, B| fw_core::sort::natural_cmp(&A.0, &B.0));
	Out

}

pub(crate) fn mount_name(Folder: &str) -> String {

	let Some((Kind, Rest)) = Folder.split_once(':') else { return Folder.to_string() };
	let Field = |K: &str| Rest.split(',').find_map(|Kv| Kv.split_once('=').filter(|(Key, _)| *Key == K).map(|(_, V)| unescape(V)));
	let Host = Field("server").or_else(|| Field("host"));
	let What = Field("share").or_else(|| Field("user")).or_else(|| Field("prefix").map(|P| P.trim_matches('/').to_string()).filter(|P| !P.is_empty()));
	match (What, Host) {
		(Some(W), Some(H)) => format!("{W} on {H}"),
		(None, Some(H)) => H,
		_ => Kind.to_string(),
	}

}

fn unescape(S: &str) -> String {

	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'%'
			&& I + 2 < B.len()
			&& let Some(V) = std::str::from_utf8(&B[I + 1..I + 3]).ok().and_then(|H| u8::from_str_radix(H, 16).ok())
		{
			Out.push(V);
			I += 3;
			continue;
		}
		Out.push(B[I]);
		I += 1;
	}
	String::from_utf8_lossy(&Out).into_owned()

}

pub fn is_mounted_path(P: &Path) -> bool {
	root().is_some_and(|R| P.starts_with(R))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn network_addresses_are_told_apart() {

		assert!(is_uri("smb://nas/docs"));
		assert!(is_uri(" SMB://Nas/Docs "));
		assert!(!is_uri("sftp://me@box/home"), "SFTP is foldwick's own");
		assert!(!is_uri("smb://"), "a scheme alone is no place");
		assert!(!is_uri("/home/me"));
		assert!(!is_uri("https://example.com"));
		assert!(!is_uri("ftp://host/"), "FTP is foldwick's own");

	}

	#[test]
	fn mount_folders_get_readable_names() {

		assert_eq!(mount_name("smb-share:server=127.0.0.1,share=rftest"), "rftest on 127.0.0.1");
		assert_eq!(mount_name("sftp:host=box.local,user=me"), "me on box.local");
		assert_eq!(mount_name("dav:host=cloud,ssl=true,prefix=%2Fremote.php%2Fwebdav"), "remote.php/webdav on cloud");
		assert_eq!(mount_name("smb-share:server=nas,share=my%20files"), "my files on nas");
		assert_eq!(mount_name("odd"), "odd");

	}

	#[test]
	fn a_failed_mount_says_why_from_the_guest_try() {

		assert_eq!(why_not("gio: smb://h/priv/: Anonymous access denied", Some(true)), "the server asks for a user name and password");
		assert_eq!(why_not("the server asks for a user name and password", Some(true)), "the server asks for a user name and password");
		assert_eq!(why_not("gio: smb://h/nosuch/: Failed to mount Windows share: No such file or directory", Some(true)), "No such file or directory");
		assert_eq!(why_not("gio: smb://h:1446/pub/: Failed to mount Windows share: Connection refused", Some(true)), "Connection refused");
		assert_eq!(why_not("gio: smb://nohost.invalid/x/: Failed to mount Windows share: Invalid argument", Some(false)), "server name not resolved");
		assert_eq!(why_not("", None), "could not connect");
		assert_eq!(why_not(NO_GIO, Some(true)), NO_GIO, "not the 'No such file or directory' of a missing share");

	}

	#[test]
	fn the_server_name_is_read_from_the_address() {

		assert_eq!(host_resolves("smb://localhost/docs"), Some(true));
		assert_eq!(host_resolves("sftp://me@localhost:2222/home"), Some(true));
		assert_eq!(host_resolves("smb://nohost.invalid/x"), Some(false));
		assert_eq!(host_resolves("smb:///x"), None);

	}

	#[test]
	fn gio_questions_are_read_once_whole() {

		assert_eq!(question("Authentication Required\nEnter user and password for share \u{201c}docs\u{201d} on \u{201c}nas\u{201d}:\nUser [me]: "), Some(Question::User));
		assert_eq!(question("Domain [WORKGROUP]: "), Some(Question::Domain));
		assert_eq!(question("Password: "), Some(Question::Password));
		assert_eq!(question("Authentication Required\nUser [m"), None, "not whole yet");
		assert_eq!(question("Pass"), None);
		assert_eq!(question("Choice [0]: "), Some(Question::Other("Choice [0]:".into())));

	}

	#[test]
	fn the_password_is_asked_for_the_user_gvfs_signs_in_as() {

		assert_eq!(login_target("smb://me@nas/docs"), "me@nas");
		assert_eq!(login_target("smb://me@nas:1445/docs"), "me@nas");
		assert_eq!(login_target("smb://DOM;me@[::1]:445/x"), "DOM;me@::1");
		let User = std::env::var("USER").unwrap_or_default();
		assert_eq!(login_target("smb://nas/docs"), if User.is_empty() { "nas".to_string() } else { format!("{User}@nas") });

	}

	#[test]
	fn only_a_mount_folder_has_a_place_name() {

		let Some(root) = root() else { return };
		assert_eq!(mount_label(&root.join("smb-share:server=nas,share=docs")).as_deref(), Some("docs on nas"));
		assert_eq!(mount_label(&root.join("smb-share:server=nas,share=docs").join("sub")), None);
		assert_eq!(mount_label(&root), None);
		assert_eq!(mount_label(Path::new("/home")), None);

	}

	#[test]
	fn a_missing_gio_or_address_fails_instead_of_waiting() {
		assert!(mount("/not/a/uri", Duration::from_millis(100)).is_err());
	}
}
