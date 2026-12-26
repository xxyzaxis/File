use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use hadris_fs::sync::FileSystem;
use hadris_fs::{DirCursor, FileType, MountOptions, NodeId, OpenMode};
use hadris_io::StdIo;
use hadris_iso::sync::IsoFs;
use hadris_storage::BlockSize;
use hadris_udf::sync::UdfFs;
use hadris_storage::ReadOnly;
use hadris_storage::sync::StreamDevice;

use super::volume::{ReadSeek, open_source};
use super::{ArchiveEntry, ExtractStats, Extractor, Options, Progress, sanitize};

type Device = StreamDevice<ReadOnly<StdIo<Box<dyn ReadSeek>>>>;

struct Node {
	path: String,
	id: NodeId,
	is_dir: bool,
	size: u64,
	mtime: Option<SystemTime>,
}

fn device(path: &Path) -> Result<Device> {

	let Src = open_source(path).with_context(|| crate::tr::tr("Arşiv açılamadı: {path}").replace("{path}", &path.display().to_string()))?;
	StreamDevice::new(ReadOnly::new(StdIo::new(Src)), BlockSize::new(2048).unwrap())
		.map_err(|E| anyhow!(crate::tr::tr("ISO okunamadı: {error}").replace("{error}", &format!("{E:?}"))))

}

fn open_iso(path: &Path) -> Result<IsoFs<Device>> {
	IsoFs::mount(device(path)?, MountOptions::new()).map_err(|E| anyhow!(crate::tr::tr("ISO okunamadı (bozuk olabilir): {error}").replace("{error}", &E.to_string())))
}

fn open_udf(path: &Path) -> Result<UdfFs<Device>> {
	UdfFs::mount(device(path)?, MountOptions::new()).map_err(|E| anyhow!(crate::tr::tr("UDF okunamadı: {error}").replace("{error}", &E.to_string())))
}

fn walk<F: FileSystem>(Fs: &mut F) -> Result<Vec<Node>> {

	let mut Out = Vec::new();
	let mut Read = 0usize;
	let mut Stack: Vec<(NodeId, String, usize)> = vec![(Fs.root(), String::new(), 0)];
	while let Some((Dir, Prefix, Depth)) = Stack.pop() {
		if Depth >= 64usize {
			bail!(crate::tr::tr("ISO klasör ağacı çok derin"));
		}
		let mut Children = Vec::new();
		let mut Cursor = DirCursor::START;
		while let Some(E) = Fs.readdir(Dir, Cursor).map_err(|E| anyhow!(crate::tr::tr("ISO klasörü okunamadı: {error}").replace("{error}", &E.to_string())))? {
			Cursor = E.next_cursor();
			Read += 1;
			if Read > 4 * 2_000_000usize {
				bail!(crate::tr::tr("ISO çok fazla girdi içeriyor"));
			}
			let Name = String::from_utf8_lossy(E.name().as_bytes()).into_owned();
			if Name == "." || Name == ".." || Name.is_empty() {
				continue;
			}
			let Meta = E.metadata();
			let path = if Prefix.is_empty() { Name } else { format!("{Prefix}/{Name}") };
			let Mtime = Meta.modified().and_then(|D| crate::timeconv::from_unix_secs(D.unix_seconds()));
			match Meta.file_type() {
				FileType::Dir => Children.push(Node { path, id: E.node(), is_dir: true, size: 0, mtime: Mtime }),
				FileType::File => Children.push(Node { path, id: E.node(), is_dir: false, size: Meta.len(), mtime: Mtime }),
				_ => {}
			}
			if Out.len() + Children.len() > 2_000_000usize {
				bail!(crate::tr::tr("ISO çok fazla girdi içeriyor"));
			}
		}
		let mut Dirs = Vec::new();
		for C in Children {
			if C.is_dir {
				Dirs.push((C.id, C.path.clone(), Depth + 1));
			}
			Out.push(C);
		}
		Stack.extend(Dirs.into_iter().rev());
	}
	Ok(Out)

}

fn entries(Nodes: Vec<Node>) -> Vec<ArchiveEntry> {
	Nodes
		.into_iter()
		.map(|N| ArchiveEntry {
			path: N.path,
			size: N.size,
			packed: 0,
			is_dir: N.is_dir,
			modified_ms: N.mtime.map_or(0, super::mtime_ms),
			encrypted: false,
			is_link: false,
		})
		.collect()
}

pub fn list(path: &Path, _opts: &Options) -> Result<Vec<ArchiveEntry>> {

	if let Ok(mut Udf) = open_udf(path) {
		return Ok(entries(walk(&mut Udf)?));
	}
	Ok(entries(walk(&mut open_iso(path)?)?))

}

struct NodeReader<'a, F: FileSystem> {
	fs: &'a mut F,
	node: NodeId,
	off: u64,
	size: u64,
}

impl<F: FileSystem> std::io::Read for NodeReader<'_, F> {
	fn read(&mut self, Buf: &mut [u8]) -> std::io::Result<usize> {

		if self.off >= self.size {
			return Ok(0);
		}
		let N = self.fs.read(self.node, self.off, Buf).map_err(|E| std::io::Error::other(E.to_string()))?;
		self.off += N as u64;
		Ok(N)

	}
}

pub fn extract(
	path: &Path,
	Dest: &Path,
	Opts: &Options,
	Collision: &crate::collision::CollisionFilter,
	progress: &mut dyn FnMut(Progress),
	Cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	if let Ok(mut Udf) = open_udf(path) {
		return extract_fs(&mut Udf, Dest, &crate::Only::new(Opts), Collision, progress, Cancelled);
	}
	extract_fs(&mut open_iso(path)?, Dest, &crate::Only::new(Opts), Collision, progress, Cancelled)

}

fn extract_fs<F: FileSystem>(
	Fs: &mut F,
	Dest: &Path,
	only: &crate::Only,
	Collision: &crate::collision::CollisionFilter,
	progress: &mut dyn FnMut(Progress),
	Cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let Nodes = walk(Fs)?;
	let mut Total = 0u64;
	for N in &Nodes {
		sanitize(&N.path)?;
		Total += N.size;
	}
	let mut Ex = Extractor::new(Dest, Total, None, progress, Cancelled).only(only.clone()).collision(Collision.clone());
	for (Order, N) in Nodes.iter().enumerate() {
		let Some(Rel) = sanitize(&N.path)? else { continue };
		if N.is_dir {
			Ex.dir(&Rel, &N.path, Some(Order), None)?;
			continue;
		}
		if !only.wants(&Rel) {
			continue;
		}
		Fs.open(N.id, OpenMode::Read).map_err(|E| anyhow!(crate::tr::tr("ISO dosyası açılamadı: {error}").replace("{error}", &E.to_string())))?;
		let Res = Ex.file(&Rel, &N.path, &mut NodeReader { fs: &mut *Fs, node: N.id, off: 0, size: N.size }, N.mtime, Some(Order), None);
		let _ = Fs.close(N.id);
		Res?;
	}
	Ex.emit("", true);
	Ok(Ex.stats)

}
