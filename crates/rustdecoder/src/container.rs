use std::io::{Read, Seek, SeekFrom};

use crate::mp4::Movie;
use crate::{Result, avi, mkv, mp4, mxf, ps, ts};

pub const EXTENSIONS: &[&str] = &[
	"mp4", "m4v", "mov", "3gp", "3g2", "mkv", "webm", "ts", "m2ts", "mts", "avi", "mpg", "mpeg", "m2v", "vob", "mxf",
];

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {

	let mut Head = [0u8; 1024];
	R.seek(SeekFrom::Start(0))?;
	let N = R.read(&mut Head)?;
	R.seek(SeekFrom::Start(0))?;
	if mkv::is_ebml(&Head[..N]) {
		mkv::read(R)
	} else if ts::detect(&Head[..N]).is_some() {
		ts::read(R)
	} else if avi::is_avi(&Head[..N]) {
		avi::read(R)
	} else if ps::is_ps(&Head[..N]) {
		ps::read(R)
	} else if crate::mpeg2::is_elementary(&Head[..N]) {
		crate::mpeg2::read_elementary(R)
	} else if mxf::sniff(R)? {
		mxf::read(R)
	} else {
		mp4::read(R)
	}

}
