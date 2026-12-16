//! Reading a camera over its own Wi-Fi network.
//!
//! The camera hosts a network, as it does for Canon's phone app. The user
//! joins it, puts the camera in "Remote control (EOS Utility)" and presses
//! Connect. Then, and only then, this module makes one connection, to the
//! device that runs the Wi-Fi the computer is on ([`host`]), and speaks PTP/IP
//! with it ([`ptpip`]). No discovery, no scan, no name lookup, no listening.
//!
//! The same [`Operation`](crate::ptp::Operation) allowlist as over USB is the
//! only thing that can be sent. What Wi-Fi adds is the handshake, and one
//! trace on the camera: pairing makes it remember a computer named "RCount",
//! which the user approves there and can delete there.
//!
//! Tested on an EOS R5, firmware 2.2.1 (16 Dec 2026).

mod host;
mod ptpip;

use crate::transport::{Session, TransportError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The worker's id for "the camera on the current Wi-Fi". Never in a camera list.
pub const CAMERA_ID: &str = "wifi";

const ID_FILE: &str = "wifi-id";

/// What outlives one connection: the id a camera pairs with, and the Cancel button.
#[derive(Default)]
pub struct Wifi {
    client: Mutex<Option<[u8; 16]>>,
    cancel: AtomicBool,
}

impl Wifi {
    /// Loads or creates the 16 random bytes by which a paired camera knows
    /// this copy of RCount. They say nothing about the computer or its user,
    /// and go to the camera only. If they cannot be saved, the camera will ask
    /// for approval again next time; the reading itself still works.
    pub fn prepare(&self, dir: Option<&Path>) -> Result<(), TransportError> {
        self.cancel.store(false, Ordering::SeqCst);
        let mut client = self.client.lock().unwrap_or_else(|e| e.into_inner());
        if client.is_some() {
            return Ok(());
        }
        let file = dir.map(|d| d.join(ID_FILE));
        if let Some(id) = file.as_deref().and_then(load_id) {
            *client = Some(id);
            return Ok(());
        }
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|_| TransportError::Os("no random numbers are available".into()))?;
        if let (Some(dir), Some(file)) = (dir, file) {
            let text: String = id.iter().map(|b| format!("{b:02x}")).collect();
            let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(file, text));
        }
        *client = Some(id);
        Ok(())
    }

    /// Gives up waiting for the camera. Once the camera has accepted, the
    /// reading takes a moment and is left to finish and tidy up.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn open(&self) -> Result<Box<dyn Session>, TransportError> {
        let client = self.client.lock().unwrap_or_else(|e| e.into_inner()).ok_or(TransportError::NoCamera)?;
        let camera = host::current().ok_or(TransportError::NoWifi)?;
        Ok(Box::new(ptpip::connect((camera, ptpip::PORT).into(), &client, &self.cancel, &ptpip::Limits::default())?))
    }
}

fn load_id(file: &Path) -> Option<[u8; 16]> {
    let text = std::fs::read_to_string(file).ok()?;
    let text = text.trim();
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    let mut id = [0u8; 16];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_kept_between_runs_and_replaced_when_damaged() {
        let dir = std::env::temp_dir().join(format!("rcount-wifi-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = || {
            let w = Wifi::default();
            w.prepare(Some(&dir)).unwrap();
            let id = w.client.lock().unwrap().unwrap();
            id
        };
        let first = id();
        assert_ne!(first, [0; 16]);
        assert_eq!(id(), first);
        for damaged in ["", "xyz", "é".repeat(16).as_str(), "zz".repeat(16).as_str()] {
            std::fs::write(dir.join(ID_FILE), damaged).unwrap();
            assert_ne!(id(), first);
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // Nowhere to save: still usable, for this run.
        let w = Wifi::default();
        w.prepare(None).unwrap();
        assert!(w.client.lock().unwrap().is_some());
    }

    #[test]
    fn preparing_clears_an_earlier_cancel() {
        let w = Wifi::default();
        w.cancel();
        w.prepare(None).unwrap();
        assert!(!w.cancel.load(Ordering::SeqCst));
    }
}
