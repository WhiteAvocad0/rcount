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

/// Largest data phase a transport accepts for one reply: one full
/// GetPartialObject, or a handle list for a very full card (4 bytes per
/// object). A camera that announces or sends more is refused.
pub const MAX_REPLY_BYTES: usize = MAX_PARTIAL_BYTES as usize;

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
    pos: usize,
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
pub(crate) mod tests {
    use super::*;

    /// Fixed-seed xorshift64* generator for the hostile-input tests.
    pub(crate) struct Noise(pub u64);

    impl Noise {
        pub fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
        /// Up to `max` bytes. Half the time biased towards the values that
        /// steer a parser: zeros, small counts, all-ones lengths.
        pub fn bytes(&mut self, max: usize) -> Vec<u8> {
            let biased = self.next() & 1 == 0;
            (0..self.below(max + 1))
                .map(|_| match (biased, self.below(8)) {
                    (true, 0..=2) => 0,
                    (true, 3) => 0xFF,
                    (true, 4) => self.below(16) as u8,
                    _ => self.next() as u8,
                })
                .collect()
        }
        /// A valid dataset damaged in a few places and possibly cut short.
        pub fn damage(&mut self, valid: &[u8]) -> Vec<u8> {
            let mut d = valid.to_vec();
            for _ in 0..self.below(4) {
                let at = self.below(d.len());
                if let Some(b) = d.get_mut(at) {
                    *b = self.next() as u8;
                }
            }
            if self.next() & 3 == 0 {
                d.truncate(self.below(d.len() + 1));
            }
            d
        }
    }

    /// Every parser of camera data, fed random and damaged input. None may
    /// panic (a panic aborts the release build), read out of bounds, loop
    /// without end, or build something larger than its input allows.
    #[test]
    fn parsers_survive_hostile_input() {
        let mut noise = Noise(0x5EED_CA9E_0BAD_F00D);
        let object = object_info::tests::dataset(0x0002_0001, 0xB108, u32::MAX, "5R5A0421.CR3", "20261203T140509");
        let mut device = vec![100, 0, 11, 0, 0, 0, 100, 0, 0, 0, 0];
        for words in [&[0x1001u16, 0x9115, 0x9116][..], &[], &[0xD167], &[], &[]] {
            device.extend_from_slice(&(words.len() as u32).to_le_bytes());
            words.iter().for_each(|w| device.extend_from_slice(&w.to_le_bytes()));
        }
        for text in ["Canon Inc.", "Canon EOS R5", "3-2.2.1", "0000000003817"] {
            let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            device.push(units.len() as u8);
            units.iter().for_each(|u| device.extend_from_slice(&u.to_le_bytes()));
        }
        assert!(device_info::DeviceInfo::parse(&device).is_some() && object_info::ObjectInfo::parse(&object).is_some());
        let mut events = vec![];
        for (code, value) in [(prop::SHUTTER_COUNTER, 4usize), (prop::SHUTTER_RELEASE_COUNTER, 16)] {
            events.extend_from_slice(&(12 + value as u32).to_le_bytes());
            events.extend_from_slice(&eos::EVENT_PROP_VALUE_CHANGED.to_le_bytes());
            events.extend_from_slice(&code.to_le_bytes());
            events.extend(std::iter::repeat_n(7u8, value));
        }
        events.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0]);
        let handles: Vec<u8> = [3u32, 1, 2, 3].iter().flat_map(|v| v.to_le_bytes()).collect();

        for round in 0..60_000 {
            let data = match round % 5 {
                0 => noise.bytes(600),
                1 => noise.damage(&device),
                2 => noise.damage(&object),
                3 => noise.damage(&events),
                _ => noise.damage(&handles),
            };
            if let Some(info) = device_info::DeviceInfo::parse(&data) {
                assert!(info.operations.len() + info.properties.len() <= data.len() / 2);
                assert!(info.model.len() <= 255 * 3 && info.serial_hint().is_none_or(|h| h.chars().count() == 4));
                let _ = (info.is_canon(), info.supports(op::EOS_GET_EVENT));
            }
            if let Some(info) = object_info::ObjectInfo::parse(&data) {
                assert_eq!(info.capture_key().is_some(), info.captured_iso().is_some());
                assert!(info.captured_iso().is_none_or(|iso| iso.len() == 19));
                let _ = object_info::ImageKind::of(&info.filename, info.format);
            }
            if let Some(list) = object_info::handle_array(&data) {
                assert!(list.len() <= data.len() / 4);
            }
            let values = eos::property_values(&data);
            assert!(values.len() <= data.len() / 12);
            assert!(values.iter().map(|v| v.value.len() + 12).sum::<usize>() <= data.len());
            for v in &values {
                assert_eq!(eos::words(&v.value).len(), v.value.len() / 4);
            }
            let mut cursor = Cursor::new(&data);
            while cursor.remaining() > 0 {
                let before = cursor.remaining();
                let _ = match noise.below(6) {
                    0 => cursor.u8().is_some(),
                    1 => cursor.u16().is_some(),
                    2 => cursor.u32().is_some(),
                    3 => cursor.u16_array().is_some(),
                    4 => cursor.u32_array().is_some(),
                    _ => cursor.string().is_some(),
                };
                assert!(cursor.remaining() <= before);
                if cursor.remaining() == before {
                    break; // a refused read consumes nothing
                }
            }
        }
    }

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
        const ALLOWED: [(u16, DataPhase); 9] = [
            (0x1001, DataPhase::In),
            (0x1004, DataPhase::In),
            (0x1007, DataPhase::In),
            (0x1008, DataPhase::In),
            (0x101B, DataPhase::In),
            (0x9108, DataPhase::In),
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
        // RemoteRelease, EOS DeleteObject, EOS FormatStore, EOS SetRemoteMode.
        for forbidden in [0x1009u16, 0x100A, 0x100B, 0x100C, 0x100D, 0x100E, 0x100F, 0x1012, 0x1019, 0x101A, 0x1016, 0x9110, 0x910F, 0x9105, 0x9106, 0x9114] {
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
