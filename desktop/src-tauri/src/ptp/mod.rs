//! Read-only PTP vocabulary for Canon cameras.
//!
//! The only way to build an [`Operation`] is through the constructors below, so
//! the allowlist is enforced by the type system: no other opcode, and no
//! data-out phase, can reach a transport.

pub mod device_info;
pub mod eos;

/// PTP response code "OK".
pub const RC_OK: u16 = 0x2001;

pub mod op {
    pub const GET_DEVICE_INFO: u16 = 0x1001;
    pub const OPEN_SESSION: u16 = 0x1002;
    pub const CLOSE_SESSION: u16 = 0x1003;
    pub const EOS_GET_DEVICE_INFO_EX: u16 = 0x9108;
    pub const EOS_SET_REMOTE_MODE: u16 = 0x9114;
    pub const EOS_SET_EVENT_MODE: u16 = 0x9115;
    pub const EOS_GET_EVENT: u16 = 0x9116;
    pub const EOS_REQUEST_DEVICE_PROP_VALUE: u16 = 0x9127;
}

pub mod prop {
    /// DIGIC 4/5 DSLRs: exact shutter count (UINT32).
    pub const SHUTTER_COUNTER: u32 = 0xD1AC;
    /// EOS R generation: shutter/release counters (16 bytes on an R8).
    pub const SHUTTER_RELEASE_COUNTER: u32 = 0xD167;
}

/// Properties RCount may ask the camera to report. Nothing else.
const READABLE_PROPS: [u32; 2] = [prop::SHUTTER_COUNTER, prop::SHUTTER_RELEASE_COUNTER];

/// A PTP operation with no data-out phase. Fields are private: build one with
/// the constructors, which are the complete allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    code: u16,
    params: Vec<u32>,
}

impl Operation {
    pub fn code(&self) -> u16 {
        self.code
    }
    pub fn params(&self) -> &[u32] {
        &self.params
    }
    pub fn name(&self) -> &'static str {
        match self.code {
            op::GET_DEVICE_INFO => "GetDeviceInfo",
            op::EOS_GET_DEVICE_INFO_EX => "EOS GetDeviceInfoEx",
            op::EOS_SET_REMOTE_MODE => "EOS SetRemoteMode",
            op::EOS_SET_EVENT_MODE => "EOS SetEventMode",
            op::EOS_GET_EVENT => "EOS GetEvent",
            op::EOS_REQUEST_DEVICE_PROP_VALUE => "EOS RequestDevicePropValue",
            _ => "unknown",
        }
    }

    pub fn get_device_info() -> Self {
        Self { code: op::GET_DEVICE_INFO, params: vec![] }
    }
    pub fn eos_get_device_info_ex() -> Self {
        Self { code: op::EOS_GET_DEVICE_INFO_EX, params: vec![] }
    }
    pub fn eos_set_event_mode(on: bool) -> Self {
        Self { code: op::EOS_SET_EVENT_MODE, params: vec![on as u32] }
    }
    pub fn eos_set_remote_mode(on: bool) -> Self {
        Self { code: op::EOS_SET_REMOTE_MODE, params: vec![on as u32] }
    }
    pub fn eos_get_event() -> Self {
        Self { code: op::EOS_GET_EVENT, params: vec![] }
    }
    /// Asks the camera to push one allowlisted property into the event queue.
    pub fn eos_request_prop(code: u32) -> Option<Self> {
        READABLE_PROPS
            .contains(&code)
            .then(|| Self { code: op::EOS_REQUEST_DEVICE_PROP_VALUE, params: vec![code] })
    }

    /// PTP/USB command container (transaction id left 0 for the OS stack to fill).
    pub fn to_container(&self) -> Vec<u8> {
        let mut d = Vec::with_capacity(12 + 4 * self.params.len());
        d.extend_from_slice(&((12 + 4 * self.params.len()) as u32).to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&self.code.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        for p in &self.params {
            d.extend_from_slice(&p.to_le_bytes());
        }
        d
    }
}

/// What a transport returns for one operation.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub code: u16,
    pub data: Vec<u8>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        self.code == RC_OK
    }
}

/// Little-endian cursor over a PTP dataset. Every read is bounds-checked.
pub struct Cursor<'a> {
    b: &'a [u8],
    pub pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }
    pub fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }
    pub fn u16(&mut self) -> Option<u16> {
        let s = self.b.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes([s[0], s[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        let s = self.b.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    pub fn u16_array(&mut self) -> Option<Vec<u16>> {
        let n = self.u32()? as usize;
        if n > self.remaining() / 2 {
            return None;
        }
        (0..n).map(|_| self.u16()).collect()
    }
    /// PTP string: u8 count of UTF-16 units including the terminator.
    pub fn string(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        if n == 0 {
            return Some(String::new());
        }
        let units: Option<Vec<u16>> = (0..n).map(|_| self.u16()).collect();
        let units = units?;
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_refuses_other_properties() {
        assert!(Operation::eos_request_prop(prop::SHUTTER_RELEASE_COUNTER).is_some());
        assert!(Operation::eos_request_prop(0xD101).is_none());
    }

    #[test]
    fn container_layout() {
        let c = Operation::eos_set_event_mode(true).to_container();
        assert_eq!(c, vec![16, 0, 0, 0, 1, 0, 0x15, 0x91, 0, 0, 0, 0, 1, 0, 0, 0]);
    }
}
