use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use anyhow::{Result, bail};

use crate::git_program;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileState {
	Modified,
	Added,
	Deleted,
	Renamed,
	Untracked,
	Ignored,
	Conflicted,
}

impl FileState {
	fn rank(self) -> u8 {
		match self {
			FileState::Conflicted => 4,
			FileState::Modified | FileState::Added | FileState::Deleted | FileState::Renamed => 3,
			FileState::Untracked => 2,
			FileState::Ignored => 1,
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			FileState::Modified => "Değiştirildi",
			FileState::Added => "Eklendi",
			FileState::Deleted => "Silindi",
			FileState::Renamed => "Yeniden adlandırıldı",
			FileState::Untracked => "İzlenmiyor",
			FileState::Ignored => "Yoksayıldı",
			FileState::Conflicted => "Çakışma",
		}
	}
}

#[derive(Debug, Clone, Default)]
pub struct GitStatus {
	pub root: PathBuf,
	pub branch: String,
	pub ahead: u32,
	pub behind: u32,
	pub files: HashMap<PathBuf, FileState>,
	pub dirs: HashMap<PathBuf, FileState>,
}

impl GitStatus {
	pub fn reindex(&mut self) {

		let mut Dirs: HashMap<PathBuf, FileState> = HashMap::new();
		for (P, &St) in &self.files {
			if St == FileState::Ignored {
				continue;
			}
			let Folded = match St {
				FileState::Conflicted => FileState::Conflicted,
				FileState::Untracked => FileState::Untracked,
				_ => FileState::Modified,
			};
			for a in P.ancestors().skip(1) {
				if a.as_os_str().is_empty() {
					break;
				}
				Dirs.entry(a.to_path_buf())
					.and_modify(|Cur| {
						if Folded.rank() > Cur.rank() || (Folded.rank() == Cur.rank() && Folded == FileState::Modified) {
							*Cur = Folded;
						}
					})
					.or_insert(Folded);
			}
		}
		self.dirs = Dirs;

	}

	pub fn is_clean(&self) -> bool {
		self.files.values().all(|&S| S == FileState::Ignored)
	}
}

pub fn repo_root(Dir: &Path) -> Option<PathBuf> {
	Dir.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf)
}

pub fn in_sandboxie_sandbox(Dir: &Path) -> bool {

	let Parts: Vec<String> = Dir
		.components()
		.filter_map(|c| match c {
			std::path::Component::Normal(P) => Some(P.to_string_lossy().to_lowercase()),
			_ => None,
		})
		.collect();
	Parts.iter().enumerate().any(|(I, P)| {
		P == "sandbox"
			&& [2usize, 3].iter().any(|&Skip| {
				let At = I + Skip;
				(Parts.get(At).is_some_and(|P| P == "drive")
					&& Parts.get(At + 1).is_some_and(|P| P.len() == 1 && P.bytes().all(|b| b.is_ascii_alphabetic())))
					|| (Parts.get(At).is_some_and(|P| P == "user") && Parts.get(At + 1).is_some_and(|P| P == "current"))
			})
	})

}

#[derive(Debug, Default, PartialEq, Eq)]
struct RepoOverrides {
	args: Vec<String>,
	partial: bool,
}

fn overrides_from(Listing: &[u8], Scoped: bool) -> Result<RepoOverrides> {

	let mut Fields: Vec<&[u8]> = Listing.split(|&b| b == 0).collect();
	Fields.pop();
	if let Some(First) = Fields.first_mut() {
		*First = First.rsplit(|&b| b == b'\n').next().unwrap_or_default();
		if !Scoped && First.windows(7).skip(1).any(|W| W.eq_ignore_ascii_case(b"filter.")) {
			bail!(crate::tr::tr("git config çıktısı anlaşılamadı"));
		}
	}
	if Scoped && Fields.len() % 2 != 0 {
		bail!(crate::tr::tr("git config çıktısı anlaşılamadı"));
	}
	let Entries: Vec<(bool, &[u8])> = if Scoped {
		Fields.chunks_exact(2).map(|e| (!matches!(e[0], b"system" | b"global" | b"command"), e[1])).collect()
	} else {
		Fields.into_iter().map(|K| (true, K)).collect()
	};
	let Starts = |Key: &[u8], Prefix: &str| Key.get(..Prefix.len()).is_some_and(|K| K.eq_ignore_ascii_case(Prefix.as_bytes()));
	let Ends = |Key: &[u8], Suffix: &str| {
		Key.len().checked_sub(Suffix.len()).is_some_and(|At| Key[At..].eq_ignore_ascii_case(Suffix.as_bytes()))
	};
	let Every = Entries.iter().any(|&(Repo, Key)| Repo && Starts(Key, "lfs.extension."));
	let mut Names = std::collections::BTreeSet::new();
	let mut Partial = false;
	for (Repo, Key) in Entries {
		Partial |= Ends(Key, ".promisor") || Ends(Key, ".partialclonefilter") || Ends(Key, "extensions.partialclone");
		if (!Repo && !Every) || !Starts(Key, "filter.") {
			continue;
		}
		let Rest = &Key["filter.".len()..];
		let Some(Dot) = Rest.iter().rposition(|&b| b == b'.') else { continue };
		let Name = &Rest[..Dot];
		if !Name.iter().all(|b| b.is_ascii_alphanumeric() || b"-_. ".contains(b)) {
			bail!(crate::tr::tr("Depo ayarlarındaki bir süzgeç güvenle kapatılamıyor: {name}").replace("{name}", &String::from_utf8_lossy(Name)));
		}
		Names.insert(String::from_utf8_lossy(Name).into_owned());
	}
	let mut Args = Vec::new();
	for Name in Names {
		for Setting in ["clean=", "smudge=", "process=", "required=false"] {
			Args.extend(["-c".to_string(), format!("filter.{Name}.{Setting}")]);
		}
	}
	Ok(RepoOverrides { args: Args, partial: Partial })

}

fn repo_overrides(Root: &Path) -> Result<RepoOverrides> {

	let List = |Args: &[&str]| output(git_base(Root).args(["config", "--list", "-z", "--name-only"]).args(Args)).map_err(spawn_err);
	let Out = List(&["--show-scope"])?;
	if Out.status.success() {
		return overrides_from(whole(&Out.stdout, true)?, true);
	}
	let Out = List(&[])?;
	if !Out.status.success() {
		bail!(crate::tr::tr("git config başarısız: {error}").replace("{error}", String::from_utf8_lossy(&Out.stderr).trim()));
	}
	overrides_from(whole(&Out.stdout, false)?, false)

}

fn whole(Listing: &[u8], Scoped: bool) -> Result<&[u8]> {

	let Ours: &[u8] = if Scoped { b"command\0core.untrackedcache\0" } else { b"core.untrackedcache\0" };
	if !Listing.windows(Ours.len()).any(|W| W == Ours) {
		bail!(crate::tr::tr("git config çıktısı eksik"));
	}
	Ok(Listing)

}

fn git_base(Root: &Path) -> Command {

	let mut c = git_program::command();
	c.args(["-c", "core.fsmonitor=false", "-c", "core.untrackedCache=false", "--no-optional-locks"])
		.args(["-c", "status.submoduleSummary=false", "-c", "submodule.recurse=false", "-c", "diff.ignoreSubmodules=all"])
		.current_dir(Root)
		.env("GIT_OPTIONAL_LOCKS", "0")
		.env("GIT_TERMINAL_PROMPT", "0")
		.env_remove("GIT_CONFIG")
		.stdin(Stdio::null())
		.creation_flags(0x0800_0000u32);
	c

}

fn output(c: &mut Command) -> std::io::Result<Output> {

	git_program::check(c)?;
	c.output()

}

fn spawn(c: &mut Command) -> std::io::Result<Child> {

	git_program::check(c)?;
	c.spawn()

}

fn git_read(Root: &Path) -> Command {

	let mut c = git_base(Root);
	c.args(["-c", "log.showSignature=false", "-c", "protocol.allow=never"]);
	for P in ["file", "ssh", "git", "http", "https", "ext", "fd"] {
		c.args(["-c", &format!("protocol.{P}.allow=never")]);
	}
	c.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none");
	c

}

fn git_cmd(Root: &Path) -> Result<Command> {

	let O = repo_overrides(Root)?;
	let mut c = git_base(Root);
	c.args(O.args);
	Ok(c)

}

const STATUS: [&str; 7] =
	["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal", "--ignored=matching", "--ignore-submodules=dirty"];

pub fn status(RepoRoot: &Path) -> Result<GitStatus> {

	if in_sandboxie_sandbox(RepoRoot) {
		bail!("git status is skipped inside a Sandboxie sandbox folder (issue 4241)");
	}
	let O = repo_overrides(RepoRoot)?;
	let mut c = git_read(RepoRoot);
	c.args(O.args).args(STATUS);
	if O.partial {
		c.arg("--find-renames=1.0");
	}
	let Out = output(&mut c).map_err(spawn_err)?;
	if !Out.status.success() {
		bail!(crate::tr::tr("git status başarısız: {error}").replace("{error}", String::from_utf8_lossy(&Out.stderr).trim()));
	}
	Ok(parse_porcelain_v2(RepoRoot, &Out.stdout))

}

fn map_xy(Kind: char, X: char, Y: char) -> FileState {
	if Kind == '2' {
		FileState::Renamed
	} else if X == 'D' || Y == 'D' {
		FileState::Deleted
	} else if X == 'A' || Y == 'A' {
		FileState::Added
	} else {
		FileState::Modified
	}
}

pub fn parse_porcelain_v2(Root: &Path, Raw: &[u8]) -> GitStatus {

	let Text = String::from_utf8_lossy(Raw);
	let mut St = GitStatus { root: Root.to_path_buf(), ..Default::default() };
	let mut Oid = String::new();
	let mut Recs = Text.split('\0');
	while let Some(Rec) = Recs.next() {
		if Rec.is_empty() {
			continue;
		}
		if let Some(H) = Rec.strip_prefix("# ") {
			if let Some(V) = H.strip_prefix("branch.oid ") {
				Oid = V.to_string();
			} else if let Some(V) = H.strip_prefix("branch.head ") {
				St.branch = V.to_string();
			} else if let Some(V) = H.strip_prefix("branch.ab ") {
				for Tok in V.split_whitespace() {
					if let Some(n) = Tok.strip_prefix('+') {
						St.ahead = n.parse().unwrap_or(0);
					} else if let Some(n) = Tok.strip_prefix('-') {
						St.behind = n.parse().unwrap_or(0);
					}
				}
			}
			continue;
		}
		let mut Chars = Rec.chars();
		let Kind = Chars.next().unwrap_or(' ');
		let (state, path) = match Kind {
			'1' => {
				let f: Vec<&str> = Rec.splitn(9, ' ').collect();
				if f.len() < 9 {
					continue;
				}
				let mut Xy = f[1].chars();
				(map_xy('1', Xy.next().unwrap_or('.'), Xy.next().unwrap_or('.')), f[8])
			}
			'2' => {
				let f: Vec<&str> = Rec.splitn(10, ' ').collect();
				let _orig = Recs.next();
				if f.len() < 10 {
					continue;
				}
				(FileState::Renamed, f[9])
			}
			'u' => {
				let f: Vec<&str> = Rec.splitn(11, ' ').collect();
				if f.len() < 11 {
					continue;
				}
				(FileState::Conflicted, f[10])
			}
			'?' => match Rec.get(2..) {
				Some(P) => (FileState::Untracked, P),
				None => continue,
			},
			'!' => match Rec.get(2..) {
				Some(P) => (FileState::Ignored, P),
				None => continue,
			},
			_ => continue,
		};
		let P = path.trim_end_matches('/');
		if !P.is_empty() {
			St.files.insert(PathBuf::from(P), state);
		}
	}
	if St.branch == "(detached)" {
		let Short: String = Oid.chars().take(7).collect();
		St.branch = if Short.is_empty() { "HEAD".into() } else { format!("HEAD ({Short})") };
	}
	St.reindex();
	St

}

fn rel_to(Root: &Path, path: &Path) -> Option<PathBuf> {

	let mut Rc = Root.components();
	let mut Pc = path.components();
	loop {
		match (Rc.next(), Pc.next()) {
			(None, Rest) => {
				let mut Out = PathBuf::new();
				if let Some(c) = Rest {
					Out.push(c.as_os_str());
				}
				Out.extend(Pc.map(|c| c.as_os_str()));
				return Some(Out);
			}
			(Some(a), Some(b)) if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) => {}
			_ => return None,
		}
	}

}

pub fn state_for_child(Status: &GitStatus, Dir: &Path, Name: &str) -> Option<FileState> {

	let child = rel_to(&Status.root, Dir)?.join(Name);
	if let Some(&S) = Status.files.get(&child) {
		return Some(S);
	}
	for a in child.ancestors().skip(1) {
		if a.as_os_str().is_empty() {
			break;
		}
		if let Some(&S @ (FileState::Untracked | FileState::Ignored)) = Status.files.get(a) {
			return Some(S);
		}
	}
	Status.dirs.get(&child).copied()

}

pub fn states_in(Status: &GitStatus, Dir: &Path) -> Vec<FileState> {

	let Some(Rel) = rel_to(&Status.root, Dir) else { return Vec::new() };
	let mut Out: Vec<FileState> = Vec::new();
	let mut Add = |S: FileState| {
		if !Out.contains(&S) {
			Out.push(S);
		}
	};
	for a in Rel.ancestors().take_while(|a| !a.as_os_str().is_empty()) {
		if let Some(&S @ (FileState::Untracked | FileState::Ignored)) = Status.files.get(a) {
			Add(S);
		}
	}
	for (P, S) in Status.files.iter().chain(Status.dirs.iter()) {
		if P.parent() == Some(Rel.as_path()) {
			Add(*S);
		}
	}
	Out

}

#[cfg(test)]
mod states_in_tests {
	use std::path::{Path, PathBuf};

	use super::{FileState, GitStatus, state_for_child, states_in};

	fn status() -> GitStatus {

		let mut St = GitStatus { root: PathBuf::from(r"C:\repo"), ..Default::default() };
		for (P, S) in [
			(r"src\a.rs", FileState::Modified),
			(r"src\deep\b.rs", FileState::Added),
			("notes", FileState::Untracked),
			("top.txt", FileState::Deleted),
			(r"docs\x.md", FileState::Modified),
		] {
			St.files.insert(PathBuf::from(P), S);
		}
		St.reindex();
		St

	}

	#[test]
	fn the_states_a_folders_children_show() {

		let St = status();
		let mut Root = states_in(&St, Path::new(r"C:\repo"));
		Root.sort_by_key(|S| format!("{S:?}"));
		assert_eq!(Root, [FileState::Deleted, FileState::Modified, FileState::Untracked]);
		let Src = states_in(&St, Path::new(r"C:\repo\src"));
		assert!(Src.contains(&FileState::Modified), "a.rs, and the folder deep by what is in it");
		assert_eq!(Src.len(), Src.iter().collect::<std::collections::HashSet<_>>().len(), "each state once");
		for Name in ["a.rs", "deep", "clean.rs"] {
			if let Some(S) = state_for_child(&St, Path::new(r"C:\repo\src"), Name) {
				assert!(Src.contains(&S), "{Name}: what a row shows is among the states measured");
			}
		}

	}

	#[test]
	fn inside_an_untracked_folder_every_child_is_untracked_and_a_clean_folder_has_none() {

		let St = status();
		assert_eq!(states_in(&St, Path::new(r"C:\repo\notes")), [FileState::Untracked]);
		assert_eq!(states_in(&St, Path::new(r"C:\repo\notes\sub")), [FileState::Untracked]);
		assert_eq!(state_for_child(&St, Path::new(r"C:\repo\notes\sub"), "f.txt"), Some(FileState::Untracked));
		assert!(states_in(&St, Path::new(r"C:\repo\src\deep\none")).is_empty());
		assert!(states_in(&St, Path::new(r"D:\elsewhere")).is_empty(), "not in the repository");

	}
}

fn spawn_err(e: std::io::Error) -> anyhow::Error {
	if e.kind() == std::io::ErrorKind::NotFound && git_program::is_chosen() {
		anyhow::anyhow!(crate::tr::tr("Ayarlarda seçilen Git programı bulunamadı"))
	} else if e.kind() == std::io::ErrorKind::NotFound {
		anyhow::anyhow!(crate::tr::tr("Git bulunamadı (kurulu değil ya da PATH'te yok)"))
	} else {
		anyhow::Error::new(e).context(crate::tr::tr("git çalıştırılamadı"))
	}
}

fn run_git(Root: &Path, Args: &[&str]) -> Result<Output> {

	let Reads = Args.first().is_some_and(|a| ["config", "for-each-ref", "remote", "show-ref", "symbolic-ref"].contains(a));
	let mut c = if Reads { git_read(Root) } else { git_cmd(Root)? };
	output(c.args(Args)).map_err(spawn_err)

}

fn git_text(Root: &Path, Args: &[&str], What: &str) -> Result<String> {
	text_of(run_git(Root, Args)?, What)
}

fn text_of(Out: Output, What: &str) -> Result<String> {

	if !Out.status.success() {
		let Failure = String::from_utf8_lossy(&Out.stderr);
		let Failure = if Failure.trim().is_empty() { String::from_utf8_lossy(&Out.stdout) } else { Failure };
		bail!("{What}: {}", Failure.trim());
	}
	Ok(String::from_utf8_lossy(&Out.stdout).into_owned())

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
	pub name: String,
	pub is_remote: bool,
	pub is_head: bool,
	pub upstream: Option<String>,
	pub ahead: u32,
	pub behind: u32,
}

pub fn branches(Root: &Path) -> Result<Vec<Branch>> {

	let Text = git_text(
		Root,
		&[
			"for-each-ref",
			"--format=%(HEAD)%00%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)",
			"refs/heads",
			"refs/remotes",
		],
		crate::tr::tr("Dallar listelenemedi"),
	)?;
	let mut Local = Vec::new();
	let mut Remote = Vec::new();
	for Line in Text.lines() {
		let f: Vec<&str> = Line.split('\0').collect();
		if f.len() < 4 {
			continue;
		}
		let (IsHead, Refname, Upstream, Track) = (f[0].trim() == "*", f[1], f[2], f[3]);
		if let Some(n) = Refname.strip_prefix("refs/heads/") {
			let (mut Ahead, mut Behind) = (0, 0);
			for Part in Track.split(',') {
				let Part = Part.trim();
				if let Some(V) = Part.strip_prefix("ahead ") {
					Ahead = V.trim().parse().unwrap_or(0);
				} else if let Some(V) = Part.strip_prefix("behind ") {
					Behind = V.trim().parse().unwrap_or(0);
				}
			}
			Local.push(Branch {
				name: n.to_string(),
				is_remote: false,
				is_head: IsHead,
				upstream: (!Upstream.is_empty()).then(|| Upstream.to_string()),
				ahead: Ahead,
				behind: Behind,
			});
		} else if let Some(n) = Refname.strip_prefix("refs/remotes/") {
			if n.ends_with("/HEAD") || !n.contains('/') {
				continue;
			}
			Remote.push(Branch { name: n.to_string(), is_remote: true, is_head: false, upstream: None, ahead: 0, behind: 0 });
		}
	}
	Local.sort_by(|a, b| b.is_head.cmp(&a.is_head).then_with(|| a.name.cmp(&b.name)));
	Remote.sort_by(|a, b| a.name.cmp(&b.name));
	Local.extend(Remote);
	Ok(Local)

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckoutMode {
	Normal,
	Stash,
	Discard,
}

enum Target {
	Local(String),
	Track(String),
}

fn ref_exists(Root: &Path, FullRef: &str) -> bool {
	run_git(Root, &["show-ref", "--verify", "--quiet", FullRef]).map(|O| O.status.success()).unwrap_or(false)
}

fn resolve_target(Root: &Path, Branch: &str) -> Result<Target> {

	if Branch.starts_with('-') || Branch.is_empty() {
		bail!(crate::tr::tr("Geçersiz dal adı: {name}").replace("{name}", Branch));
	}
	if ref_exists(Root, &format!("refs/heads/{Branch}")) {
		return Ok(Target::Local(Branch.to_string()));
	}
	if ref_exists(Root, &format!("refs/remotes/{Branch}")) {
		let Local = Branch.split_once('/').map(|(_, n)| n).unwrap_or(Branch);
		if ref_exists(Root, &format!("refs/heads/{Local}")) {
			return Ok(Target::Local(Local.to_string()));
		}
		return Ok(Target::Track(Branch.to_string()));
	}
	bail!(crate::tr::tr("Dal bulunamadı: {branch}").replace("{branch}", Branch))

}

fn switch_to(Root: &Path, Target: &Target, Force: bool) -> Result<()> {

	let mut Args: Vec<&str> = vec!["switch"];
	if Force {
		Args.push("--force");
	}
	match Target {
		Target::Local(n) => Args.push(n),
		Target::Track(R) => {
			Args.push("--track");
			Args.push(R);
		}
	}
	let Out = run_git(Root, &Args)?;
	if Out.status.success() {
		return Ok(());
	}
	let Failure = String::from_utf8_lossy(&Out.stderr);
	let Failure = Failure.trim();
	if Failure.contains("overwritten") || Failure.contains("would be lost") {
		bail!("{}\n{Failure}", crate::tr::tr("Dal değiştirilemedi: yerel değişiklikler çakışıyor. Değişiklikleri saklayın ya da atın."));
	}
	bail!(crate::tr::tr("Dal değiştirilemedi: {error}").replace("{error}", Failure))

}

pub fn checkout(Root: &Path, Branch: &str, Mode: CheckoutMode) -> Result<()> {

	let Target = resolve_target(Root, Branch)?;
	match Mode {
		CheckoutMode::Normal => switch_to(Root, &Target, false),
		CheckoutMode::Discard => switch_to(Root, &Target, true),
		CheckoutMode::Stash => {
			let Dirty = !git_text(Root, &["status", "--porcelain"], crate::tr::tr("git status başarısız"))?.trim().is_empty();
			if Dirty {
				git_text(
					Root,
					&["stash", "push", "--include-untracked", "-m", "foldwick checkout"],
					crate::tr::tr("Değişiklikler stash'e alınamadı"),
				)?;
			}
			if let Err(e) = switch_to(Root, &Target, false) {
				if Dirty {
					let _ = run_git(Root, &["stash", "pop"]);
				}
				return Err(e);
			}
			if Dirty {
				git_text(
					Root,
					&["stash", "pop"],
					crate::tr::tr("Dal değiştirildi ama saklanan değişiklikler geri uygulanamadı (git stash listesinde duruyor)"),
				)?;
			}
			Ok(())
		}
	}

}

pub fn is_valid_branch_name(Name: &str) -> bool {

	if Name.is_empty() || Name == "@" || Name.starts_with('-') || Name.starts_with('/') {
		return false;
	}
	if Name.ends_with('/') || Name.ends_with(".lock") || Name.ends_with('.') {
		return false;
	}
	if Name.contains("..") || Name.contains("@{") || Name.contains("//") {
		return false;
	}
	if Name.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c)) {
		return false;
	}
	Name.split('/').all(|c| !c.starts_with('.') && !c.ends_with(".lock"))

}

pub fn create_branch(Root: &Path, Name: &str, From: Option<&str>, Checkout: bool) -> Result<()> {

	if !is_valid_branch_name(Name) {
		bail!(crate::tr::tr("Geçersiz dal adı: {name}").replace("{name}", Name));
	}
	if let Some(f) = From
		&& (f.is_empty() || f.starts_with('-'))
	{
		bail!(crate::tr::tr("Geçersiz başlangıç noktası: {name}").replace("{name}", f));
	}
	let mut Args: Vec<&str> = if Checkout { vec!["switch", "-c", Name] } else { vec!["branch", Name] };
	if let Some(f) = From {
		Args.push(f);
	}
	git_text(Root, &Args, crate::tr::tr("Dal oluşturulamadı")).map(|_| ())

}

pub fn delete_branch(Root: &Path, Name: &str, Force: bool) -> Result<()> {

	if Name.is_empty() || Name.starts_with('-') {
		bail!(crate::tr::tr("Geçersiz dal adı: {name}").replace("{name}", Name));
	}
	let Flag = if Force { "-D" } else { "-d" };
	git_text(Root, &["branch", Flag, Name], crate::tr::tr("Dal silinemedi")).map(|_| ())

}

fn flush_line(Cur: &mut Vec<u8>, Kept: &mut Vec<String>, Cb: &mut dyn FnMut(&str)) {

	if Cur.is_empty() {
		return;
	}
	let Line = String::from_utf8_lossy(Cur).trim().to_string();
	Cur.clear();
	if Line.is_empty() {
		return;
	}
	Cb(&Line);
	if !is_progress_line(&Line) {
		Kept.push(Line);
	}

}

fn is_progress_line(Line: &str) -> bool {

	let L = Line.strip_prefix("remote: ").unwrap_or(Line);
	L.contains('%')
		&& ["Receiving objects", "Resolving deltas", "Counting objects", "Compressing objects", "Writing objects", "Enumerating objects", "Updating files"]
			.iter()
			.any(|P| L.starts_with(P))

}

fn run_streaming(mut Cmd: Command, What: &str, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

	use std::io::Read;
	Cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
	let mut child = spawn(&mut Cmd).map_err(spawn_err)?;
	let mut Stdout = child.stdout.take().expect("stdout piped");
	let OutThread = std::thread::spawn(move || {
		let mut V = Vec::new();
		let _ = Stdout.read_to_end(&mut V);
		V
	});
	let mut Stderr = child.stderr.take().expect("stderr piped");
	let mut Kept: Vec<String> = Vec::new();
	let mut Cur: Vec<u8> = Vec::new();
	let mut Buf = [0u8; 4096];
	loop {
		match Stderr.read(&mut Buf) {
			Ok(0) => break,
			Ok(n) => {
				for &b in &Buf[..n] {
					if b == b'\r' || b == b'\n' {
						flush_line(&mut Cur, &mut Kept, OnProgress);
					} else {
						Cur.push(b);
					}
				}
			}
			Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
			Err(_) => break,
		}
	}
	flush_line(&mut Cur, &mut Kept, OnProgress);
	let Status = child.wait().map_err(spawn_err)?;
	let OutBytes = OutThread.join().unwrap_or_default();
	if Status.success() {
		return Ok(());
	}
	let Tail = |Lines: Vec<String>| -> String {
		let Skip = Lines.len().saturating_sub(6);
		Lines[Skip..].join("\n")
	};
	let mut Msg = Tail(Kept);
	if Msg.is_empty() {
		let StdoutLines: Vec<String> =
			String::from_utf8_lossy(&OutBytes).lines().map(str::trim).filter(|L| !L.is_empty()).map(String::from).collect();
		Msg = Tail(StdoutLines);
	}
	if Msg.is_empty() {
		Msg = crate::tr::tr("çıkış kodu {code}").replace("{code}", &Status.code().unwrap_or(-1).to_string());
	}
	bail!(crate::tr::tr("{what} başarısız: {msg}").replace("{what}", What).replace("{msg}", &Msg))

}

fn remotes(Root: &Path) -> Result<Vec<String>> {

	const FAILED: &str = "Uzak depolar okunamadı";
	if git_program::may_use_shell() {
		let Keys = git_text(Root, &["config", "-z", "--name-only", "--list"], crate::tr::tr(FAILED))?;
		return Ok(remotes_in_config(&Keys));
	}
	let T = git_text(Root, &["remote"], crate::tr::tr(FAILED))?;
	Ok(T.lines().map(str::trim).filter(|L| !L.is_empty()).map(String::from).collect())

}

fn remotes_in_config(Keys: &str) -> Vec<String> {

	let Names = Keys.split('\0').filter_map(|K| K.strip_prefix("remote.")?.strip_suffix(".url")).filter(|n| !n.is_empty());
	let Names: std::collections::BTreeSet<String> = Names.map(String::from).collect();
	Names.into_iter().collect()

}

fn require_remote(Root: &Path) -> Result<Vec<String>> {

	let R = remotes(Root)?;
	if R.is_empty() {
		bail!(crate::tr::tr("Uzak depo tanımlı değil"));
	}
	Ok(R)

}

fn current_branch(Root: &Path) -> Option<String> {

	let Out = run_git(Root, &["symbolic-ref", "--short", "-q", "HEAD"]).ok()?;
	let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
	(Out.status.success() && !S.is_empty()).then_some(S)

}

fn upstream_of(Root: &Path, Branch: &str) -> Option<String> {

	let Out = run_git(Root, &["for-each-ref", "--format=%(upstream:short)", &format!("refs/heads/{Branch}")]).ok()?;
	let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
	(!S.is_empty()).then_some(S)

}

pub fn fetch(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

	require_remote(Root)?;
	let mut c = git_cmd(Root)?;
	c.args(["fetch", "--all", "--prune", "--progress"]);
	run_streaming(c, "git fetch", OnProgress)

}

pub fn pull(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

	require_remote(Root)?;
	let Some(Branch) = current_branch(Root) else {
		bail!(crate::tr::tr("Ayrık HEAD durumunda çekme yapılamaz"));
	};
	if upstream_of(Root, &Branch).is_none() {
		bail!(crate::tr::tr("'{branch}' dalının izlediği bir uzak dal yok").replace("{branch}", &Branch));
	}
	let mut c = git_cmd(Root)?;
	let HasRebaseCfg = run_git(Root, &["config", "--get", "pull.rebase"]).map(|O| O.status.success()).unwrap_or(false);
	if !HasRebaseCfg {
		c.args(["-c", "pull.rebase=false"]);
	}
	c.args(["pull", "--no-edit", "--progress"]);
	run_streaming(c, "git pull", OnProgress)

}

pub fn push(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

	let Remotes = require_remote(Root)?;
	let Some(Branch) = current_branch(Root) else {
		bail!(crate::tr::tr("Ayrık HEAD durumunda gönderilemez"));
	};
	let mut c = git_cmd(Root)?;
	c.args(["push", "--progress"]);
	if upstream_of(Root, &Branch).is_none() {
		let Remote = Remotes.iter().find(|R| *R == "origin").unwrap_or(&Remotes[0]);
		c.args(["-u", "--", Remote, &Branch]);
	}
	run_streaming(c, "git push", OnProgress)

}

pub fn sync(Root: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<()> {

	require_remote(Root)?;
	if let Some(b) = current_branch(Root)
		&& upstream_of(Root, &b).is_some()
	{
		pull(Root, OnProgress)?;
	}
	push(Root, OnProgress)

}

pub fn remote_url(Root: &Path) -> Option<String> {

	let R = remotes(Root).ok()?;
	let Name = R.iter().find(|n| *n == "origin").or_else(|| R.first())?;
	let Out = if git_program::may_use_shell() {
		run_git(Root, &["config", "--get", &format!("remote.{Name}.url")])
	} else {
		run_git(Root, &["remote", "get-url", "--", Name])
	};
	let Out = Out.ok()?;
	let S = String::from_utf8_lossy(&Out.stdout).trim().to_string();
	(Out.status.success() && !S.is_empty()).then_some(S)

}

pub fn connect_remote(Root: &Path, Url: &str) -> Result<()> {

	let Url = Url.trim();
	if Url.is_empty() {
		bail!(crate::tr::tr("Depo adresi boş"));
	}
	if Url.starts_with('-') {
		bail!(crate::tr::tr("Depo adresi geçersiz"));
	}
	let Verb = if remotes(Root)?.iter().any(|R| R == "origin") { "set-url" } else { "add" };
	git_text(Root, &["remote", Verb, "--", "origin", Url], crate::tr::tr("Uzak depo bağlanamadı")).map(|_| ())

}

pub fn has_changes(Root: &Path) -> bool {
	git_text(Root, &["status", "--porcelain"], "").is_ok_and(|T| !T.trim().is_empty())
}

pub fn commit_all(Root: &Path, Message: &str) -> Result<()> {

	let Message = Message.trim();
	if Message.is_empty() {
		bail!(crate::tr::tr("Kayıt açıklaması boş"));
	}
	if !has_changes(Root) {
		bail!(crate::tr::tr("Kaydedilecek değişiklik yok"));
	}
	git_text(Root, &["add", "-A"], crate::tr::tr("Değişiklikler eklenemedi"))?;
	const FAILED: &str = "Kaydedilemedi";
	if !git_program::is_chosen() {
		return git_text(Root, &["commit", "-q", "-m", Message], crate::tr::tr(FAILED)).map(|_| ());
	}
	let mut c = git_cmd(Root)?;
	c.args(["commit", "-q", "-F", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
	let mut child = spawn(&mut c).map_err(spawn_err)?;
	let mut Stdin = child.stdin.take().expect("stdin piped");
	let Text = Message.to_string();
	std::thread::spawn(move || {
		let _ = std::io::Write::write_all(&mut Stdin, Text.as_bytes());
	});
	text_of(child.wait_with_output().map_err(spawn_err)?, crate::tr::tr(FAILED)).map(|_| ())

}

pub fn init(Dir: &Path) -> Result<()> {

	std::fs::create_dir_all(Dir).map_err(|e| anyhow::Error::new(e).context(crate::tr::tr("Klasör oluşturulamadı")))?;
	git_text(Dir, &["init", "-q"], crate::tr::tr("Depo başlatılamadı")).map(|_| ())

}

pub fn clone(Url: &str, DestParent: &Path, OnProgress: &mut dyn FnMut(&str)) -> Result<PathBuf> {

	let Url = Url.trim();
	if Url.is_empty() {
		bail!(crate::tr::tr("Depo adresi boş"));
	}
	let Last = Url.trim_end_matches(['/', '\\']).rsplit(['/', '\\', ':']).next().unwrap_or("");
	let Name = Last.strip_suffix(".git").unwrap_or(Last);
	let Name = if matches!(Name, "" | "." | "..") { "repo" } else { Name };
	std::fs::create_dir_all(DestParent).map_err(|e| anyhow::Error::new(e).context(crate::tr::tr("Hedef klasör oluşturulamadı")))?;
	let mut c = git_cmd(DestParent)?;
	let Dest = if git_program::may_use_shell() { format!("./{Name}") } else { Name.to_string() };
	c.args(["clone", "--progress", "--", Url, &Dest]);
	run_streaming(c, "git clone", OnProgress)?;
	Ok(DestParent.join(Name))

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
	pub sha: String,
	pub message: String,
	pub author: String,
	pub time_ms: i64,
}

pub fn last_commit(Root: &Path, path: Option<&Path>) -> Option<Commit> {

	let mut c = git_read(Root);
	c.args(["log", "-1", "--format=%h%x00%s%x00%an%x00%ct"]);
	if let Some(P) = path {
		c.arg("--").arg(P);
	}
	let Out = output(&mut c).ok()?;
	if !Out.status.success() {
		return None;
	}
	let Text = String::from_utf8_lossy(&Out.stdout);
	let f: Vec<&str> = Text.trim_end_matches(['\r', '\n']).split('\0').collect();
	if f.len() < 4 || f[0].is_empty() {
		return None;
	}
	Some(Commit { sha: f[0].into(), message: f[1].into(), author: f[2].into(), time_ms: f[3].trim().parse::<i64>().ok()?.saturating_mul(1000) })

}

pub fn last_commits_of_children(Root: &Path, Dir: &Path, Names: &[String], MaxCommits: usize) -> HashMap<String, Commit> {

	use std::io::BufRead;
	let mut Out = HashMap::new();
	let Some(Rel) = rel_inside(Root, Dir) else { return Out };
	let Prefix = if Rel.is_empty() { String::new() } else { format!("{Rel}/") };
	let Wanted: HashMap<String, &String> = Names.iter().map(|n| (n.to_lowercase(), n)).collect();
	if Wanted.is_empty() {
		return Out;
	}
	let mut c = git_read(Root);
	c.args(["-c", "core.quotepath=false", "log", "--no-renames", "--name-only", "--format=%x01%h%x1f%s%x1f%an%x1f%ct", "--"])
		.arg(if Rel.is_empty() { ".".to_string() } else { Rel.clone() })
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.creation_flags(0x0800_0000u32 | 0x0000_4000);
	let Ok(mut child) = spawn(&mut c) else { return Out };
	let Some(Stdout) = child.stdout.take() else { return Out };
	let mut Current: Option<Commit> = None;
	let mut Commits = 0usize;
	for Line in std::io::BufReader::new(Stdout).split(b'\n') {
		let Ok(Line) = Line else { break };
		let Line = String::from_utf8_lossy(&Line);
		let Line = Line.trim_end_matches('\r');
		if let Some(H) = Line.strip_prefix('\u{1}') {
			Commits += 1;
			if Commits > MaxCommits {
				break;
			}
			let f: Vec<&str> = H.split('\u{1f}').collect();
			Current = (f.len() >= 4).then(|| Commit {
				sha: f[0].into(),
				message: f[1].into(),
				author: f[2].into(),
				time_ms: f[3].trim().parse::<i64>().unwrap_or(0).saturating_mul(1000),
			});
			continue;
		}
		let (Some(Cm), Some(Rest)) = (&Current, Line.strip_prefix(Prefix.as_str())) else { continue };
		let First = Rest.split('/').next().unwrap_or("");
		if First.is_empty() {
			continue;
		}
		if let Some(Name) = Wanted.get(&First.to_lowercase()) {
			Out.entry((*Name).clone()).or_insert_with(|| Cm.clone());
			if Out.len() == Wanted.len() {
				break;
			}
		}
	}
	let _ = child.kill();
	let _ = child.wait();
	Out

}

fn rel_inside(Root: &Path, Dir: &Path) -> Option<String> {

	let R = Root.to_string_lossy().replace('\\', "/");
	let d = Dir.to_string_lossy().replace('\\', "/");
	let (R, d) = (R.trim_end_matches('/'), d.trim_end_matches('/'));
	if d.len() < R.len() || !d.is_char_boundary(R.len()) || !d[..R.len()].eq_ignore_ascii_case(R) {
		return None;
	}
	let Rest = &d[R.len()..];
	if Rest.is_empty() {
		return Some(String::new());
	}
	Rest.strip_prefix('/').map(str::to_string)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn status_does_not_run_the_repos_programs() {

		let git = |Dir: &Path, Args: &[&str]| Command::new("git").args(Args).current_dir(Dir).creation_flags(0x0800_0000u32).output();
		let Dir = std::env::temp_dir().join(format!("fw-git-evil-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		if git(&Dir, &["init", "-q", "."]).is_err() {
			return;
		}
		let _ = git(&Dir, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "x"]);
		std::fs::write(Dir.join("f.txt"), "a").unwrap();
		let _ = git(&Dir, &["add", "f.txt"]);
		let _ = git(&Dir, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "y"]);
		let (M1, M2) = (Dir.join("marker1"), Dir.join("marker2"));
		let _ = git(&Dir, &["config", "filter.evil.clean", &format!("cmd /c echo x> \"{}\" & more", M1.display())]);
		let _ = git(&Dir, &["config", "core.fsmonitor", &format!("cmd /c echo x> \"{}\"", M2.display())]);
		std::fs::write(Dir.join(".gitattributes"), "* filter=evil").unwrap();
		std::fs::write(Dir.join("f.txt"), "b").unwrap();
		let St = status(&Dir);
		assert!(St.is_ok(), "{St:?}");
		assert!(!M1.exists() && !M2.exists(), "a program from the repository's config ran");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn status_runs_no_filter_however_it_is_written() {

		let git = |Dir: &Path, Args: &[&str]| Command::new("git").args(Args).current_dir(Dir).creation_flags(0x0800_0000u32).output();
		for (Case, How) in ["capitals", "included", "gitfile", "equals"].iter().enumerate() {
			let Dir = std::env::temp_dir().join(format!("fw-git-evil2-{}-{Case}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Dir);
			std::fs::create_dir_all(&Dir).unwrap();
			if git(&Dir, &["init", "-q", "."]).is_err() {
				return;
			}
			let _ = git(&Dir, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "x"]);
			std::fs::write(Dir.join("f.txt"), "a").unwrap();
			let _ = git(&Dir, &["add", "f.txt"]);
			let _ = git(&Dir, &["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "y"]);
			let Marker = Dir.join("marker");
			let Run = format!("cmd /c echo x> \"{}\" & more", Marker.display()).replace('\\', "/");
			let Gitdir = Dir.join(".git");
			let Name = if *How == "equals" { "a=b" } else { "evil" };
			let Section = format!("[{} \"{Name}\"]\n\tclean = {Run}\n", if *How == "capitals" { "FILTER" } else { "filter" });
			match *How {
				"included" => {
					std::fs::write(Dir.join("more.cfg"), &Section).unwrap();
					let mut Cfg = std::fs::read_to_string(Gitdir.join("config")).unwrap();
					Cfg.push_str(&format!("[include]\n\tpath = {}\n", Dir.join("more.cfg").display().to_string().replace('\\', "/")));
					std::fs::write(Gitdir.join("config"), Cfg).unwrap();
				}
				"gitfile" => {
					let Real = Dir.join("real-git");
					std::fs::rename(&Gitdir, &Real).unwrap();
					std::fs::write(&Gitdir, format!("gitdir: {}\n", Real.display().to_string().replace('\\', "/"))).unwrap();
					let mut Cfg = std::fs::read_to_string(Real.join("config")).unwrap();
					Cfg.push_str(&Section);
					std::fs::write(Real.join("config"), Cfg).unwrap();
				}
				_ => {
					let mut Cfg = std::fs::read_to_string(Gitdir.join("config")).unwrap();
					Cfg.push_str(&Section);
					std::fs::write(Gitdir.join("config"), Cfg).unwrap();
				}
			}
			std::fs::write(Dir.join(".gitattributes"), format!("* filter={Name}")).unwrap();
			std::fs::write(Dir.join("f.txt"), "b").unwrap();
			let _ = status(&Dir);
			let _ = last_commit(&Dir, None);
			assert!(!Marker.exists(), "{How}: a filter from the repository's config ran");
			let _ = std::fs::remove_dir_all(&Dir);
		}

	}

	struct Evil {
		tmp: PathBuf,
		repo: PathBuf,
	}

	impl Drop for Evil {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.tmp);
		}
	}

	impl Evil {
		fn new(Tag: &str) -> Option<Evil> {

			let Tmp = std::env::temp_dir().join(format!("fw-git-evil-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Tmp);
			let Repo = Tmp.join("repo");
			std::fs::create_dir_all(&Repo).unwrap();
			let e = Evil { tmp: Tmp, repo: Repo };
			if !git(&e.tmp, &["--version"]) {
				return None;
			}
			Self::fill(&e.repo);
			Some(e)

		}

		fn fill(Repo: &Path) {

			assert!(git(Repo, &["init", "-q"]));
			std::fs::write(Repo.join("f.txt"), "a\n").unwrap();
			assert!(git(Repo, &["add", "f.txt"]));
			assert!(git(Repo, &["commit", "-q", "-m", "x"]));
			std::fs::write(Repo.join("f.txt"), "b\n").unwrap();

		}

		fn marker(&self) -> PathBuf {
			self.tmp.join("ran")
		}

		fn program(&self) -> String {
			format!("echo x > '{}'; :", self.marker().display().to_string().replace('\\', "/"))
		}

		fn clean(&self) -> String {
			format!("clean = \"{}\"\n", self.program())
		}

		fn append(&self, File: &str, Text: &str) {

			let path = self.repo.join(File);
			let Old = std::fs::read_to_string(&path).unwrap_or_default();
			std::fs::write(path, Old + Text).unwrap();

		}

		fn ran(&self) -> bool {
			std::fs::remove_file(self.marker()).is_ok()
		}

		#[track_caller]
		fn check(&self, Dir: &Path) -> Result<GitStatus> {

			let _ = self.ran();
			git(Dir, &["--no-optional-locks", "status", "--porcelain=v2"]);
			assert!(self.ran(), "plain git does not run the program: the test is wrong");
			let St = status(Dir);
			assert!(!self.ran(), "a program from the repository's config ran");
			St

		}

		#[track_caller]
		fn check_filter(Tag: &str, Section: &str, Attr: &str) -> Option<Result<GitStatus>> {

			let e = Evil::new(Tag)?;
			e.append(".git/config", &format!("{Section} {}", e.clean()));
			e.append(".gitattributes", &format!("* filter={Attr}\n"));
			Some(e.check(&e.repo))

		}
	}

	#[test]
	fn status_runs_no_filter_however_its_section_is_spelled() {
		for (I, (Section, Attr)) in [
			("[filter \"ev\"]\n", "ev"),
			("[filter \"ev\"]", "ev"),
			("[Filter \"ev\"]\n", "ev"),
			("[FILTER   \"ev\"] # c\n", "ev"),
			("[filter.EV]\n", "ev"),
			("[core] x = 1\n[filter \"ev\"]\n", "ev"),
			("[filter \"e\\v\"]\n", "ev"),
			("[filter \"a.b-c_d\"]\n", "a.b-c_d"),
			("[filter \"\"]\n", ""),
		]
		.into_iter()
		.enumerate()
		{
			let Some(St) = Evil::check_filter(&format!("spelling{I}"), Section, Attr) else { return };
			let St = St.unwrap_or_else(|e| panic!("{Section}: {e:#}"));
			assert_eq!(St.files.get(Path::new("f.txt")), Some(&FileState::Modified), "{Section}");
		}
	}

	#[test]
	fn status_refuses_a_filter_whose_name_cannot_be_overridden() {
		for (I, (Section, Attr)) in [
			("[filter \"a=b\"]\n", "a=b"),
			("[filter \"a\\\"b\"]\n", "a\"b"),
			("[filter \"a\\\\b\"]\n", "a\\b"),
			("[filter \"a$b\"]\n", "a$b"),
			("[filter \"süzgeç\"]\n", "süzgeç"),
		]
		.into_iter()
		.enumerate()
		{
			let Some(St) = Evil::check_filter(&format!("name{I}"), Section, Attr) else { return };
			assert!(St.is_err(), "{Section}");
		}
	}

	#[test]
	fn status_runs_no_smudge_or_process_filter() {

		let Some(e) = Evil::new("process") else { return };
		e.append(".git/config", &format!("[Filter \"ev\"]\nrequired = true\nprocess = \"{}\"\n", e.program()));
		e.append(".gitattributes", "* filter=ev\n");
		assert!(e.check(&e.repo).is_ok());

	}

	#[test]
	fn status_runs_no_filter_of_an_included_file() {
		for (I, (Include, More)) in [
			("[include]", ""),
			("[includeIf \"gitdir:**\"]", ""),
			("[includeIf \"hasconfig:remote.*.url:https://e/**\"]", "[remote \"o\"]\nurl = https://e/x\n"),
		]
		.into_iter()
		.enumerate()
		{
			let Some(e) = Evil::new(&format!("include{I}")) else { return };
			e.append(".git/extra", &format!("[filter \"ev\"]\n{}", e.clean()));
			e.append(".git/config", &format!("{Include}\npath = extra\n{More}"));
			e.append(".gitattributes", "* filter=ev\n");
			assert!(e.check(&e.repo).is_ok(), "{Include}");
		}
	}

	#[test]
	fn status_runs_no_filter_of_a_worktrees_config() {

		let Some(e) = Evil::new("linked") else { return };
		let Linked = e.tmp.join("linked");
		assert!(git(&e.repo, &["worktree", "add", "-q", "../linked", "HEAD"]));
		e.append(".git/config", &format!("[filter \"ev\"]\n{}", e.clean()));
		std::fs::write(Linked.join(".gitattributes"), "* filter=ev\n").unwrap();
		std::fs::write(Linked.join("f.txt"), "b\n").unwrap();
		assert!(Linked.join(".git").is_file());
		assert!(e.check(&Linked).is_ok());

		let Some(e) = Evil::new("wtconfig") else { return };
		e.append(".git/config", "[extensions]\nworktreeConfig = true\n");
		e.append(".git/config.worktree", &format!("[filter \"ev\"]\n{}", e.clean()));
		e.append(".gitattributes", "* filter=ev\n");
		assert!(e.check(&e.repo).is_ok());

	}

	#[test]
	fn status_runs_no_filter_of_a_submodule() {

		let Some(e) = Evil::new("submodule") else { return };
		let Sub = e.repo.join("sub");
		std::fs::create_dir_all(&Sub).unwrap();
		Evil::fill(&Sub);
		e.append(".gitmodules", "[submodule \"sub\"]\npath = sub\nurl = ./sub\nignore = none\n");
		assert!(git(&e.repo, &["add", "sub", ".gitmodules"]));
		assert!(git(&e.repo, &["commit", "-q", "-m", "sub"]));
		e.append("sub/.git/config", &format!("[filter \"ev\"]\n{}", e.clean()));
		e.append(".git/config", "[diff]\nignoreSubmodules = none\n");
		e.append("sub/.gitattributes", "* filter=ev\n");
		let St = e.check(&e.repo).unwrap();
		assert_eq!(St.files.get(Path::new("sub")), None);
		assert!(e.check(&Sub).is_ok());
		assert!(git(&Sub, &["-c", "filter.ev.clean=", "commit", "-q", "-a", "-m", "y"]));
		let _ = e.ran();
		assert_eq!(status(&e.repo).unwrap().files.get(Path::new("sub")), Some(&FileState::Modified));
		assert!(!e.ran());

	}

	#[test]
	fn reading_runs_no_diff_program() {

		let Some(e) = Evil::new("diff") else { return };
		e.append(
			".git/config",
			&format!("[diff]\nexternal = \"{0}\"\n[diff \"ev\"]\ntextconv = \"{0}\"\ncommand = \"{0}\"\n[status]\nsubmoduleSummary = true\n", e.program()),
		);
		e.append(".gitattributes", "* diff=ev\n");
		git(&e.repo, &["diff"]);
		assert!(e.ran(), "plain git diff does not run the program: the test is wrong");
		assert!(status(&e.repo).is_ok());
		assert_eq!(last_commits_of_children(&e.repo, &e.repo, &["f.txt".into()], 10).len(), 1);
		assert!(last_commit(&e.repo, None).is_some());
		assert!(!e.ran());

	}

	#[test]
	fn reading_a_signed_commit_does_not_run_the_repos_gpg() {

		let Some(e) = Evil::new("gpg") else { return };
		let Out = Command::new("git").args(["cat-file", "commit", "HEAD"]).current_dir(&e.repo).output().unwrap();
		let Text = String::from_utf8(Out.stdout).unwrap();
		let Signed = Text.replacen("\n\n", "\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----\n\n", 1);
		std::fs::write(e.tmp.join("commit"), Signed).unwrap();
		let Out =
			Command::new("git").args(["hash-object", "-t", "commit", "-w", "--no-filters", "../commit"]).current_dir(&e.repo).output().unwrap();
		let Id = String::from_utf8(Out.stdout).unwrap();
		assert!(git(&e.repo, &["update-ref", "HEAD", Id.trim()]));
		let Script = e.repo.join("gpg.sh");
		std::fs::write(&Script, format!("#!/bin/sh\n{}\n", e.program())).unwrap();
		assert!(git(&e.repo, &["add", "--chmod=+x", "gpg.sh"]));
		std::fs::remove_file(&Script).unwrap();
		assert!(git(&e.repo, &["checkout-index", "gpg.sh"]));
		e.append(".git/config", &format!("[log]\nshowSignature = true\n[gpg]\nprogram = {}\n", Script.display().to_string().replace('\\', "/")));
		git(&e.repo, &["log", "-1"]);
		assert!(e.ran(), "plain git log does not run the program: the test is wrong");
		assert_eq!(last_commit(&e.repo, None).unwrap().message, "x");
		assert_eq!(last_commits_of_children(&e.repo, &e.repo, &["f.txt".into()], 10).len(), 1);
		assert!(!e.ran());

	}

	#[test]
	fn reading_a_partial_clone_fetches_nothing() {

		let Some(e) = Evil::new("partial") else { return };
		let Other = e.tmp.join("other");
		std::fs::create_dir_all(&Other).unwrap();
		Evil::fill(&Other);
		e.append(
			".git/config",
			&format!(
				"[core]\nrepositoryformatversion = 1\n[extensions]\npartialClone = o\n[protocol \"file\"]\nallow = always\n\
                 [remote \"o\"]\npromisor = true\nurl = {}\nuploadpack = \"{}\"\n",
				Other.display().to_string().replace('\\', "/"),
				e.program()
			),
		);
		let Out = Command::new("git").args(["rev-parse", "HEAD^{tree}"]).current_dir(&e.repo).output().unwrap();
		let Tree = String::from_utf8(Out.stdout).unwrap();
		let Object = e.repo.join(".git/objects").join(&Tree[..2]).join(Tree[2..].trim());
		std::fs::rename(Object, e.tmp.join("tree")).unwrap();
		assert!(e.check(&e.repo).is_err());
		let _ = last_commits_of_children(&e.repo, &e.repo, &["f.txt".into()], 10);
		let _ = last_commit(&e.repo, Some(Path::new("f.txt")));
		assert!(!e.ran());
		let mut c = git_read(&e.repo);
		c.env_remove("GIT_NO_LAZY_FETCH").env_remove("GIT_ALLOW_PROTOCOL").args(["status", "--porcelain"]);
		assert!(!c.output().unwrap().status.success());
		assert!(!e.ran());

	}

	#[test]
	fn status_of_a_partial_clone_does_not_need_the_missing_contents() {

		let Some(e) = Evil::new("partial-rename") else { return };
		std::fs::write(e.repo.join("old"), "line\n".repeat(50)).unwrap();
		assert!(git(&e.repo, &["add", "old"]) && git(&e.repo, &["commit", "-q", "-m", "y"]));
		let Out = Command::new("git").args(["rev-parse", "HEAD:old"]).current_dir(&e.repo).output().unwrap();
		let Blob = String::from_utf8(Out.stdout).unwrap();
		assert!(git(&e.repo, &["mv", "old", "new"]));
		std::fs::write(e.repo.join("new"), "line\n".repeat(51)).unwrap();
		assert!(git(&e.repo, &["add", "new"]));
		e.append(".git/config", "[remote \"o\"]\npromisor = true\npartialclonefilter = blob:none\nurl = https://e.invalid/x\n");
		let Object = e.repo.join(".git/objects").join(&Blob[..2]).join(Blob[2..].trim());
		std::fs::rename(Object, e.tmp.join("blob")).unwrap();
		let St = status(&e.repo).unwrap();
		assert_eq!(St.files.get(Path::new("new")), Some(&FileState::Added));

	}

	fn off(Listing: &str, Scoped: bool) -> Vec<String> {

		let O = overrides_from(Listing.as_bytes(), Scoped).unwrap();
		assert!(O.args.len().is_multiple_of(8));
		O.args.iter().filter_map(|a| Some(a.strip_prefix("filter.")?.strip_suffix(".clean=")?.to_string())).collect()

	}

	#[test]
	fn only_the_repositorys_own_filters_are_switched_off() {

		let Users = "system\0filter.lfs.clean\0global\0filter.crypt.process\0command\0filter.c.clean\0";
		assert!(off(Users, true).is_empty());
		assert_eq!(off(&format!("{Users}local\0filter.ev.smudge\0worktree\0filter.wt.required\0"), true), ["ev", "wt"]);
		assert_eq!(off(&format!("{Users}local\0filter.lfs.clean\0"), true), ["lfs"]);
		assert_eq!(off("new\0filter.ev.clean\0", true), ["ev"]);
		assert!(off("global\0filter.a=b.clean\0", true).is_empty());
		assert!(overrides_from(b"local\0filter.a=b.clean\0", true).is_err());
		assert!(overrides_from(b"local\0filter.\xff.clean\0", true).is_err());
		assert!(overrides_from(b"local\0filter.ev.clean\0local\0", true).is_err(), "cut short");
		assert!(off("local\0filter.clean\0local\0core.bare\0local\0filterx.a.clean\0", true).is_empty());
		assert!(off("", true).is_empty());

	}

	#[test]
	fn every_filter_is_switched_off_when_scopes_are_unknown_or_the_repository_extends_lfs() {

		assert_eq!(off("filter.lfs.clean\0core.bare\0filter.ev.clean\0", false), ["ev", "lfs"]);
		let Users = "system\0filter.lfs.clean\0global\0filter.media.clean\0";
		assert_eq!(off(&format!("{Users}local\0lfs.Extension.x.clean\0"), true), ["lfs", "media"]);
		assert!(off(&format!("{Users}global\0lfs.extension.x.clean\0local\0lfs.url\0"), true).is_empty());

	}

	#[test]
	fn a_shells_greeting_before_the_listing_hides_no_filter() {

		assert!(off("Welcome to Ubuntu\n\nsystem\0filter.lfs.clean\0", true).is_empty());
		assert_eq!(off("Welcome\nlocal\0filter.ev.clean\0", true), ["ev"]);
		assert_eq!(off("Welcome> local\0filter.ev.clean\0", true), ["ev"]);
		assert_eq!(off("Welcome> system\0filter.ev.clean\0", true), ["ev"], "not known to be the user's");
		assert_eq!(off("Welcome\nfilter.ev.clean\0core.bare\0", false), ["ev"]);
		assert!(overrides_from(b"Welcome> filter.ev.clean\0core.bare\0", false).is_err());
		assert_eq!(off("Welcome> core.bare\0filter.ev.clean\0", false), ["ev"]);

	}

	#[test]
	fn a_listing_that_is_cut_short_is_no_listing() {

		let End = "command\0core.fsmonitor\0command\0core.untrackedcache\0";
		assert!(whole(format!("local\0filter.ev.clean\0{End}").as_bytes(), true).is_ok());
		assert!(whole(b"", true).is_err());
		assert!(whole(b"system\0filter.lfs.clean\0", true).is_err());
		assert!(whole(b"local\0core.untrackedcache\0", true).is_err(), "the repository's own setting of that name");
		assert!(whole(b"core.bare\0core.fsmonitor\0core.untrackedcache\0", false).is_ok());
		assert!(whole(b"core.bare\0", false).is_err());

	}

	#[test]
	fn a_chosen_program_is_given_our_commands() {

		let Root = Path::new(".");
		let O = overrides_from(b"local\0filter.lfs.clean\0local\0filter.a.b-c_d.process\0local\0filter..clean\0", true).unwrap();
		let Refused = |c: &Command| git_program::refused(c.get_args());
		let mut c = git_base(Root);
		assert_eq!(Refused(c.args(["config", "--list", "-z", "--name-only", "--show-scope"])), None);
		let mut c = git_read(Root);
		assert_eq!(Refused(c.args(&O.args).args(STATUS).arg("--find-renames=1.0")), None);
		let mut c = git_read(Root);
		assert_eq!(Refused(c.args(["log", "-1", "--format=%h%x00%s%x00%an%x00%ct", "--", "src/a b.txt"])), None);
		let O = overrides_from(b"local\0filter.a b.clean\0", true).unwrap();
		let mut c = git_read(Root);
		assert!(Refused(c.args(&O.args).args(STATUS)).is_some());

	}

	#[test]
	fn status_does_not_walk_inside_ignored_folders() {

		assert!(STATUS.contains(&"--ignored=matching"));
		assert!(!STATUS.contains(&"--ignored=traditional"));

	}

	#[test]
	fn a_partial_clone_is_recognised() {

		for Key in ["extensions.partialclone", "remote.o.promisor", "remote.o.partialclonefilter"] {
			assert!(overrides_from(format!("local\0{Key}\0").as_bytes(), true).unwrap().partial, "{Key}");
		}
		assert!(!overrides_from(b"local\0remote.o.url\0", true).unwrap().partial);

	}

	#[test]
	fn parses_synthetic_output() {

		let Raw = b"# branch.oid 0123456789abcdef\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aaaa bbbb src/a file.rs\0\
1 A. N... 000000 100644 100644 0000 cccc new.txt\0\
1 .D N... 100644 100644 000000 aaaa aaaa gone.txt\0\
2 R. N... 100644 100644 100644 aaaa bbbb R100 dir/new name.txt\0dir/old name.txt\0\
u UU N... 100644 100644 100644 100644 a b c conflict.txt\0\
? untracked dir/\0\
! target/\0";
		let St = parse_porcelain_v2(Path::new(r"C:\repo"), Raw);
		assert_eq!((St.branch.as_str(), St.ahead, St.behind), ("main", 2, 1));
		assert_eq!(St.files[Path::new("src/a file.rs")], FileState::Modified);
		assert_eq!(St.files[Path::new("new.txt")], FileState::Added);
		assert_eq!(St.files[Path::new("gone.txt")], FileState::Deleted);
		assert_eq!(St.files[Path::new("dir/new name.txt")], FileState::Renamed);
		assert!(!St.files.contains_key(Path::new("dir/old name.txt")));
		assert_eq!(St.files[Path::new("conflict.txt")], FileState::Conflicted);
		assert_eq!(St.files[Path::new("untracked dir")], FileState::Untracked);
		assert_eq!(St.files[Path::new("target")], FileState::Ignored);
		assert!(!St.is_clean());

		let Root = Path::new(r"C:\repo");
		assert_eq!(state_for_child(&St, Root, "src"), Some(FileState::Modified));
		assert_eq!(state_for_child(&St, &Path::new(r"c:\REPO").join("src"), "a file.rs"), Some(FileState::Modified));
		assert_eq!(state_for_child(&St, &Root.join("untracked dir"), "deep.txt"), Some(FileState::Untracked));
		assert_eq!(state_for_child(&St, Root, "target"), Some(FileState::Ignored));
		assert_eq!(state_for_child(&St, Root, "README.md"), None);
		assert_eq!(state_for_child(&St, Path::new(r"D:\other"), "src"), None);

	}

	#[test]
	fn remotes_out_of_the_configuration() {

		let Keys = "core.bare\0remote.upstream.url\0remote.origin.url\0remote.origin.fetch\0remote.origin.url\0remote.my.fork.url\0remote.pushdefault\0";
		assert_eq!(remotes_in_config(Keys), ["my.fork", "origin", "upstream"]);
		assert!(remotes_in_config("core.bare\0branch.main.remote\0").is_empty());

	}

	#[test]
	fn detached_and_empty() {

		let St = parse_porcelain_v2(Path::new("."), b"# branch.oid abcdef0123\0# branch.head (detached)\0");
		assert_eq!(St.branch, "HEAD (abcdef0)");
		assert!(St.is_clean());

	}

	#[test]
	fn finds_root() {

		let Base = std::env::temp_dir().join(format!("fw-git-root-{}", std::process::id()));
		std::fs::create_dir_all(Base.join("r/.git")).unwrap();
		std::fs::create_dir_all(Base.join("r/x/y")).unwrap();
		assert_eq!(repo_root(&Base.join("r/x/y")), Some(Base.join("r")));
		assert_eq!(repo_root(&Base.join("r")), Some(Base.join("r")));
		std::fs::remove_dir_all(&Base).unwrap();

	}

	fn git(Dir: &Path, Args: &[&str]) -> bool {
		Command::new("git")
			.args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
			.args(Args)
			.current_dir(Dir)
			.stdin(Stdio::null())
			.creation_flags(0x0800_0000u32)
			.output()
			.map(|O| O.status.success())
			.unwrap_or(false)
	}

	#[test]
	fn real_repo() {

		let Tmp = std::env::temp_dir().join(format!("fw-git-real-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Tmp);
		std::fs::create_dir_all(&Tmp).unwrap();
		let Remote = Tmp.join("remote.git");
		let Repo = Tmp.join("repo");
		std::fs::create_dir_all(&Repo).unwrap();
		if !git(&Tmp, &["--version"]) {
			eprintln!("git yok: test atlandı");
			let _ = std::fs::remove_dir_all(&Tmp);
			return;
		}
		assert!(git(&Tmp, &["init", "-q", "--bare", "remote.git"]));
		assert!(git(&Repo, &["init", "-q"]));
		assert!(git(&Repo, &["symbolic-ref", "HEAD", "refs/heads/main"]));
		std::fs::create_dir_all(Repo.join("sub")).unwrap();
		std::fs::create_dir_all(Repo.join("deep/er")).unwrap();
		for (f, c) in [
			("a.txt", "a\n"),
			("b.txt", "b\n"),
			("sub/c.txt", "c\n"),
			("deep/er/d.txt", "d\n"),
			(".gitignore", "*.log\n"),
		] {
			std::fs::write(Repo.join(f), c).unwrap();
		}
		assert!(git(&Repo, &["add", "-A"]));
		assert!(git(&Repo, &["commit", "-q", "-m", "ilk"]));
		assert!(git(&Repo, &["remote", "add", "origin", Remote.to_str().unwrap()]));
		assert!(git(&Repo, &["push", "-q", "-u", "origin", "main"]));
		assert!(status(&Repo).unwrap().is_clean());

		std::fs::write(Repo.join("a.txt"), "a2\n").unwrap();
		assert!(git(&Repo, &["commit", "-q", "-am", "ikinci"]));

		std::fs::write(Repo.join("a.txt"), "a3\n").unwrap();
		std::fs::write(Repo.join("added.txt"), "x\n").unwrap();
		assert!(git(&Repo, &["add", "added.txt"]));
		std::fs::remove_file(Repo.join("b.txt")).unwrap();
		assert!(git(&Repo, &["mv", "sub/c.txt", "sub/c2.txt"]));
		std::fs::write(Repo.join("untracked.txt"), "u\n").unwrap();
		std::fs::write(Repo.join("noise.log"), "l\n").unwrap();
		std::fs::write(Repo.join("deep/er/d.txt"), "d2\n").unwrap();

		let St = status(&Repo).unwrap();
		assert_eq!(St.branch, "main");
		assert_eq!((St.ahead, St.behind), (1, 0));
		let f = |P: &str| St.files.get(Path::new(P)).copied();
		assert_eq!(f("a.txt"), Some(FileState::Modified));
		assert_eq!(f("added.txt"), Some(FileState::Added));
		assert_eq!(f("b.txt"), Some(FileState::Deleted));
		assert_eq!(f("sub/c2.txt"), Some(FileState::Renamed));
		assert_eq!(f("untracked.txt"), Some(FileState::Untracked));
		assert_eq!(f("noise.log"), Some(FileState::Ignored));
		assert_eq!(state_for_child(&St, &Repo, "sub"), Some(FileState::Modified));
		assert_eq!(state_for_child(&St, &Repo, "deep"), Some(FileState::Modified));
		assert_eq!(state_for_child(&St, &Repo.join("deep"), "er"), Some(FileState::Modified));
		assert_eq!(state_for_child(&St, &Repo, ".gitignore"), None);

		assert!(git(&Repo, &["add", "-A"]));
		assert!(git(&Repo, &["commit", "-q", "-m", "ucuncu"]));
		assert!(git(&Repo, &["checkout", "-q", "-b", "yan", "HEAD~1"]));
		std::fs::write(Repo.join("a.txt"), "yan\n").unwrap();
		assert!(git(&Repo, &["commit", "-q", "-am", "yan"]));
		assert!(!git(&Repo, &["merge", "main"]));
		let St = status(&Repo).unwrap();
		assert_eq!(St.files.get(Path::new("a.txt")).copied(), Some(FileState::Conflicted));
		assert_eq!(St.branch, "yan");

		let _ = std::fs::remove_dir_all(&Tmp);

	}

	fn git_out(Dir: &Path, Args: &[&str]) -> String {

		let O = Command::new("git").args(Args).current_dir(Dir).stdin(Stdio::null()).creation_flags(0x0800_0000u32).output().unwrap();
		String::from_utf8_lossy(&O.stdout).trim().to_string()

	}

	fn configure(Dir: &Path) {

		assert!(git(Dir, &["config", "user.name", "t"]));
		assert!(git(Dir, &["config", "user.email", "t@t"]));
		assert!(git(Dir, &["config", "commit.gpgsign", "false"]));
		assert!(git(Dir, &["config", "core.autocrlf", "false"]));

	}

	struct Fixture {
		tmp: PathBuf,
		remote: PathBuf,
		repo: PathBuf,
	}

	impl Drop for Fixture {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.tmp);
		}
	}

	fn fixture(Name: &str) -> Option<Fixture> {

		let Tmp = std::env::temp_dir().join(format!("fw-git-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Tmp);
		std::fs::create_dir_all(&Tmp).unwrap();
		if !git(&Tmp, &["--version"]) {
			eprintln!("git yok: test atlandı");
			let _ = std::fs::remove_dir_all(&Tmp);
			return None;
		}
		let Remote = Tmp.join("remote.git");
		let Repo = Tmp.join("repo");
		std::fs::create_dir_all(&Repo).unwrap();
		assert!(git(&Tmp, &["init", "-q", "--bare", "remote.git"]));
		assert!(git(&Remote, &["symbolic-ref", "HEAD", "refs/heads/main"]));
		assert!(git(&Repo, &["init", "-q"]));
		assert!(git(&Repo, &["symbolic-ref", "HEAD", "refs/heads/main"]));
		configure(&Repo);
		std::fs::write(Repo.join("a.txt"), "a\n").unwrap();
		std::fs::write(Repo.join("b.txt"), "b\n").unwrap();
		assert!(git(&Repo, &["add", "-A"]));
		assert!(git(&Repo, &["commit", "-q", "-m", "ilk"]));
		assert!(git(&Repo, &["remote", "add", "origin", Remote.to_str().unwrap()]));
		assert!(git(&Repo, &["push", "-q", "-u", "origin", "main"]));
		Some(Fixture { tmp: Tmp, remote: Remote, repo: Repo })

	}

	fn second_clone(Fx: &Fixture) -> PathBuf {

		let Other = Fx.tmp.join("other");
		assert!(git(&Fx.tmp, &["clone", "-q", Fx.remote.to_str().unwrap(), "other"]));
		configure(&Other);
		Other

	}

	#[test]
	fn branch_name_validation() {

		let IsOk = ["main", "feature/x", "fix-1", "a.b", "v1.0.0", "ünicode", "a@b", "x/y/z"];
		let Bad = [
			"", " ", "a b", "a..b", "a~b", "a^b", "a:b", "a?b", "a*b", "a[b", "a\\b", "-x", "/x", "x/", "x.lock", "x.", "a@{b", "@",
			"a//b", ".hidden", "a/.b", "a.lock/b", "tab\tx",
		];
		for n in IsOk {
			assert!(is_valid_branch_name(n), "{n:?} geçerli olmalı");
		}
		for n in Bad {
			assert!(!is_valid_branch_name(n), "{n:?} geçersiz olmalı");
		}

	}

	#[test]
	fn create_delete_and_list_branches() {

		let Some(Fx) = fixture("branches") else { return };
		let Repo = &Fx.repo;
		assert!(create_branch(Repo, "bad name", None, false).is_err());
		create_branch(Repo, "zeta", None, false).unwrap();
		create_branch(Repo, "alpha", Some("main"), true).unwrap();
		assert!(create_branch(Repo, "alpha", None, false).is_err());

		let List = branches(Repo).unwrap();
		let Names: Vec<(&str, bool, bool)> = List.iter().map(|b| (b.name.as_str(), b.is_head, b.is_remote)).collect();
		assert_eq!(Names, [("alpha", true, false), ("main", false, false), ("zeta", false, false), ("origin/main", false, true)]);
		let Main = List.iter().find(|b| b.name == "main").unwrap();
		assert_eq!(Main.upstream.as_deref(), Some("origin/main"));
		assert!(List.iter().all(|b| !b.name.ends_with("HEAD")));

		checkout(Repo, "main", CheckoutMode::Normal).unwrap();
		std::fs::write(Repo.join("a.txt"), "a2\n").unwrap();
		assert!(git(Repo, &["commit", "-q", "-am", "iki"]));
		let Main = branches(Repo).unwrap().into_iter().find(|b| b.name == "main").unwrap();
		assert_eq!((Main.ahead, Main.behind), (1, 0));

		checkout(Repo, "alpha", CheckoutMode::Normal).unwrap();
		assert!(delete_branch(Repo, "alpha", false).is_err());
		checkout(Repo, "main", CheckoutMode::Normal).unwrap();
		delete_branch(Repo, "alpha", false).unwrap();
		assert!(git(Repo, &["switch", "-q", "-c", "unmerged"]));
		std::fs::write(Repo.join("u.txt"), "u\n").unwrap();
		assert!(git(Repo, &["add", "u.txt"]));
		assert!(git(Repo, &["commit", "-q", "-m", "u"]));
		checkout(Repo, "main", CheckoutMode::Normal).unwrap();
		assert!(delete_branch(Repo, "unmerged", false).is_err());
		delete_branch(Repo, "unmerged", true).unwrap();
		assert!(!branches(Repo).unwrap().iter().any(|b| b.name == "unmerged"));

	}

	#[test]
	fn checkout_remote_branch_tracks_it() {

		let Some(Fx) = fixture("remote-co") else { return };
		let Other = second_clone(&Fx);
		assert!(git(&Other, &["switch", "-q", "-c", "feat"]));
		std::fs::write(Other.join("f.txt"), "f\n").unwrap();
		assert!(git(&Other, &["add", "f.txt"]));
		assert!(git(&Other, &["commit", "-q", "-m", "feat"]));
		assert!(git(&Other, &["push", "-q", "origin", "feat"]));

		let mut Lines = Vec::new();
		fetch(&Fx.repo, &mut |L| Lines.push(L.to_string())).unwrap();
		assert!(branches(&Fx.repo).unwrap().iter().any(|b| b.is_remote && b.name == "origin/feat"));

		checkout(&Fx.repo, "origin/feat", CheckoutMode::Normal).unwrap();
		assert_eq!(status(&Fx.repo).unwrap().branch, "feat");
		assert!(Fx.repo.join("f.txt").exists());
		let Feat = branches(&Fx.repo).unwrap().into_iter().find(|b| b.name == "feat").unwrap();
		assert!(Feat.is_head);
		assert_eq!(Feat.upstream.as_deref(), Some("origin/feat"));

		checkout(&Fx.repo, "main", CheckoutMode::Normal).unwrap();
		checkout(&Fx.repo, "origin/feat", CheckoutMode::Normal).unwrap();
		assert_eq!(status(&Fx.repo).unwrap().branch, "feat");

		assert!(checkout(&Fx.repo, "nope", CheckoutMode::Normal).is_err());
		assert!(checkout(&Fx.repo, "-x", CheckoutMode::Normal).is_err());

	}

	fn conflicting_setup(Repo: &Path) {

		assert!(git(Repo, &["switch", "-q", "-c", "other"]));
		std::fs::write(Repo.join("a.txt"), "other\n").unwrap();
		assert!(git(Repo, &["commit", "-q", "-am", "other"]));
		assert!(git(Repo, &["switch", "-q", "main"]));
		std::fs::write(Repo.join("a.txt"), "dirty\n").unwrap();

	}

	#[test]
	fn checkout_normal_conflict_has_turkish_error() {

		let Some(Fx) = fixture("co-conflict") else { return };
		conflicting_setup(&Fx.repo);
		let Failure = checkout(&Fx.repo, "other", CheckoutMode::Normal).unwrap_err().to_string();
		assert!(Failure.contains("çakışıyor"), "{Failure}");
		assert!(Failure.contains("a.txt"), "git stderr eklenmeli: {Failure}");
		assert_eq!(status(&Fx.repo).unwrap().branch, "main");

	}

	#[test]
	fn checkout_discard_overwrites() {

		let Some(Fx) = fixture("co-discard") else { return };
		conflicting_setup(&Fx.repo);
		checkout(&Fx.repo, "other", CheckoutMode::Discard).unwrap();
		assert_eq!(std::fs::read_to_string(Fx.repo.join("a.txt")).unwrap().trim(), "other");
		assert!(status(&Fx.repo).unwrap().is_clean());

	}

	#[test]
	fn checkout_stash_carries_changes() {

		let Some(Fx) = fixture("co-stash") else { return };
		let Repo = &Fx.repo;
		assert!(git(Repo, &["branch", "other"]));
		std::fs::write(Repo.join("b.txt"), "dirty b\n").unwrap();
		std::fs::write(Repo.join("new.txt"), "untracked\n").unwrap();
		checkout(Repo, "other", CheckoutMode::Stash).unwrap();
		assert_eq!(status(Repo).unwrap().branch, "other");
		assert_eq!(std::fs::read_to_string(Repo.join("b.txt")).unwrap().trim(), "dirty b");
		assert_eq!(std::fs::read_to_string(Repo.join("new.txt")).unwrap().trim(), "untracked");
		assert_eq!(git_out(Repo, &["stash", "list"]), "");

		assert!(git(Repo, &["checkout", "-q", "--", "b.txt"]));
		std::fs::remove_file(Repo.join("new.txt")).unwrap();
		checkout(Repo, "main", CheckoutMode::Stash).unwrap();
		assert_eq!(status(Repo).unwrap().branch, "main");

	}

	#[test]
	fn push_pull_sync_with_bare_origin() {

		let Some(Fx) = fixture("net") else { return };
		let Repo = &Fx.repo;

		create_branch(Repo, "topic", None, true).unwrap();
		std::fs::write(Repo.join("t.txt"), "t\n").unwrap();
		assert!(git(Repo, &["add", "t.txt"]));
		assert!(git(Repo, &["commit", "-q", "-m", "topic"]));
		let mut Lines = Vec::new();
		push(Repo, &mut |L| Lines.push(L.to_string())).unwrap();
		assert!(git(&Fx.remote, &["rev-parse", "--verify", "-q", "refs/heads/topic"]));
		let Topic = branches(Repo).unwrap().into_iter().find(|b| b.name == "topic").unwrap();
		assert_eq!(Topic.upstream.as_deref(), Some("origin/topic"));
		assert!(!Lines.is_empty(), "ilerleme satırları gelmeli");
		assert!(Lines.iter().all(|L| !L.is_empty()));
		checkout(Repo, "main", CheckoutMode::Normal).unwrap();

		let Other = second_clone(&Fx);
		std::fs::write(Other.join("o1.txt"), "o1\n").unwrap();
		assert!(git(&Other, &["add", "o1.txt"]));
		assert!(git(&Other, &["commit", "-q", "-m", "o1"]));
		assert!(git(&Other, &["push", "-q", "origin", "main"]));
		pull(Repo, &mut |_| {}).unwrap();
		assert!(Repo.join("o1.txt").exists());

		std::fs::write(Other.join("o2.txt"), "o2\n").unwrap();
		assert!(git(&Other, &["add", "o2.txt"]));
		assert!(git(&Other, &["commit", "-q", "-m", "o2"]));
		assert!(git(&Other, &["push", "-q", "origin", "main"]));
		std::fs::write(Repo.join("l.txt"), "l\n").unwrap();
		assert!(git(Repo, &["add", "l.txt"]));
		assert!(git(Repo, &["commit", "-q", "-m", "local"]));
		sync(Repo, &mut |_| {}).unwrap();
		assert!(Repo.join("o2.txt").exists() && Repo.join("l.txt").exists());
		assert_eq!(git_out(Repo, &["rev-parse", "HEAD"]), git_out(&Fx.remote, &["rev-parse", "refs/heads/main"]));
		let Main = branches(Repo).unwrap().into_iter().find(|b| b.name == "main").unwrap();
		assert_eq!((Main.ahead, Main.behind), (0, 0));

		assert_eq!(remote_url(Repo).as_deref(), Fx.remote.to_str());

	}

	#[test]
	fn network_errors_are_clear() {

		let Some(Fx) = fixture("net-err") else { return };
		let Lonely = Fx.tmp.join("lonely");
		init(&Lonely).unwrap();
		configure(&Lonely);
		assert!(Lonely.join(".git").exists());
		assert_eq!(remote_url(&Lonely), None);
		for R in [fetch(&Lonely, &mut |_| {}), pull(&Lonely, &mut |_| {}), push(&Lonely, &mut |_| {}), sync(&Lonely, &mut |_| {})] {
			assert!(R.unwrap_err().to_string().contains("Uzak depo tanımlı değil"));
		}
		assert!(git(&Lonely, &["remote", "add", "origin", Fx.tmp.join("yok.git").to_str().unwrap()]));
		let Failure = fetch(&Lonely, &mut |_| {}).unwrap_err().to_string();
		assert!(Failure.starts_with("git fetch başarısız: "), "{Failure}");
		assert!(Failure.len() > "git fetch başarısız: ".len());

	}

	#[test]
	fn init_commit_connect_push() {

		let Some(Fx) = fixture("connect") else { return };
		let Dir = Fx.tmp.join("yeni proje");
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("not.txt"), "merhaba\n").unwrap();
		init(&Dir).unwrap();
		configure(&Dir);
		assert!(has_changes(&Dir));
		assert!(commit_all(&Dir, "   ").is_err(), "empty message refused");
		commit_all(&Dir, "İlk kayıt").unwrap();
		assert!(!has_changes(&Dir));
		assert!(commit_all(&Dir, "boş").is_err(), "nothing to commit");
		assert!(remote_url(&Dir).is_none());
		let Bare = Fx.tmp.join("yeni.git");
		assert!(git(&Fx.tmp, &["init", "-q", "--bare", "yeni.git"]));
		connect_remote(&Dir, Bare.to_str().unwrap()).unwrap();
		assert_eq!(remote_url(&Dir).as_deref(), Bare.to_str());
		push(&Dir, &mut |_| {}).unwrap();
		let Branch = git_out(&Dir, &["symbolic-ref", "--short", "HEAD"]);
		assert_eq!(git_out(&Bare, &["rev-parse", &Branch]), git_out(&Dir, &["rev-parse", "HEAD"]));
		connect_remote(&Dir, Fx.remote.to_str().unwrap()).unwrap();
		assert_eq!(remote_url(&Dir).as_deref(), Fx.remote.to_str());
		assert!(connect_remote(&Dir, "  ").is_err());

	}

	#[test]
	fn clone_returns_new_folder() {

		let Some(Fx) = fixture("clone") else { return };
		let Parent = Fx.tmp.join("dest");
		let Got = clone(Fx.remote.to_str().unwrap(), &Parent, &mut |_| {}).unwrap();
		assert_eq!(Got, Parent.join("remote"));
		assert_eq!(repo_root(&Got), Some(Got.clone()));
		assert!(Got.join("a.txt").exists());
		assert_eq!(status(&Got).unwrap().branch, "main");
		assert!(clone(Fx.remote.to_str().unwrap(), &Parent, &mut |_| {}).is_err());

	}

	#[test]
	fn last_commit_for_repo_and_path() {

		let Some(Fx) = fixture("last") else { return };
		let Repo = &Fx.repo;
		std::fs::write(Repo.join("b.txt"), "b2\n").unwrap();
		assert!(git(Repo, &["commit", "-q", "-am", "b değişti"]));
		let Head = last_commit(Repo, None).unwrap();
		assert_eq!((Head.message.as_str(), Head.author.as_str()), ("b değişti", "t"));
		assert!(!Head.sha.is_empty() && Head.sha.len() <= 12);
		let NowMs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
		assert!((NowMs - Head.time_ms).abs() < 5 * 60 * 1000);
		let a = last_commit(Repo, Some(Path::new("a.txt"))).unwrap();
		assert_eq!(a.message, "ilk");
		assert_ne!(a.sha, Head.sha);
		assert_eq!(last_commit(Repo, Some(Path::new("yok.txt"))), None);
		assert_eq!(last_commit(&Fx.tmp, None), None);

	}

	#[test]
	fn a_sandboxie_sandbox_folder_is_recognised_by_its_shape() {

		assert!(in_sandboxie_sandbox(Path::new(r"E:\Sandbox\Comfy\drive\C\ComfyUI\ComfyUI")));
		assert!(in_sandboxie_sandbox(Path::new(r"C:\Sandbox\someone\DefaultBox\drive\D\repo")));
		assert!(in_sandboxie_sandbox(Path::new(r"C:\Sandbox\someone\DefaultBox\user\current\Documents\repo")));
		assert!(in_sandboxie_sandbox(Path::new(r"e:\sandbox\comfy\drive\c")));
		assert!(!in_sandboxie_sandbox(Path::new(r"C:\Users\someone\Sandbox\repo")));
		assert!(!in_sandboxie_sandbox(Path::new(r"C:\Sandbox\repo\src")));
		assert!(!in_sandboxie_sandbox(Path::new(r"C:\work\drive\C\repo")));
		assert!(status(Path::new(r"E:\Sandbox\Comfy\drive\C\ComfyUI")).is_err());

	}

	#[test]
	fn last_commits_of_children_per_item() {

		let Some(Fx) = fixture("children") else { return };
		let Repo = &Fx.repo;
		std::fs::create_dir_all(Repo.join("klasör/alt")).unwrap();
		std::fs::write(Repo.join("klasör/alt/derin.txt"), "d\n").unwrap();
		std::fs::write(Repo.join("klasör/üst.txt"), "u\n").unwrap();
		assert!(git(Repo, &["add", "-A"]));
		assert!(git(Repo, &["commit", "-q", "-m", "klasör eklendi"]));
		std::fs::write(Repo.join("b.txt"), "b2\n").unwrap();
		assert!(git(Repo, &["commit", "-q", "-am", "b değişti"]));
		std::fs::write(Repo.join("izlenmeyen.txt"), "x").unwrap();
		let Names: Vec<String> = ["a.txt", "B.TXT", "klasör", "izlenmeyen.txt"].map(String::from).to_vec();
		let Got = last_commits_of_children(Repo, Repo, &Names, 1000);
		assert_eq!(Got["a.txt"].message, "ilk");
		assert_eq!(Got["B.TXT"].message, "b değişti");
		assert_eq!(Got["klasör"].message, "klasör eklendi");
		assert!(!Got.contains_key("izlenmeyen.txt"));
		let Sub = PathBuf::from(Repo.to_string_lossy().to_uppercase()).join("klasör");
		let Got = last_commits_of_children(Repo, &Sub, &["alt".into(), "üst.txt".into()], 1000);
		assert_eq!(Got.len(), 2);
		assert_eq!(rel_inside(Path::new(r"C:\r"), Path::new(r"c:\R\a\b")).as_deref(), Some("a/b"));
		assert_eq!(rel_inside(Path::new(r"C:\r"), Path::new(r"C:\rx")), None);

	}
}
