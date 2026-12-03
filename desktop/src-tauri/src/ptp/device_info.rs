//! Standard PTP DeviceInfo dataset (PIMA 15740 §5.5.1).

use super::Cursor;
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub vendor_extension_id: u32,
    pub operations: Vec<u16>,
    pub properties: Vec<u16>,
    pub manufacturer: String,
    pub model: String,
    pub device_version: String,
    #[serde(skip)]
    pub serial_number: String,
}

impl DeviceInfo {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let mut c = Cursor::new(data);
        let _standard_version = c.u16()?;
        let vendor_extension_id = c.u32()?;
        let _vendor_extension_version = c.u16()?;
        let _vendor_extension_desc = c.string()?;
        let _functional_mode = c.u16()?;
        let operations = c.u16_array()?;
        let _events = c.u16_array()?;
        let properties = c.u16_array()?;
        let _capture_formats = c.u16_array()?;
        let _image_formats = c.u16_array()?;
        let manufacturer = c.string()?;
        let model = c.string()?;
        let device_version = c.string()?;
        let serial_number = c.string().unwrap_or_default();
        Some(Self { vendor_extension_id, operations, properties, manufacturer, model, device_version, serial_number })
    }

    pub fn supports(&self, op: u16) -> bool {
        self.operations.contains(&op)
    }

    pub fn is_canon(&self) -> bool {
        self.manufacturer.to_ascii_lowercase().contains("canon")
    }

    /// Last four characters of the serial, for display. The full serial never leaves the core.
    pub fn serial_hint(&self) -> Option<String> {
        let s: Vec<char> = self.serial_number.trim().chars().collect();
        (s.len() >= 4).then(|| s[s.len() - 4..].iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ptp_str(s: &str, out: &mut Vec<u8>) {
        let u: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        out.push(u.len() as u8);
        for x in u {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }

    #[test]
    fn parses_minimal_dataset() {
        let mut d = vec![100, 0, 11, 0, 0, 0, 100, 0];
        ptp_str("", &mut d);
        d.extend_from_slice(&[0, 0]);
        for arr in [&[0x1001u16, 0x9115, 0x9116][..], &[], &[0xD167], &[], &[]] {
            d.extend_from_slice(&(arr.len() as u32).to_le_bytes());
            for v in arr {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        for s in ["Canon Inc.", "Canon EOS R5", "3-2.2.1", "123456783817"] {
            ptp_str(s, &mut d);
        }
        let i = DeviceInfo::parse(&d).unwrap();
        assert_eq!(i.model, "Canon EOS R5");
        assert!(i.is_canon() && i.supports(0x9116));
        assert_eq!(i.serial_hint().as_deref(), Some("3817"));
    }

    #[test]
    fn rejects_truncated() {
        assert!(DeviceInfo::parse(&[100, 0, 11]).is_none());
    }
}
