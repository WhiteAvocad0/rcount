//! Windows transport: Windows Portable Devices (WPD) through the inbox MTP
//! driver. No driver replacement, so EOS Utility and Explorer keep working.
//!
//! Every [`Operation`] goes through WPD's MTP-extension commands:
//!
//! - no data phase: `WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE`
//! - data from the camera: `..._WITH_DATA_TO_READ`, then `..._READ_DATA`, then
//!   `..._END_DATA_TRANSFER`
//!
//! The `..._WITH_DATA_TO_WRITE` command is never used: nothing here can send a
//! data-out phase to the camera.
//!
//! The photo route (GetStorageIDs, GetObjectHandles, GetObjectInfo,
//! GetPartialObject) uses the same pass-through rather than WPD's content API
//! (`IPortableDeviceContent` / `IPortableDeviceResources`). The inbox MTP
//! driver forwards the operation code it is given and other camera tools send
//! standard 0x10xx operations this way; this transport already depends on
//! that for GetDeviceInfo (0x1001). One route keeps the allowlist, the
//! operation log and the read caps identical on both systems. FIRST TEST: if
//! Windows refuses 0x1004-0x101B here, the photo lookup reports it and the
//! counters are still shown; the content API would then be the fallback.
//!
//! Not yet run against a real camera. Open questions for the first test are
//! marked `FIRST TEST` below.

use super::{Candidate, Session, TransportError, CANON_USB_VENDOR};
use crate::ptp::{op, DataPhase, Operation, Reply, MAX_REPLY_BYTES};
use std::hash::{BuildHasher, RandomState};
use std::sync::OnceLock;
use windows::core::{Error, GUID, HRESULT, HSTRING, PWSTR};
use windows::Win32::Devices::PortableDevices::{
    IPortableDevice, IPortableDeviceManager, IPortableDevicePropVariantCollection, IPortableDeviceValues,
    PortableDeviceFTM, PortableDeviceManager, PortableDevicePropVariantCollection, PortableDeviceValues,
    WPD_CLIENT_DESIRED_ACCESS, WPD_CLIENT_MAJOR_VERSION, WPD_CLIENT_MINOR_VERSION, WPD_CLIENT_NAME,
    WPD_CLIENT_REVISION, WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER,
    WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE, WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ,
    WPD_COMMAND_MTP_EXT_READ_DATA, WPD_PROPERTY_COMMON_COMMAND_CATEGORY, WPD_PROPERTY_COMMON_COMMAND_ID,
    WPD_PROPERTY_COMMON_HRESULT, WPD_PROPERTY_MTP_EXT_OPERATION_CODE, WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS,
    WPD_PROPERTY_MTP_EXT_RESPONSE_CODE, WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, WPD_PROPERTY_MTP_EXT_TRANSFER_DATA,
    WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ, WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ,
    WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE,
};
use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

/// Bytes asked from the driver per `READ_DATA` call.
const READ_CHUNK: usize = 64 * 1024;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const SECURITY_IMPERSONATION: u32 = 0x0002_0000;

// HRESULTs (mostly HRESULT_FROM_WIN32) the MTP driver is known to surface.
const E_ACCESSDENIED: u32 = 0x8007_0005;
const E_FILE_NOT_FOUND: u32 = 0x8007_0002;
const E_NOT_READY: u32 = 0x8007_0015;
const E_SHARING_VIOLATION: u32 = 0x8007_0020;
const E_DEV_NOT_EXIST: u32 = 0x8007_0037;
const E_SEM_TIMEOUT: u32 = 0x8007_0079;
const E_BUSY: u32 = 0x8007_00AA;
const E_NO_SUCH_DEVICE: u32 = 0x8007_01B1;
const E_DEVICE_NOT_CONNECTED: u32 = 0x8007_048F;
const E_TIMEOUT: u32 = 0x8007_05B4;
const E_WPD_DEVICE_NOT_OPEN: u32 = 0x802A_0002;

/// COM for the current thread. `count::read` runs on a pool thread, so every
/// entry point initializes COM itself and balances it on drop.
struct Com {
    uninit: bool,
}

impl Com {
    fn init() -> Result<Self, TransportError> {
        // SAFETY: plain COM initialization for this thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self { uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            // The thread already runs COM in another apartment: usable, not ours to undo.
            Ok(Self { uninit: false })
        } else {
            Err(TransportError::Os(format!("COM could not start ({})", describe(&Error::from(hr)))))
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: balances the successful CoInitializeEx above, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn describe(e: &Error) -> String {
    let msg = e.message();
    let msg = msg.trim();
    if msg.is_empty() {
        format!("0x{:08X}", e.code().0 as u32)
    } else {
        format!("0x{:08X}: {msg}", e.code().0 as u32)
    }
}

fn map_error(stage: &str, e: &Error) -> TransportError {
    match e.code().0 as u32 {
        E_TIMEOUT | E_SEM_TIMEOUT => TransportError::Timeout,
        E_BUSY | E_SHARING_VIOLATION => TransportError::Busy(format!("{stage} ({})", describe(e))),
        E_DEVICE_NOT_CONNECTED | E_DEV_NOT_EXIST | E_NO_SUCH_DEVICE | E_NOT_READY | E_WPD_DEVICE_NOT_OPEN => {
            TransportError::Disconnected
        }
        _ => TransportError::Os(format!("{stage} ({})", describe(e))),
    }
}

/// Takes ownership of a COM-allocated wide string.
fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string allocated by COM for the caller.
    unsafe {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

type NameFn = unsafe fn(&IPortableDeviceManager, &HSTRING, PWSTR, *mut u32) -> windows::core::Result<()>;

unsafe fn friendly_name(m: &IPortableDeviceManager, id: &HSTRING, buf: PWSTR, len: *mut u32) -> windows::core::Result<()> {
    m.GetDeviceFriendlyName(id, buf, len)
}
unsafe fn manufacturer(m: &IPortableDeviceManager, id: &HSTRING, buf: PWSTR, len: *mut u32) -> windows::core::Result<()> {
    m.GetDeviceManufacturer(id, buf, len)
}
unsafe fn description(m: &IPortableDeviceManager, id: &HSTRING, buf: PWSTR, len: *mut u32) -> windows::core::Result<()> {
    m.GetDeviceDescription(id, buf, len)
}

/// One of the manager's device strings, or `None` when the driver has none.
fn device_string(m: &IPortableDeviceManager, id: &HSTRING, f: NameFn) -> Option<String> {
    let mut len = 0u32;
    // SAFETY: a null buffer with a zero length asks only for the required length.
    unsafe { f(m, id, PWSTR::null(), &mut len) }.ok()?;
    if len == 0 || len > 4096 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` UTF-16 units, as reported to the call.
    unsafe { f(m, id, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Reads `vid_XXXX` / `pid_XXXX` out of a PnP device id.
fn usb_id(pnp_id: &str, tag: &str) -> Option<u16> {
    let lower = pnp_id.to_ascii_lowercase();
    let at = lower.find(tag)? + tag.len();
    u16::from_str_radix(lower.get(at..at + 4)?, 16).ok()
}

fn is_canon(pnp_id: &str, maker: Option<&str>) -> bool {
    usb_id(pnp_id, "vid_") == Some(CANON_USB_VENDOR)
        || maker.is_some_and(|m| m.trim_start().to_ascii_lowercase().starts_with("canon"))
}

/// The id handed to the UI for one PnP device path. A USB device path embeds
/// the device's serial number when it has one, so the path itself stays in
/// this module: the UI gets a hash keyed with a per-process random value,
/// which [`open`] matches against the devices Windows currently lists. It is
/// stable until the app quits and means nothing outside this process.
fn token(pnp_id: &str) -> String {
    static KEY: OnceLock<RandomState> = OnceLock::new();
    format!("{:016x}", KEY.get_or_init(RandomState::new).hash_one(pnp_id.to_ascii_lowercase()))
}

fn manager() -> Result<IPortableDeviceManager, TransportError> {
    // SAFETY: COM is initialized on this thread by the caller's `Com` guard.
    unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| map_error("Windows Portable Devices is not available", &e))
}

fn pnp_ids(m: &IPortableDeviceManager) -> Result<Vec<String>, TransportError> {
    let fail = |e: Error| map_error("listing portable devices failed", &e);
    // SAFETY: plain COM calls; the id array is sized from the count the manager
    // reports and every returned string is freed by `take_string`.
    unsafe {
        // Best effort: without it a camera plugged in after the first call can be missed.
        let _ = m.RefreshDeviceList();
        let mut count = 0u32;
        m.GetDevices(std::ptr::null_mut(), &mut count).map_err(fail)?;
        if count == 0 {
            return Ok(vec![]);
        }
        let mut raw = vec![PWSTR::null(); count as usize];
        let mut got = count;
        m.GetDevices(raw.as_mut_ptr(), &mut got).map_err(fail)?;
        Ok(raw.into_iter().take(got as usize).map(take_string).filter(|s| !s.is_empty()).collect())
    }
}

pub fn list() -> Result<Vec<Candidate>, TransportError> {
    let _com = Com::init()?;
    let m = manager()?;
    let mut out = vec![];
    for id in pnp_ids(&m)? {
        let wide = HSTRING::from(id.as_str());
        let maker = device_string(&m, &wide, manufacturer);
        if !is_canon(&id, maker.as_deref()) {
            continue;
        }
        let name = device_string(&m, &wide, friendly_name)
            .or_else(|| device_string(&m, &wide, description))
            .unwrap_or_else(|| "Canon camera".to_string());
        out.push(Candidate { usb_vendor_id: usb_id(&id, "vid_"), usb_product_id: usb_id(&id, "pid_"), id: token(&id), name });
    }
    Ok(out)
}

pub fn open(id: &str) -> Result<Box<dyn Session>, TransportError> {
    let com = Com::init()?;
    // Only a Canon camera the OS currently reports may be opened; `id` is a
    // token from `list`, never a device path chosen by the caller.
    let pnp_id = {
        let m = manager()?;
        let pnp_id = pnp_ids(&m)?.into_iter().find(|p| token(p) == id).ok_or(TransportError::NoCamera)?;
        if !is_canon(&pnp_id, device_string(&m, &HSTRING::from(pnp_id.as_str()), manufacturer).as_deref()) {
            return Err(TransportError::NoCamera);
        }
        pnp_id
    };
    let device = connect(&pnp_id, GENERIC_READ)?;
    Ok(Box::new(WpdSession { device, id: pnp_id, write_access: false, _com: com }))
}

fn values() -> windows::core::Result<IPortableDeviceValues> {
    // SAFETY: COM is initialized on this thread by the session's `Com` guard.
    unsafe { CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER) }
}

/// Opens the WPD device with the given access mask.
fn connect(id: &str, access: u32) -> Result<IPortableDevice, TransportError> {
    let opened = (|| -> windows::core::Result<IPortableDevice> {
        // SAFETY: plain COM calls on objects created here; keys are static.
        unsafe {
            let info = values()?;
            info.SetStringValue(&WPD_CLIENT_NAME, &HSTRING::from("RCount Desktop"))?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MAJOR_VERSION, 0)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_MINOR_VERSION, 1)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_REVISION, 0)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE, SECURITY_IMPERSONATION)?;
            info.SetUnsignedIntegerValue(&WPD_CLIENT_DESIRED_ACCESS, access)?;
            let device: IPortableDevice = CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER)?;
            device.Open(&HSTRING::from(id), &info)?;
            Ok(device)
        }
    })();
    opened.map_err(|e| match e.code().0 as u32 {
        E_FILE_NOT_FOUND | E_DEVICE_NOT_CONNECTED | E_DEV_NOT_EXIST | E_NO_SUCH_DEVICE => TransportError::NoCamera,
        E_ACCESSDENIED => TransportError::Busy(format!("Windows refused to open the camera ({})", describe(&e))),
        _ => map_error("opening the camera failed", &e),
    })
}

struct WpdSession {
    // Declared before `_com` so the device is released before COM is torn down.
    device: IPortableDevice,
    /// PnP device path, for reopening. Never shown or returned.
    id: String,
    /// Set once the WPD handle had to be reopened with GENERIC_WRITE (see `send`).
    write_access: bool,
    _com: Com,
}

impl WpdSession {
    /// Sends one WPD command and returns its results, failing on either the
    /// call's own HRESULT or the driver's `WPD_PROPERTY_COMMON_HRESULT`.
    fn command(&self, key: &PROPERTYKEY, fill: impl FnOnce(&IPortableDeviceValues) -> windows::core::Result<()>) -> windows::core::Result<IPortableDeviceValues> {
        // SAFETY: plain COM calls; `key` and the WPD property keys are static.
        unsafe {
            let params = values()?;
            params.SetGuidValue(&WPD_PROPERTY_COMMON_COMMAND_CATEGORY, &key.fmtid as *const GUID)?;
            params.SetUnsignedIntegerValue(&WPD_PROPERTY_COMMON_COMMAND_ID, key.pid)?;
            fill(&params)?;
            let results = self.device.SendCommand(0, &params)?;
            let hr: HRESULT = results.GetErrorValue(&WPD_PROPERTY_COMMON_HRESULT)?;
            hr.ok()?;
            Ok(results)
        }
    }

    fn operation_params(op: &Operation, params: &IPortableDeviceValues) -> windows::core::Result<()> {
        // SAFETY: plain COM calls; each PROPVARIANT outlives the Add that copies it.
        unsafe {
            let list: IPortableDevicePropVariantCollection =
                CoCreateInstance(&PortableDevicePropVariantCollection, None, CLSCTX_INPROC_SERVER)?;
            for p in op.params() {
                let v = PROPVARIANT::from(*p);
                list.Add(&v)?;
            }
            params.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_OPERATION_CODE, u32::from(op.code()))?;
            params.SetIPortableDevicePropVariantCollectionValue(&WPD_PROPERTY_MTP_EXT_OPERATION_PARAMS, &list)
        }
    }

    fn response_code(results: &IPortableDeviceValues) -> windows::core::Result<u16> {
        // SAFETY: plain COM call with a static key.
        let code = unsafe { results.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_RESPONSE_CODE) }?;
        Ok(code as u16)
    }

    fn without_data(&self, op: &Operation) -> windows::core::Result<Reply> {
        let results =
            self.command(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITHOUT_DATA_PHASE, |p| Self::operation_params(op, p))?;
        Ok(Reply { code: Self::response_code(&results)?, data: vec![] })
    }

    fn with_data_in(&self, op: &Operation) -> Result<Reply, Fail> {
        let fail = |stage: &str, e: Error| map_error(&format!("{} {stage}", op.name()), &e);
        let started = self
            .command(&WPD_COMMAND_MTP_EXT_EXECUTE_COMMAND_WITH_DATA_TO_READ, |p| Self::operation_params(op, p))
            .map_err(Fail::Start)?;
        // SAFETY: plain COM calls with static keys; the context string is freed by `take_string`.
        let (context, total) = unsafe {
            let context = started
                .GetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT)
                .map(take_string)
                .map_err(|e| Fail::Other(fail("returned no transfer context", e)))?;
            // Documented as VT_UI4; accept VT_UI8 as well.
            let total = started
                .GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE)
                .map(u64::from)
                .or_else(|_| started.GetUnsignedLargeIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_TOTAL_DATA_SIZE));
            (HSTRING::from(context), total)
        };

        let data = match total {
            Err(e) => Err(fail("returned no data size", e)),
            Ok(n) if n > MAX_REPLY_BYTES as u64 => Err(TransportError::Os(format!(
                "{} announced {n} bytes, more than the {MAX_REPLY_BYTES}-byte limit",
                op.name()
            ))),
            Ok(n) => self.read_all(&context, n as usize).map_err(|e| fail("data read failed", e)),
        };
        // Always end the transfer so the driver releases its context, even after a failure.
        let ended = self.command(&WPD_COMMAND_MTP_EXT_END_DATA_TRANSFER, |p| {
            // SAFETY: plain COM call with a static key.
            unsafe { p.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, &context) }
        });
        let data = data.map_err(Fail::Other)?;
        let ended = ended.map_err(|e| Fail::Other(fail("could not finish its data transfer", e)))?;
        let code = Self::response_code(&ended).map_err(|e| Fail::Other(fail("returned no response code", e)))?;
        Ok(Reply { code, data })
    }

    fn read_all(&self, context: &HSTRING, total: usize) -> windows::core::Result<Vec<u8>> {
        let mut data = Vec::with_capacity(total);
        while data.len() < total {
            let want = (total - data.len()).min(READ_CHUNK);
            let scratch = vec![0u8; want];
            let results = self.command(&WPD_COMMAND_MTP_EXT_READ_DATA, |p| {
                // SAFETY: plain COM calls with static keys; `scratch` is copied by the call.
                unsafe {
                    p.SetStringValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_CONTEXT, context)?;
                    p.SetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_TO_READ, want as u32)?;
                    p.SetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &scratch)
                }
            })?;
            // SAFETY: GetBufferValue hands back a COM allocation of `len` bytes,
            // copied (bounded by `want`) and freed here.
            let got = unsafe {
                let read = results.GetUnsignedIntegerValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_NUM_BYTES_READ)? as usize;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                results.GetBufferValue(&WPD_PROPERTY_MTP_EXT_TRANSFER_DATA, &mut ptr, &mut len)?;
                let n = read.min(len as usize).min(want);
                if !ptr.is_null() {
                    data.extend_from_slice(std::slice::from_raw_parts(ptr, n));
                    CoTaskMemFree(Some(ptr as *const _));
                }
                if ptr.is_null() { 0 } else { n }
            };
            if got == 0 {
                break; // Short data phase: return what arrived, the parsers bounds-check.
            }
        }
        Ok(data)
    }

    /// Runs one operation on the current handle.
    fn execute(&self, op: &Operation, data_in: bool) -> Result<Reply, Fail> {
        if data_in {
            self.with_data_in(op)
        } else {
            self.without_data(op).map_err(Fail::Start)
        }
    }

    fn start_error(op: &Operation, e: &Error) -> TransportError {
        match map_error(&format!("{} was not sent", op.name()), e) {
            // FIRST TEST: WPD's MTP-extension channel may refuse standard
            // operations such as GetDeviceInfo (0x1001). RCount does not rebuild
            // DeviceInfo from WPD properties behind the user's back; say so.
            TransportError::Os(detail) if op.code() == op::GET_DEVICE_INFO => TransportError::Os(format!(
                "Windows did not pass the standard GetDeviceInfo request (0x1001) to the camera through \
                 its MTP extension channel, so RCount cannot identify the camera on this system: {detail}"
            )),
            other => other,
        }
    }
}

/// Why one operation failed on the current handle.
enum Fail {
    /// The initiating command was refused before anything reached the camera.
    Start(Error),
    Other(TransportError),
}

impl Session for WpdSession {
    fn send(&mut self, op: &Operation) -> Result<Reply, TransportError> {
        // The direction is fixed by the constructor that built the operation
        // (ptp/mod.rs); it has no data-out variant.
        let data_in = match op.data() {
            DataPhase::In => true,
            DataPhase::None => false,
        };
        let first = match self.execute(op, data_in) {
            Ok(reply) => return Ok(reply),
            Err(Fail::Other(e)) => return Err(e),
            Err(Fail::Start(e)) => e,
        };
        // FIRST TEST: the handle is opened with GENERIC_READ. If WPD's access
        // check rejects MTP-extension commands on a read-only handle, reopen
        // once with GENERIC_READ | GENERIC_WRITE and resend. The denied command
        // never reached the camera, and the wider mask is only WPD's handle
        // access: this transport still has no way to send a data-out phase.
        if first.code().0 as u32 == E_ACCESSDENIED && !self.write_access {
            let device = connect(&self.id, GENERIC_READ | GENERIC_WRITE)?;
            // SAFETY: closing the handle this session opened; it is replaced right after.
            let _ = unsafe { self.device.Close() };
            self.device = device;
            self.write_access = true;
            return match self.execute(op, data_in) {
                Ok(reply) => Ok(reply),
                Err(Fail::Other(e)) => Err(e),
                Err(Fail::Start(e)) => Err(Self::start_error(op, &e)),
            };
        }
        Err(Self::start_error(op, &first))
    }
}

impl Drop for WpdSession {
    fn drop(&mut self) {
        // SAFETY: closes the handle this session opened; COM is still initialized
        // because `_com` is dropped after this runs.
        let _ = unsafe { self.device.Close() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R5: &str = r"\\?\usb#vid_04a9&pid_32f4#0000000003817#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";

    #[test]
    fn reads_usb_ids_from_a_pnp_id() {
        assert_eq!(usb_id(R5, "vid_"), Some(0x04a9));
        assert_eq!(usb_id(R5, "pid_"), Some(0x32f4));
        assert_eq!(usb_id(&R5.to_uppercase(), "vid_"), Some(0x04a9));
        assert_eq!(usb_id(r"\\?\swd#wpdbusenum#disk", "vid_"), None);
        assert_eq!(usb_id("usb#vid_04", "vid_"), None);
    }

    #[test]
    fn filters_canon_by_vendor_id_or_manufacturer() {
        assert!(is_canon(R5, None));
        assert!(is_canon(r"\\?\swd#something", Some("Canon Inc.")));
        assert!(!is_canon(r"\\?\usb#vid_054c&pid_0000#x", Some("Sony")));
        assert!(!is_canon(r"\\?\usb#vid_054c&pid_0000#x", None));
    }

    #[test]
    fn the_ui_id_hides_the_device_path() {
        let id = token(R5);
        assert_eq!(id.len(), 16);
        assert!(!id.contains("3817") && !R5.contains(&id));
        // Stable within the process, whatever the path's letter case.
        assert_eq!(id, token(&R5.to_uppercase()));
        assert_ne!(id, token(&R5.replace("3817", "3818")));
    }

    #[test]
    fn maps_driver_errors() {
        let e = |c: u32| Error::from(HRESULT(c as i32));
        assert!(matches!(map_error("x", &e(E_TIMEOUT)), TransportError::Timeout));
        assert!(matches!(map_error("x", &e(E_BUSY)), TransportError::Busy(_)));
        assert!(matches!(map_error("x", &e(E_DEVICE_NOT_CONNECTED)), TransportError::Disconnected));
        assert!(matches!(map_error("x", &e(0x8000_4005)), TransportError::Os(_)));
    }
}
