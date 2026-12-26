#![allow(non_upper_case_globals)]

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
	IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderFragment, IRawElementProviderFragment_Impl,
	IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
	IValueProvider, IValueProvider_Impl, NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
	NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
	ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
	UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_InvokePatternId, UIA_IsEnabledPropertyId,
	UIA_IsInvokePatternAvailablePropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsValuePatternAvailablePropertyId,
	UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_ValuePatternId, UIA_WindowControlTypeId, UiaAppendRuntimeId,
	UiaDisconnectProvider, UiaHostProviderFromHwnd, UiaRect, UiaReturnRawElementProvider, UiaRootObjectId,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, WM_GETOBJECT, WM_NCDESTROY};
use windows::core::{BSTR, IUnknown, IUnknownImpl, Interface, PCWSTR, Result, implement};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerUiaCmd {
	SetName(String),
	Accept,
	Cancel,
}

#[derive(Debug, Clone)]
pub struct PickerUiaConfig {
	pub title: String,
	pub edit_label: String,
	pub ok_label: String,
	pub cancel_label: String,
	pub initial_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerPart {
	Name,
	Accept,
	Cancel,
}

struct SharedState {
	hwnd: isize,
	title: String,
	edit_label: String,
	ok_label: String,
	cancel_label: String,
	name: Mutex<String>,
	drawn: Mutex<[Option<(i32, i32, i32, i32)>; 3]>,
	on_cmd: Mutex<Option<Box<dyn Fn(PickerUiaCmd) + Send + Sync>>>,
}

impl SharedState {
	fn emit(&self, Cmd: PickerUiaCmd) {
		if let Some(Cb) = self.on_cmd.lock().unwrap_or_else(|P| P.into_inner()).as_ref() {
			Cb(Cmd);
		}
	}

	fn clear_callback(&self) {
		*self.on_cmd.lock().unwrap_or_else(|P| P.into_inner()) = None;
	}

	fn window_rect(&self) -> UiaRect {

		let mut R = RECT::default();
		if self.hwnd != 0 && unsafe { GetWindowRect(HWND(self.hwnd as *mut c_void), &mut R) }.is_ok() {
			UiaRect {
				left: R.left as f64,
				top: R.top as f64,
				width: (R.right - R.left).max(1) as f64,
				height: (R.bottom - R.top).max(1) as f64,
			}
		} else {
			UiaRect { left: 0.0, top: 0.0, width: 800.0, height: 600.0 }
		}

	}

	fn child_rect(&self, Kind: ChildKind) -> UiaRect {

		let Drawn = self.drawn.lock().unwrap_or_else(|P| P.into_inner())[Kind.index()];
		if let Some((L, T, W, H)) = Drawn
			&& self.hwnd != 0
		{
			let mut Pt = POINT { x: L, y: T };
			if unsafe { ClientToScreen(HWND(self.hwnd as *mut c_void), &mut Pt) }.as_bool() {
				return UiaRect { left: Pt.x as f64, top: Pt.y as f64, width: W.max(1) as f64, height: H.max(1) as f64 };
			}
		}
		let W = self.window_rect();
		let StripH = 44.0_f64.min(W.height * 0.25).max(1.0);
		let Top = W.top + (W.height - StripH - 8.0).max(0.0);
		let BtnW = 96.0_f64.min(W.width * 0.2).max(24.0);
		match Kind {
			ChildKind::Edit => UiaRect {
				left: W.left + 12.0,
				top: Top,
				width: (W.width - BtnW * 2.0 - 48.0).max(40.0),
				height: StripH,
			},
			ChildKind::Accept => UiaRect {
				left: W.left + (W.width - BtnW * 2.0 - 24.0).max(0.0),
				top: Top,
				width: BtnW,
				height: StripH,
			},
			ChildKind::Cancel => UiaRect {
				left: W.left + (W.width - BtnW - 12.0).max(0.0),
				top: Top,
				width: BtnW,
				height: StripH,
			},
		}

	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildKind {
	Edit = 1,
	Accept = 2,
	Cancel = 3,
}

impl ChildKind {
	fn from_index(I: usize) -> Option<Self> {
		match I {
			0 => Some(Self::Edit),
			1 => Some(Self::Accept),
			2 => Some(Self::Cancel),
			_ => None,
		}
	}

	fn index(self) -> usize {
		match self {
			Self::Edit => 0,
			Self::Accept => 1,
			Self::Cancel => 2,
		}
	}
}

fn runtime_id_array(ChildId: i32) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
	unsafe {
		let Psa = SafeArrayCreateVector(VT_I4, 0, 2);
		if Psa.is_null() {
			return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
		}
		let Vals = [UiaAppendRuntimeId as i32, ChildId];
		for (I, V) in Vals.iter().enumerate() {
			let Idx = I as i32;
			SafeArrayPutElement(Psa, &Idx, (V as *const i32).cast())?;
		}
		Ok(Psa)
	}
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct RootProvider {
	state: Arc<SharedState>,
}

impl RootProvider {
	fn child(&self, Kind: ChildKind) -> IRawElementProviderFragment {
		match Kind {
			ChildKind::Edit => EditProvider { state: self.state.clone() }.into(),
			ChildKind::Accept => ButtonProvider { state: self.state.clone(), kind: ChildKind::Accept }.into(),
			ChildKind::Cancel => ButtonProvider { state: self.state.clone(), kind: ChildKind::Cancel }.into(),
		}
	}
}

impl IRawElementProviderSimple_Impl for RootProvider_Impl {
	fn ProviderOptions(&self) -> Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, _patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
		Err(windows::core::Error::empty())
	}

	fn GetPropertyValue(&self, Propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
		match Propertyid {
			UIA_ControlTypePropertyId => Ok(VARIANT::from(UIA_WindowControlTypeId.0)),
			UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(self.state.title.as_str()))),
			UIA_IsEnabledPropertyId => Ok(VARIANT::from(true)),
			_ => Ok(VARIANT::default()),
		}
	}

	fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {

		if self.state.hwnd == 0 {
			return Err(windows::core::Error::empty());
		}
		unsafe { UiaHostProviderFromHwnd(HWND(self.state.hwnd as *mut c_void)) }

	}
}

impl IRawElementProviderFragment_Impl for RootProvider_Impl {
	fn Navigate(&self, Direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
		match Direction {
			NavigateDirection_FirstChild => Ok(self.child(ChildKind::Edit)),
			NavigateDirection_LastChild => Ok(self.child(ChildKind::Cancel)),
			_ => Err(windows::core::Error::empty()),
		}
	}

	fn GetRuntimeId(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		runtime_id_array(0)
	}

	fn BoundingRectangle(&self) -> Result<UiaRect> {
		Ok(self.state.window_rect())
	}

	fn GetEmbeddedFragmentRoots(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		Ok(std::ptr::null_mut())
	}

	fn SetFocus(&self) -> Result<()> {
		Ok(())
	}

	fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
		self.as_interface::<IRawElementProviderSimple>().cast()
	}
}

impl IRawElementProviderFragmentRoot_Impl for RootProvider_Impl {
	fn ElementProviderFromPoint(&self, X: f64, Y: f64) -> Result<IRawElementProviderFragment> {

		for Kind in [ChildKind::Edit, ChildKind::Accept, ChildKind::Cancel] {
			let R = self.state.child_rect(Kind);
			if X >= R.left && X <= R.left + R.width && Y >= R.top && Y <= R.top + R.height {
				return Ok(self.child(Kind));
			}
		}
		self.as_interface::<IRawElementProviderSimple>().cast()

	}

	fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
		Ok(self.child(ChildKind::Edit))
	}
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IValueProvider)]
struct EditProvider {
	state: Arc<SharedState>,
}

impl IRawElementProviderSimple_Impl for EditProvider_Impl {
	fn ProviderOptions(&self) -> Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, Patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
		if Patternid == UIA_ValuePatternId {
			self.as_interface::<IValueProvider>().cast()
		} else {
			Err(windows::core::Error::empty())
		}
	}

	fn GetPropertyValue(&self, Propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
		match Propertyid {
			UIA_ControlTypePropertyId => Ok(VARIANT::from(UIA_EditControlTypeId.0)),
			UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(self.state.edit_label.as_str()))),
			UIA_AutomationIdPropertyId => Ok(VARIANT::from(BSTR::from("1001"))),
			UIA_ClassNamePropertyId => Ok(VARIANT::from(BSTR::from("Edit"))),
			UIA_IsEnabledPropertyId | UIA_IsKeyboardFocusablePropertyId | UIA_IsValuePatternAvailablePropertyId => Ok(VARIANT::from(true)),
			_ => Ok(VARIANT::default()),
		}
	}

	fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
		Err(windows::core::Error::empty())
	}
}

impl IRawElementProviderFragment_Impl for EditProvider_Impl {
	fn Navigate(&self, Direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
		navigate_child(&self.state, ChildKind::Edit, Direction)
	}

	fn GetRuntimeId(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		runtime_id_array(ChildKind::Edit as i32)
	}

	fn BoundingRectangle(&self) -> Result<UiaRect> {
		Ok(self.state.child_rect(ChildKind::Edit))
	}

	fn GetEmbeddedFragmentRoots(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		Ok(std::ptr::null_mut())
	}

	fn SetFocus(&self) -> Result<()> {
		Ok(())
	}

	fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {

		let Root: IRawElementProviderFragmentRoot = RootProvider { state: self.state.clone() }.into();
		Ok(Root)

	}
}

impl IValueProvider_Impl for EditProvider_Impl {
	fn SetValue(&self, Val: &PCWSTR) -> Result<()> {

		let Text = unsafe { Val.to_string() }.unwrap_or_default();
		*self.state.name.lock().unwrap_or_else(|P| P.into_inner()) = Text.clone();
		self.state.emit(PickerUiaCmd::SetName(Text));
		Ok(())

	}

	fn Value(&self) -> Result<BSTR> {

		let Text = self.state.name.lock().unwrap_or_else(|P| P.into_inner()).clone();
		Ok(BSTR::from(Text))

	}

	fn IsReadOnly(&self) -> Result<windows::core::BOOL> {
		Ok(false.into())
	}
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider)]
struct ButtonProvider {
	state: Arc<SharedState>,
	kind: ChildKind,
}

impl IRawElementProviderSimple_Impl for ButtonProvider_Impl {
	fn ProviderOptions(&self) -> Result<ProviderOptions> {
		Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
	}

	fn GetPatternProvider(&self, Patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
		if Patternid == UIA_InvokePatternId {
			self.as_interface::<IInvokeProvider>().cast()
		} else {
			Err(windows::core::Error::empty())
		}
	}

	fn GetPropertyValue(&self, Propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {

		let (AutoId, Name) = match self.kind {
			ChildKind::Accept => ("1", self.state.ok_label.as_str()),
			ChildKind::Cancel => ("2", self.state.cancel_label.as_str()),
			ChildKind::Edit => unreachable!(),
		};
		match Propertyid {
			UIA_ControlTypePropertyId => Ok(VARIANT::from(UIA_ButtonControlTypeId.0)),
			UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(Name))),
			UIA_AutomationIdPropertyId => Ok(VARIANT::from(BSTR::from(AutoId))),
			UIA_ClassNamePropertyId => Ok(VARIANT::from(BSTR::from("Button"))),
			UIA_IsEnabledPropertyId | UIA_IsKeyboardFocusablePropertyId | UIA_IsInvokePatternAvailablePropertyId => Ok(VARIANT::from(true)),
			_ => Ok(VARIANT::default()),
		}

	}

	fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
		Err(windows::core::Error::empty())
	}
}

impl IRawElementProviderFragment_Impl for ButtonProvider_Impl {
	fn Navigate(&self, Direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
		navigate_child(&self.state, self.kind, Direction)
	}

	fn GetRuntimeId(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		runtime_id_array(self.kind as i32)
	}

	fn BoundingRectangle(&self) -> Result<UiaRect> {
		Ok(self.state.child_rect(self.kind))
	}

	fn GetEmbeddedFragmentRoots(&self) -> Result<*mut windows::Win32::System::Com::SAFEARRAY> {
		Ok(std::ptr::null_mut())
	}

	fn SetFocus(&self) -> Result<()> {
		Ok(())
	}

	fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {

		let Root: IRawElementProviderFragmentRoot = RootProvider { state: self.state.clone() }.into();
		Ok(Root)

	}
}

impl IInvokeProvider_Impl for ButtonProvider_Impl {
	fn Invoke(&self) -> Result<()> {

		let Cmd = match self.kind {
			ChildKind::Accept => PickerUiaCmd::Accept,
			ChildKind::Cancel => PickerUiaCmd::Cancel,
			ChildKind::Edit => return Ok(()),
		};
		self.state.emit(Cmd);
		Ok(())

	}
}

fn navigate_child(State: &Arc<SharedState>, Kind: ChildKind, Direction: NavigateDirection) -> Result<IRawElementProviderFragment> {

	let Idx = Kind.index();
	match Direction {
		NavigateDirection_Parent => {
			let Root: IRawElementProviderFragment = RootProvider { state: State.clone() }.into();
			Ok(Root)
		}
		NavigateDirection_PreviousSibling => {
			let Prev = Idx.checked_sub(1).and_then(ChildKind::from_index).ok_or_else(windows::core::Error::empty)?;
			Ok(make_child(State, Prev))
		}
		NavigateDirection_NextSibling => {
			let Next = ChildKind::from_index(Idx + 1).ok_or_else(windows::core::Error::empty)?;
			Ok(make_child(State, Next))
		}
		_ => Err(windows::core::Error::empty()),
	}

}

fn make_child(State: &Arc<SharedState>, Kind: ChildKind) -> IRawElementProviderFragment {
	match Kind {
		ChildKind::Edit => EditProvider { state: State.clone() }.into(),
		ChildKind::Accept => ButtonProvider { state: State.clone(), kind: ChildKind::Accept }.into(),
		ChildKind::Cancel => ButtonProvider { state: State.clone(), kind: ChildKind::Cancel }.into(),
	}
}

struct SubclassData {
	root: IRawElementProviderSimple,
	state: Arc<SharedState>,
}

unsafe extern "system" fn subclass_proc(Hwnd: HWND, Msg: u32, Wparam: WPARAM, Lparam: LPARAM, _uid: usize, Refdata: usize) -> LRESULT {

	if Msg == WM_GETOBJECT && (Lparam.0 as i32) == UiaRootObjectId && Refdata != 0 {
		let Data = unsafe { &*(Refdata as *const SubclassData) };
		return unsafe { UiaReturnRawElementProvider(Hwnd, Wparam, Lparam, &Data.root) };
	}
	if Msg == WM_NCDESTROY && Refdata != 0 {
		if unsafe { RemoveWindowSubclass(Hwnd, Some(subclass_proc), 0x5246_5549usize) }.as_bool() {
			let Data = unsafe { Box::from_raw(Refdata as *mut SubclassData) };
			Data.state.clear_callback();
			let _ = unsafe { UiaDisconnectProvider(&Data.root) };
		}
	}
	unsafe { DefSubclassProc(Hwnd, Msg, Wparam, Lparam) }

}

pub struct PickerUiaHandle {
	hwnd: isize,
	state: Arc<SharedState>,
	root: IRawElementProviderSimple,
	subclass_ptr: usize,
}

impl PickerUiaHandle {
	pub fn set_name(&self, Name: &str) {
		*self.state.name.lock().unwrap_or_else(|P| P.into_inner()) = Name.to_string();
	}

	pub fn set_bounds(&self, Part: PickerPart, Rect: (i32, i32, i32, i32)) {

		let I = match Part {
			PickerPart::Name => ChildKind::Edit.index(),
			PickerPart::Accept => ChildKind::Accept.index(),
			PickerPart::Cancel => ChildKind::Cancel.index(),
		};
		self.state.drawn.lock().unwrap_or_else(|P| P.into_inner())[I] = Some(Rect);

	}
}

impl Drop for PickerUiaHandle {
	fn drop(&mut self) {

		self.state.clear_callback();
		if self.hwnd != 0 {
			if unsafe { RemoveWindowSubclass(HWND(self.hwnd as *mut c_void), Some(subclass_proc), 0x5246_5549usize) }.as_bool() && self.subclass_ptr != 0 {
				let Data = unsafe { Box::from_raw(self.subclass_ptr as *mut SubclassData) };
				let _ = unsafe { UiaDisconnectProvider(&Data.root) };
			} else {
				let _ = unsafe { UiaDisconnectProvider(&self.root) };
			}
		}

	}
}

pub fn attach(Hwnd: isize, Cfg: PickerUiaConfig, OnCmd: impl Fn(PickerUiaCmd) + Send + Sync + 'static) -> Option<PickerUiaHandle> {

	if Hwnd == 0 {
		return None;
	}
	let State = Arc::new(SharedState {
		hwnd: Hwnd,
		title: Cfg.title,
		edit_label: Cfg.edit_label,
		ok_label: Cfg.ok_label,
		cancel_label: Cfg.cancel_label,
		name: Mutex::new(Cfg.initial_name),
		drawn: Mutex::new([None; 3]),
		on_cmd: Mutex::new(Some(Box::new(OnCmd))),
	});
	let Root: IRawElementProviderSimple = RootProvider { state: State.clone() }.into();
	let Data = Box::new(SubclassData { root: Root.clone(), state: State.clone() });
	let Ptr = Box::into_raw(Data) as usize;
	let IsOk = unsafe { SetWindowSubclass(HWND(Hwnd as *mut c_void), Some(subclass_proc), 0x5246_5549usize, Ptr) }.as_bool();
	if !IsOk {
		unsafe { drop(Box::from_raw(Ptr as *mut SubclassData)) };
		return None;
	}
	Some(PickerUiaHandle { hwnd: Hwnd, state: State, root: Root, subclass_ptr: Ptr })

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::mpsc;
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW, WNDCLASSW, WS_OVERLAPPEDWINDOW,
	};

	#[test]
	fn uia_tree_exposes_standard_ids_and_drives_value_and_invoke() {

		let (Tx, Rx) = mpsc::channel();
		let State = Arc::new(SharedState {
			hwnd: 0,
			title: "Save As".into(),
			edit_label: "File name:".into(),
			ok_label: "Save".into(),
			cancel_label: "Cancel".into(),
			name: Mutex::new("initial.txt".into()),
			drawn: Mutex::new([None; 3]),
			on_cmd: Mutex::new(Some(Box::new(move |Cmd| {
				let _ = Tx.send(Cmd);
			}))),
		});
		let Root: IRawElementProviderFragment = RootProvider { state: State.clone() }.into();
		let Edit = unsafe { Root.Navigate(NavigateDirection_FirstChild) }.expect("edit");
		let Accept = unsafe { Edit.Navigate(NavigateDirection_NextSibling) }.expect("accept");
		let Cancel = unsafe { Accept.Navigate(NavigateDirection_NextSibling) }.expect("cancel");
		assert!(unsafe { Cancel.Navigate(NavigateDirection_NextSibling) }.is_err());

		let EditSimple: IRawElementProviderSimple = Edit.cast().unwrap();
		let Aid = unsafe { EditSimple.GetPropertyValue(UIA_AutomationIdPropertyId) }.unwrap();
		assert_eq!(Aid.to_string(), "1001");

		let Val: IValueProvider = Edit.cast().unwrap();
		assert_eq!(unsafe { Val.Value() }.unwrap().to_string(), "initial.txt");
		let Wide = crate::wide::wide("report.pdf");
		unsafe { Val.SetValue(PCWSTR(Wide.as_ptr())) }.unwrap();
		assert_eq!(unsafe { Val.Value() }.unwrap().to_string(), "report.pdf");
		assert_eq!(Rx.try_recv().unwrap(), PickerUiaCmd::SetName("report.pdf".into()));

		let AcceptInv: IInvokeProvider = Accept.cast().unwrap();
		unsafe { AcceptInv.Invoke() }.unwrap();
		assert_eq!(Rx.try_recv().unwrap(), PickerUiaCmd::Accept);

		let CancelInv: IInvokeProvider = Cancel.cast().unwrap();
		unsafe { CancelInv.Invoke() }.unwrap();
		assert_eq!(Rx.try_recv().unwrap(), PickerUiaCmd::Cancel);

	}

	#[test]
	fn subclass_answers_wm_getobject_and_releases_callback_on_drop() {

		unsafe extern "system" fn test_wnd_proc(H: HWND, M: u32, W: WPARAM, L: LPARAM) -> LRESULT {
			unsafe { DefWindowProcW(H, M, W, L) }
		}
		unsafe {
			let Hinst = GetModuleHandleW(None).unwrap();
			let Cls = crate::wide::wide("FwPickerUiaTestCls");
			let Wc = WNDCLASSW {
				lpfnWndProc: Some(test_wnd_proc),
				hInstance: Hinst.into(),
				lpszClassName: PCWSTR(Cls.as_ptr()),
				..Default::default()
			};
			let _ = RegisterClassW(&Wc);
			let Hwnd = CreateWindowExW(
				Default::default(),
				PCWSTR(Cls.as_ptr()),
				PCWSTR(Cls.as_ptr()),
				WS_OVERLAPPEDWINDOW,
				0,
				0,
				400,
				300,
				None,
				None,
				Some(Hinst.into()),
				None,
			)
			.expect("test window");
			let (Tx, Rx) = mpsc::channel();
			let handle = attach(
				Hwnd.0 as isize,
				PickerUiaConfig {
					title: "Save".into(),
					edit_label: "File name:".into(),
					ok_label: "Save".into(),
					cancel_label: "Cancel".into(),
					initial_name: "a.txt".into(),
				},
				move |Cmd| {
					let _ = Tx.send(Cmd);
				},
			)
			.expect("attach");
			let Res = SendMessageW(Hwnd, WM_GETOBJECT, Some(WPARAM(0)), Some(LPARAM(UiaRootObjectId as isize)));
			assert_ne!(Res.0, 0, "WM_GETOBJECT should return a UIA provider");
			drop(handle);
			assert!(matches!(Rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)), "dropping handle must close the command channel");
			let _ = DestroyWindow(Hwnd);
		}

	}
}
