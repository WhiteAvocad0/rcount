//! Read-only PTP vocabulary for Canon cameras.
//!
//! The only way to build an [`Operation`] is through the constructors below, so
//! the allowlist is enforced by the type system: no other opcode, and no
//! data-out phase, can reach a transport. Each constructor also fixes the
//! operation's data direction ([`DataPhase`]), which has no "out" variant;
//! transports read it from here instead of keeping their own opcode tables.

pub mod device_info;
pub mod eos;
pub mod object_info;

/// PTP response code "OK".
pub const RC_OK: u16 = 0x2001;

pub mod op {
    pub const GET_DEVICE_INFO: u16 = 0x1001;
    pub const OPEN_SESSION: u16 = 0x1002;
    pub const CLOSE_SESSION: u16 = 0x1003;
    pub const GET_STORAGE_IDS: u16 = 0x1004;
    pub const GET_OBJECT_HANDLES: u16 = 0x1007;
    pub const GET_OBJECT_INFO: u16 = 0x1008;
    pub const GET_PARTIAL_OBJECT: u16 = 0x101B;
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

/// Most bytes one GetPartialObject may ask for. Larger ranges are read in
/// several operations, so one reply stays small for every transport.
pub const MAX_PARTIAL_BYTES: u32 = 1 << 20;

/// Whether the camera answers an operation with data. There is deliberately
/// no variant for data sent *to* the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataPhase {
    None,
    In,
}

/// A PTP operation with no data-out phase. Fields are private: build one with
/// the constructors, which are the complete allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    code: u16,
    params: Vec<u32>,
    name: &'static str,
    data: DataPhase,
}

impl Operation {
    pub fn code(&self) -> u16 {
        self.code
    }
    pub fn params(&self) -> &[u32] {
        &self.params
    }
    pub fn name(&self) -> &'static str {
        self.name
    }
    /// The data direction, fixed by the constructor that built this operation.
    pub fn data(&self) -> DataPhase {
        self.data
    }

    pub fn get_device_info() -> Self {
        Self { code: op::GET_DEVICE_INFO, params: vec![], name: "GetDeviceInfo", data: DataPhase::In }
    }
    /// Lists the camera's storages (card slots).
    pub fn get_storage_ids() -> Self {
        Self { code: op::GET_STORAGE_IDS, params: vec![], name: "GetStorageIDs", data: DataPhase::In }
    }
    /// Lists every object handle on one storage: any format (0), the whole
    /// folder tree (parent 0). PIMA 15740 defines parent 0xFFFFFFFF as "only
    /// the objects in the root", which on a camera card is just `DCIM`.
    pub fn get_object_handles(storage: u32) -> Self {
        Self { code: op::GET_OBJECT_HANDLES, params: vec![storage, 0, 0], name: "GetObjectHandles", data: DataPhase::In }
    }
    /// Reads one object's description (name, size, dates). Not its contents.
    pub fn get_object_info(handle: u32) -> Self {
        Self { code: op::GET_OBJECT_INFO, params: vec![handle], name: "GetObjectInfo", data: DataPhase::In }
    }
    /// Reads up to `max` bytes (capped at [`MAX_PARTIAL_BYTES`]) of one object
    /// starting at `offset`.
    pub fn get_partial_object(handle: u32, offset: u32, max: u32) -> Self {
        Self {
            code: op::GET_PARTIAL_OBJECT,
            params: vec![handle, offset, max.min(MAX_PARTIAL_BYTES)],
            name: "GetPartialObject",
            data: DataPhase::In,
        }
    }
    pub fn eos_get_device_info_ex() -> Self {
        Self { code: op::EOS_GET_DEVICE_INFO_EX, params: vec![], name: "EOS GetDeviceInfoEx", data: DataPhase::In }
    }
    pub fn eos_set_event_mode(on: bool) -> Self {
        Self { code: op::EOS_SET_EVENT_MODE, params: vec![on as u32], name: "EOS SetEventMode", data: DataPhase::None }
    }
    pub fn eos_set_remote_mode(on: bool) -> Self {
        Self { code: op::EOS_SET_REMOTE_MODE, params: vec![on as u32], name: "EOS SetRemoteMode", data: DataPhase::None }
    }
    pub fn eos_get_event() -> Self {
        Self { code: op::EOS_GET_EVENT, params: vec![], name: "EOS GetEvent", data: DataPhase::In }
    }
    /// Asks the camera to push one allowlisted property into the event queue.
    pub fn eos_request_prop(code: u32) -> Option<Self> {
        READABLE_PROPS.contains(&code).then(|| Self {
            code: op::EOS_REQUEST_DEVICE_PROP_VALUE,
            params: vec![code],
            name: "EOS RequestDevicePropValue",
            data: DataPhase::None,
        })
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
    pub fn u32_array(&mut self) -> Option<Vec<u32>> {
        let n = self.u32()? as usize;
        if n > self.remaining() / 4 {
            return None;
        }
        (0..n).map(|_| self.u32()).collect()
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

    /// One of everything the constructors can build.
    fn every_operation() -> Vec<Operation> {
        vec![
            Operation::get_device_info(),
            Operation::get_storage_ids(),
            Operation::get_object_handles(0x0001_0001),
            Operation::get_object_info(7),
            Operation::get_partial_object(7, 0, 4096),
            Operation::eos_get_device_info_ex(),
            Operation::eos_set_event_mode(true),
            Operation::eos_set_event_mode(false),
            Operation::eos_set_remote_mode(true),
            Operation::eos_set_remote_mode(false),
            Operation::eos_get_event(),
            Operation::eos_request_prop(prop::SHUTTER_COUNTER).unwrap(),
            Operation::eos_request_prop(prop::SHUTTER_RELEASE_COUNTER).unwrap(),
        ]
    }

    #[test]
    fn only_allowlisted_opcodes_can_be_built() {
        // (opcode, answers with data). Nothing that writes, deletes, captures,
        // formats or changes protection is in this table, and the constructors
        // cannot produce anything outside it whatever arguments they get.
        const ALLOWED: [(u16, DataPhase); 10] = [
            (0x1001, DataPhase::In),
            (0x1004, DataPhase::In),
            (0x1007, DataPhase::In),
            (0x1008, DataPhase::In),
            (0x101B, DataPhase::In),
            (0x9108, DataPhase::In),
            (0x9114, DataPhase::None),
            (0x9115, DataPhase::None),
            (0x9116, DataPhase::In),
            (0x9127, DataPhase::None),
        ];
        let mut built = every_operation();
        // Hostile arguments still land on the same opcodes.
        built.push(Operation::get_object_handles(u32::MAX));
        built.push(Operation::get_object_info(u32::MAX));
        built.push(Operation::get_partial_object(u32::MAX, u32::MAX, u32::MAX));
        for o in &built {
            assert!(ALLOWED.contains(&(o.code(), o.data())), "{} 0x{:04X}", o.name(), o.code());
            assert_ne!(o.name(), "unknown");
        }
        // GetObject, GetThumb, DeleteObject, SendObjectInfo, SendObject,
        // InitiateCapture, FormatStore, SetObjectProtection, MoveObject,
        // CopyObject, SetDevicePropValue, EOS SetDevicePropValueEx, EOS
        // RemoteRelease, EOS DeleteObject, EOS FormatStore.
        for forbidden in [0x1009u16, 0x100A, 0x100B, 0x100C, 0x100D, 0x100E, 0x100F, 0x1012, 0x1019, 0x101A, 0x1016, 0x9110, 0x910F, 0x9105, 0x9106] {
            assert!(built.iter().all(|o| o.code() != forbidden), "0x{forbidden:04X}");
        }
    }

    #[test]
    fn photo_operations_carry_fixed_parameters() {
        assert_eq!(Operation::get_object_handles(0x0002_0001).params(), [0x0002_0001, 0, 0]);
        assert_eq!(Operation::get_partial_object(9, 128, 64).params(), [9, 128, 64]);
        // One operation never asks for more than MAX_PARTIAL_BYTES.
        assert_eq!(Operation::get_partial_object(9, 0, u32::MAX).params(), [9, 0, MAX_PARTIAL_BYTES]);
        let c = Operation::get_partial_object(0x0102_0304, 0x10, 0x20).to_container();
        assert_eq!(c.len(), 24);
        assert_eq!(&c[..8], [24, 0, 0, 0, 1, 0, 0x1B, 0x10]);
    }

    #[test]
    fn u32_array_is_bounds_checked() {
        assert_eq!(Cursor::new(&[2, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]).u32_array(), Some(vec![1, 2]));
        assert_eq!(Cursor::new(&[0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0]).u32_array(), None);
        assert_eq!(Cursor::new(&[2, 0, 0, 0, 1, 0, 0, 0]).u32_array(), None);
    }

    #[test]
    fn container_layout() {
        let c = Operation::eos_set_event_mode(true).to_container();
        assert_eq!(c, vec![16, 0, 0, 0, 1, 0, 0x15, 0x91, 0, 0, 0, 0, 1, 0, 0, 0]);
    }
}
