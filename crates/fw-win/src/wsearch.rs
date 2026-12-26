use std::path::{Path, PathBuf};

use fw_core::{Entry, EntryKind};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Search::{
	CSearchManager, DBACCESSOR_ROWDATA, DBBINDING, DBMEMOWNER_CLIENTOWNED, DBPARAMIO_NOTPARAM, DBPART_LENGTH, DBPART_STATUS,
	DBPART_VALUE, DBSTATUS_S_OK, DBTYPE_FILETIME, DBTYPE_UI4, DBTYPE_UI8, DBTYPE_WSTR, HACCESSOR, IAccessor, ICommandText,
	IDBCreateCommand, IDBCreateSession, IDBInitialize, IRowset, ISearchManager, ISearchQueryHelper,
};
use windows::core::{GUID, Interface, PCWSTR, w};

use crate::search::SearchHit;
use crate::shell::ensure_com;
use crate::wide::wide;

const CLSID_COLLATOR_DSO: GUID = GUID::from_u128(0x9e175b8b_f52a_11d8_b9a5_505054503030);
const DBGUID_DEFAULT: GUID = GUID::from_u128(0xc8b521fb_5cf3_11ce_ade5_00aa0044773d);

fn manager() -> windows::core::Result<ISearchManager> {
	unsafe { CoCreateInstance(&CSearchManager, None, CLSCTX_LOCAL_SERVER) }
}

pub fn is_indexed(Root: &Path) -> bool {

	ensure_com();
	let R = (|| -> windows::core::Result<bool> {
		unsafe {
			let Cat = manager()?.GetCatalog(w!("SystemIndex"))?;
			let Scope = Cat.GetCrawlScopeManager()?;
			let mut S = Root.to_string_lossy().to_string();
			if !S.ends_with('\\') {
				S.push('\\');
			}
			let Url = wide(format!("file:///{S}"));
			Ok(Scope.IncludedInCrawlScope(PCWSTR(Url.as_ptr()))?.as_bool())
		}
	})();
	R.unwrap_or(false)

}

fn sql_for(Root: &Path, Query: &str, Max: usize) -> anyhow::Result<String> {
	unsafe {
		let Helper: ISearchQueryHelper = manager()?.GetCatalog(w!("SystemIndex"))?.GetQueryHelper()?;
		Helper.SetQuerySelectColumns(w!("System.ItemUrl,System.Size,System.DateModified,System.DateCreated,System.FileAttributes"))?;
		let Scope = Root.to_string_lossy().replace('\'', "''");
		let Restrict = wide(format!("AND SCOPE='file:{Scope}'"));
		Helper.SetQueryWhereRestrictions(PCWSTR(Restrict.as_ptr()))?;
		Helper.SetQueryMaxResults(Max.min(i32::MAX as usize) as i32)?;
		let Q = wide(canonical_keywords(Query));
		let Sql = Helper.GenerateSQLFromUserQuery(PCWSTR(Q.as_ptr()))?;
		let S = Sql.to_string()?;
		CoTaskMemFree(Some(Sql.0 as *const _));
		Ok(S)
	}
}

fn canonical_keywords(Query: &str) -> String {

	let mut Out = String::with_capacity(Query.len() + 16);
	let mut Quoted = false;
	let mut AtStart = true;
	let mut Rest = Query;
	while let Some(c) = Rest.chars().next() {
		if !Quoted && AtStart && Rest.get(.."content:".len()).is_some_and(|K| K.eq_ignore_ascii_case("content:")) {
			Out.push_str("System.Search.Contents:");
			Rest = &Rest["content:".len()..];
			AtStart = false;
			continue;
		}
		if c == '"' {
			Quoted = !Quoted;
		}
		AtStart = c.is_whitespace() || c == '(' || (c == '-' && AtStart);
		Out.push(c);
		Rest = &Rest[c.len_utf8()..];
	}
	Out

}

const OFF_PATH_LEN: usize = 1024usize * 2;
const OFF_PATH_ST: usize = OFF_PATH_LEN + 8;
const OFF_SIZE: usize = OFF_PATH_ST + 8;
const OFF_SIZE_ST: usize = OFF_SIZE + 8;
const OFF_MOD: usize = OFF_SIZE_ST + 8;
const OFF_MOD_ST: usize = OFF_MOD + 8;
const OFF_CRE: usize = OFF_MOD_ST + 8;
const OFF_CRE_ST: usize = OFF_CRE + 8;
const OFF_ATTR: usize = OFF_CRE_ST + 8;
const OFF_ATTR_ST: usize = OFF_ATTR + 4;
const ROW: usize = OFF_ATTR_ST + 4;

fn binding(Ordinal: usize, Ty: u16, Value: usize, Len: Option<usize>, Status: usize, Max: usize) -> DBBINDING {
	DBBINDING {
		iOrdinal: Ordinal,
		obValue: Value,
		obLength: Len.unwrap_or(0),
		obStatus: Status,
		dwPart: (DBPART_VALUE.0 | DBPART_STATUS.0 | if Len.is_some() { DBPART_LENGTH.0 } else { 0 }) as u32,
		dwMemOwner: DBMEMOWNER_CLIENTOWNED.0 as u32,
		eParamIO: DBPARAMIO_NOTPARAM.0 as u32,
		cbMaxLen: Max,
		wType: Ty,
		..Default::default()
	}
}

fn rd<T: Copy>(Buf: &[u8], Off: usize) -> T {
	unsafe { std::ptr::read_unaligned(Buf.as_ptr().add(Off) as *const T) }
}

fn path_of_item_url(Url: &str) -> Option<PathBuf> {

	let Rest = Url.strip_prefix("file:")?;
	let path = if let Some(Local) = Rest.strip_prefix("///") {
		Local.replace('/', "\\")
	} else if let Some(Unc) = Rest.strip_prefix("//") {
		format!(r"\\{}", Unc.replace('/', "\\"))
	} else {
		Rest.replace('/', "\\")
	};
	(!path.is_empty()).then(|| PathBuf::from(path))

}

fn parse_row(Buf: &[u8]) -> Option<SearchHit> {

	if rd::<u32>(Buf, OFF_PATH_ST) != DBSTATUS_S_OK.0 as u32 {
		return None;
	}
	let Bytes = rd::<usize>(Buf, OFF_PATH_LEN).min(1024usize * 2 - 2);
	let Units: Vec<u16> = (0..Bytes / 2).map(|I| rd::<u16>(Buf, 0usize + I * 2)).collect();
	let path = path_of_item_url(&String::from_utf16_lossy(&Units))?;
	let IsOk = |St: usize| rd::<u32>(Buf, St) == DBSTATUS_S_OK.0 as u32;
	let Ft = |Off: usize, St: usize| if IsOk(St) { rd::<u64>(Buf, Off) } else { 0 };
	let Attrs = if IsOk(OFF_ATTR_ST) { rd::<u32>(Buf, OFF_ATTR) } else { 0x20 };
	let dir = Attrs & 0x10 != 0;
	let Size = if IsOk(OFF_SIZE_ST) && !dir { rd::<u64>(Buf, OFF_SIZE) } else { 0 };
	let Ms = |V: u64| if V == 0 { 0 } else { fw_core::format::filetime_to_unix_ms(V) };
	let Name = path.file_name()?.to_string_lossy().into_owned();
	let Kind = if dir { EntryKind::Dir } else { EntryKind::File };
	Some(SearchHit { entry: Entry::new(&Name, Kind, Size, Ms(Ft(OFF_MOD, OFF_MOD_ST)), Ms(Ft(OFF_CRE, OFF_CRE_ST)), Attrs), path })

}

pub fn search(
	Root: &Path,
	Query: &str,
	MaxResults: usize,
	Cancelled: &dyn Fn() -> bool,
	OnBatch: &mut dyn FnMut(Vec<SearchHit>),
) -> anyhow::Result<usize> {

	ensure_com();
	let Sql = sql_for(Root, Query, MaxResults)?;
	let mut N = 0usize;
	unsafe {
		let Init: IDBInitialize = CoCreateInstance(&CLSID_COLLATOR_DSO, None, CLSCTX_INPROC_SERVER)?;
		Init.Initialize()?;
		let Session: IDBCreateCommand = Init.cast::<IDBCreateSession>()?.CreateSession(None, &IDBCreateCommand::IID)?.cast()?;
		let Cmd: ICommandText = Session.CreateCommand(None, &ICommandText::IID)?.cast()?;
		let Wsql = wide(&Sql);
		Cmd.SetCommandText(&DBGUID_DEFAULT, PCWSTR(Wsql.as_ptr()))?;
		let mut Unk: Option<windows::core::IUnknown> = None;
		Cmd.Execute(None, &IRowset::IID, None, None, Some(&mut Unk))?;
		let Rowset: IRowset = Unk.ok_or_else(|| anyhow::anyhow!("no rowset"))?.cast()?;
		let Accessor: IAccessor = Rowset.cast()?;
		let Bindings = [
			binding(1, DBTYPE_WSTR.0 as u16, 0usize, Some(OFF_PATH_LEN), OFF_PATH_ST, 1024usize * 2),
			binding(2, DBTYPE_UI8.0 as u16, OFF_SIZE, None, OFF_SIZE_ST, 8),
			binding(3, DBTYPE_FILETIME.0 as u16, OFF_MOD, None, OFF_MOD_ST, 8),
			binding(4, DBTYPE_FILETIME.0 as u16, OFF_CRE, None, OFF_CRE_ST, 8),
			binding(5, DBTYPE_UI4.0 as u16, OFF_ATTR, None, OFF_ATTR_ST, 4),
		];
		let mut Hacc = HACCESSOR::default();
		Accessor.CreateAccessor(DBACCESSOR_ROWDATA.0 as u32, Bindings.len(), Bindings.as_ptr(), ROW, &mut Hacc, None)?;
		let mut Buf = vec![0u8; ROW];

		let mut Hrows = [0usize; 64usize];
		let mut Batch = Vec::new();
		'rows: loop {
			if Cancelled() {
				break;
			}
			let mut Arg: [*mut usize; 64usize] = [std::ptr::null_mut(); 64usize];
			Arg[0] = Hrows.as_mut_ptr();
			let mut Got = 0usize;
			let R = Rowset.GetNextRows(0, 0, &mut Got, &mut Arg);
			if Got == 0 {
				break;
			}
			for &H in Hrows.iter().take(Got) {
				Buf.fill(0);
				if Rowset.GetData(H, Hacc, Buf.as_mut_ptr() as *mut _).is_ok() {
					if let Some(Hit) = parse_row(&Buf) {
						Batch.push(Hit);
						N += 1;
					}
				}
			}
			let _ = Rowset.ReleaseRows(Got, Hrows.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
			if Batch.len() >= 128 {
				OnBatch(std::mem::take(&mut Batch));
			}
			if R.is_err() || N >= MaxResults {
				break 'rows;
			}
		}
		if !Batch.is_empty() {
			OnBatch(Batch);
		}
		let _ = Accessor.ReleaseAccessor(Hacc, None);
	}
	Ok(N)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_item_url_is_turned_into_the_real_path() {

		assert_eq!(path_of_item_url("file:C:/Users/ozero/Masaüstü/a b.txt"), Some(PathBuf::from(r"C:\Users\ozero\Masaüstü\a b.txt")));
		assert_eq!(path_of_item_url("file:///C:/Users/x.txt"), Some(PathBuf::from(r"C:\Users\x.txt")));
		assert_eq!(path_of_item_url("file://nas/share/x.txt"), Some(PathBuf::from(r"\\nas\share\x.txt")));
		assert_eq!(path_of_item_url("mapi://something"), None);
		assert_eq!(path_of_item_url("file:"), None);

	}

	#[test]
	fn content_is_asked_by_its_canonical_name() {

		assert_eq!(canonical_keywords("content:Kardex"), "System.Search.Contents:Kardex");
		assert_eq!(canonical_keywords(r#"CONTENT:"due date" kind:document"#), r#"System.Search.Contents:"due date" kind:document"#);
		assert_eq!(canonical_keywords("report (content:x OR -content:y)"), "report (System.Search.Contents:x OR -System.Search.Contents:y)");
		assert_eq!(canonical_keywords("mycontent:x"), "mycontent:x");
		assert_eq!(canonical_keywords("foo-content:x"), "foo-content:x");
		assert_eq!(canonical_keywords(r#""content:x" sisältö:y"#), r#""content:x" sisältö:y"#);
		assert_eq!(canonical_keywords(""), "");

	}

	#[test]
	#[ignore = "asks this PC's Windows Search index"]
	fn found_files_exist() {

		let Root = PathBuf::from(std::env::var("USERPROFILE").unwrap());
		let mut All = Vec::new();
		search(&Root, "*.txt", 30, &|| false, &mut |B| All.extend(B)).unwrap();
		assert!(!All.is_empty());
		for H in &All {
			assert!(H.path.exists(), "{}", H.path.display());
		}

	}

	#[test]
	#[ignore]
	fn wsearch_live() {

		let Root = PathBuf::from(std::env::var("USERPROFILE").unwrap());
		println!("indexed={}", is_indexed(&Root));
		let Q = std::env::var("FW_Q").unwrap_or_else(|_| "kind:picture".into());
		println!("sql={}", sql_for(&Root, &Q, 20).unwrap());
		let mut All = Vec::new();
		let N = search(&Root, &Q, 20, &|| false, &mut |B| All.extend(B)).unwrap();
		println!("hits={N}");
		for H in All.iter().take(5) {
			println!("{} {} {} {:x}", H.path.display(), H.entry.size, H.entry.modified_ms, H.entry.attrs);
		}

	}
}
