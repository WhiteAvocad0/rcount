//! Per-OS PTP transports. Each one only sends an [`Operation`] (no data-out
//! phase exists in that type) and returns the reply code and data.
//!
//! - macOS: ImageCaptureCore `requestSendPTPCommand` (macos.rs)
//! - Windows: WPD MTP-extension commands (windows.rs)
//!
//! No driver replacement, no libusb claim, no other camera access.

use crate::ptp::{Operation, Reply};
use serde::Serialize;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[derive(Debug, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum TransportError {
    #[error("no Canon camera is connected over USB")]
    NoCamera,
    #[error("the camera is busy or in use by another app: {0}")]
    Busy(String),
    #[error("the camera was disconnected")]
    Disconnected,
    #[error("the camera did not answer in time")]
    Timeout,
    #[error("this computer's camera system refused the request: {0}")]
    Os(String),
    #[error("not available on this platform")]
    Unsupported,
    // Wi-Fi only (wifi/).
    #[error("this computer is not on a Wi-Fi network that could be a camera's")]
    NoWifi,
    #[error("the device that runs this Wi-Fi did not answer")]
    NoAnswer,
    #[error("the device that runs this Wi-Fi is not waiting for a computer")]
    NotWaiting,
    #[error("the system did not let RCount use the local network")]
    Blocked,
    #[error("nobody pressed OK on the camera in time")]
    NotApproved,
    #[error("the camera refused this computer")]
    Refused,
    #[error("cancelled")]
    Cancelled,
    #[error("the camera sent something unexpected: {0}")]
    Protocol(String),
}

/// A camera the OS reports as connected (before any session is opened).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Opaque, per-OS identifier used to open the camera.
    pub id: String,
    pub name: String,
    pub usb_vendor_id: Option<u16>,
    pub usb_product_id: Option<u16>,
}

/// An open PTP session. Dropping it must close the session.
pub trait Session {
    fn send(&mut self, op: &Operation) -> Result<Reply, TransportError>;
}

pub const CANON_USB_VENDOR: u16 = 0x04a9;

/// Canon cameras currently connected.
pub fn list() -> Result<Vec<Candidate>, TransportError> {
    #[cfg(target_os = "macos")]
    return macos::list();
    #[cfg(windows)]
    return windows::list();
    #[allow(unreachable_code)]
    Err(TransportError::Unsupported)
}

/// Opens a PTP session with one camera from [`list`].
pub fn open(id: &str) -> Result<Box<dyn Session>, TransportError> {
    #[cfg(target_os = "macos")]
    return macos::open(id);
    #[cfg(windows)]
    return windows::open(id);
    #[allow(unreachable_code)]
    {
        let _ = id;
        Err(TransportError::Unsupported)
    }
}
