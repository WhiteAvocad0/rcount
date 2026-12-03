//! Standard PTP ObjectInfo dataset (PIMA 15740 §5.5.2) and the replies that
//! are plain handle arrays (GetStorageIDs, GetObjectHandles).

use super::Cursor;

/// Object format codes this app tells apart.
pub mod format {
    pub const ASSOCIATION: u16 = 0x3001;
    pub const EXIF_JPEG: u16 = 0x3801;
    /// Canon CRW (libgphoto2 `PTP_OFC_CANON_CRW`).
    pub const CANON_CRW: u16 = 0xB101;
    /// Canon CR2 (libgphoto2 `PTP_OFC_CANON_CRW3`).
    pub const CANON_CR2: u16 = 0xB103;
    /// Canon CR3 (libgphoto2 `PTP_OFC_CANON_CR3`). The EOS R5's DeviceInfo
    /// lists image formats 0xB101/0xB103/0xB104/0xB105 but not this code, so
    /// which code it gives a `.CR3` object is not yet observed; the file
    /// extension is therefore the first thing [`ImageKind::of`] looks at.
    pub const CANON_CR3: u16 = 0xB108;
    /// HEIF as libgphoto2 names it for Canon (`PTP_OFC_CANON_HEIF`). Not
    /// observed on a camera by this project.
    pub const CANON_HEIF: u16 = 0xB10B;
}

/// A still-image file type. Only CR3 and JPEG can be read by the count parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Cr3,
    Jpeg,
    Cr2,
    Heif,
    Crw,
}

impl ImageKind {
    /// Classifies an object as a still image, or `None` for anything else
    /// (folders, movies, sound, sidecar files). The file extension decides
    /// first because it is what the camera wrote on the card; the format code
    /// is used only when the extension says nothing.
    pub fn of(filename: &str, format_code: u16) -> Option<Self> {
        let extension = filename.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase());
        match extension.as_deref() {
            Some("CR3") => return Some(Self::Cr3),
            Some("JPG" | "JPEG") => return Some(Self::Jpeg),
            Some("CR2") => return Some(Self::Cr2),
            Some("HIF" | "HEIF" | "HEIC") => return Some(Self::Heif),
            Some("CRW") => return Some(Self::Crw),
            // A known non-image extension is never an image, whatever the code.
            Some("MP4" | "MOV" | "CRM" | "WAV" | "XMP" | "THM" | "DAT" | "CTG") => return None,
            _ => {}
        }
        match format_code {
            format::EXIF_JPEG => Some(Self::Jpeg),
            format::CANON_CR3 => Some(Self::Cr3),
            format::CANON_CR2 => Some(Self::Cr2),
            format::CANON_HEIF => Some(Self::Heif),
            format::CANON_CRW => Some(Self::Crw),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cr3 => "CR3",
            Self::Jpeg => "JPEG",
            Self::Cr2 => "CR2",
            Self::Heif => "HEIF",
            Self::Crw => "CRW",
        }
    }

    /// Whether the shared count parser can read this file type.
    pub fn parseable(self) -> bool {
        matches!(self, Self::Cr3 | Self::Jpeg)
    }
}

/// The ObjectInfo fields this app uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub storage: u32,
    pub format: u16,
    /// ObjectCompressedSize. 0xFFFFFFFF means "4 GiB or more".
    pub size: u32,
    pub parent: u32,
    pub filename: String,
    /// CaptureDate as sent: "YYYYMMDDThhmmss", optionally with a fraction or
    /// zone suffix. Empty when the camera sent none.
    pub capture_date: String,
}

impl ObjectInfo {
    /// `None` when the dataset ends before the filename. A missing capture
    /// date is tolerated (kept empty).
    pub fn parse(data: &[u8]) -> Option<Self> {
        let mut c = Cursor::new(data);
        let storage = c.u32()?;
        let format = c.u16()?;
        let _protection = c.u16()?;
        let size = c.u32()?;
        let _thumb_format = c.u16()?;
        let _thumb_size = c.u32()?;
        let _thumb_width = c.u32()?;
        let _thumb_height = c.u32()?;
        let _width = c.u32()?;
        let _height = c.u32()?;
        let _bit_depth = c.u32()?;
        let parent = c.u32()?;
        let _association_type = c.u16()?;
        let _association_desc = c.u32()?;
        let _sequence = c.u32()?;
        let filename = c.string()?;
        let capture_date = c.string().unwrap_or_default();
        Some(Self { storage, format, size, parent, filename, capture_date })
    }

    /// The 15 leading characters "YYYYMMDDThhmmss" when they have that shape.
    /// These compare correctly as plain strings.
    pub fn capture_key(&self) -> Option<&str> {
        let key = self.capture_date.get(..15)?;
        let b = key.as_bytes();
        let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
        (digits(0..8) && b[8] == b'T' && digits(9..15)).then_some(key)
    }

    /// Capture time as "YYYY-MM-DDThh:mm:ss" (camera clock, no time zone).
    pub fn captured_iso(&self) -> Option<String> {
        let k = self.capture_key()?;
        Some(format!("{}-{}-{}T{}:{}:{}", &k[0..4], &k[4..6], &k[6..8], &k[9..11], &k[11..13], &k[13..15]))
    }
}

/// A reply that is one PTP u32 array (storage IDs or object handles).
pub fn handle_array(data: &[u8]) -> Option<Vec<u32>> {
    Cursor::new(data).u32_array()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn ptp_str(s: &str, out: &mut Vec<u8>) {
        if s.is_empty() {
            out.push(0);
            return;
        }
        let u: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        out.push(u.len() as u8);
        for x in u {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }

    /// A complete ObjectInfo dataset, for this module's tests and the photo workflow's.
    pub(crate) fn dataset(storage: u32, format: u16, size: u32, name: &str, captured: &str) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&storage.to_le_bytes());
        d.extend_from_slice(&format.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&size.to_le_bytes());
        d.extend_from_slice(&format::EXIF_JPEG.to_le_bytes());
        for v in [9000u32, 160, 120, 8192, 5464, 0, 0x9190_0000] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&0u16.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        ptp_str(name, &mut d);
        ptp_str(captured, &mut d);
        ptp_str(captured, &mut d);
        ptp_str("", &mut d);
        d
    }

    #[test]
    fn parses_a_full_dataset() {
        let d = dataset(0x0002_0001, 0xB108, 47_123_456, "5R5A0421.CR3", "20261203T140509");
        let i = ObjectInfo::parse(&d).unwrap();
        assert_eq!((i.storage, i.format, i.size, i.parent), (0x0002_0001, 0xB108, 47_123_456, 0x9190_0000));
        assert_eq!(i.filename, "5R5A0421.CR3");
        assert_eq!(i.capture_key(), Some("20261203T140509"));
        assert_eq!(i.captured_iso().as_deref(), Some("2026-12-03T14:05:09"));
    }

    #[test]
    fn rejects_every_truncation_before_the_filename_ends() {
        let d = dataset(1, 0x3801, 10, "IMG_0001.JPG", "20261203T140509");
        let name_end = 52 + 1 + 2 * 13;
        for cut in 0..name_end {
            assert!(ObjectInfo::parse(&d[..cut]).is_none(), "cut at {cut}");
        }
        // The name is complete but the dates are cut off: usable, without a date.
        for cut in name_end..name_end + 1 + 2 * 16 {
            let i = ObjectInfo::parse(&d[..cut]).unwrap();
            assert_eq!(i.filename, "IMG_0001.JPG");
            assert_eq!((i.capture_date.as_str(), i.capture_key()), ("", None));
        }
        assert!(ObjectInfo::parse(&d).unwrap().capture_key().is_some());
    }

    #[test]
    fn capture_key_accepts_suffixes_and_refuses_other_shapes() {
        let key = |s: &str| ObjectInfo::parse(&dataset(1, 0x3801, 1, "A.JPG", s)).unwrap().capture_key().map(String::from);
        assert_eq!(key("20261203T140509.5").as_deref(), Some("20261203T140509"));
        assert_eq!(key("20261203T140509+0800").as_deref(), Some("20261203T140509"));
        assert_eq!(key("2026-12-03 14:05"), None);
        assert_eq!(key("20261203T1405"), None);
        assert_eq!(key("２０２６１２０３Ｔ１４"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn classifies_by_extension_then_format_code() {
        use ImageKind::*;
        assert_eq!(ImageKind::of("5R5A0421.CR3", 0x3000), Some(Cr3));
        assert_eq!(ImageKind::of("5R5A0421.cr3", 0xB103), Some(Cr3));
        assert_eq!(ImageKind::of("IMG_0001.JPG", 0x3801), Some(Jpeg));
        assert_eq!(ImageKind::of("IMG_0001.HIF", 0x3000), Some(Heif));
        assert_eq!(ImageKind::of("IMG_0001.CR2", 0xB103), Some(Cr2));
        assert_eq!(ImageKind::of("noext", 0xB108), Some(Cr3));
        assert_eq!(ImageKind::of("noext", 0x3801), Some(Jpeg));
        // Folders, movies and sidecars are not photos.
        assert_eq!(ImageKind::of("100CANON", format::ASSOCIATION), None);
        assert_eq!(ImageKind::of("5R5A0422.MP4", 0xB982), None);
        assert_eq!(ImageKind::of("5R5A0422.MOV", 0x3801), None);
        assert_eq!(ImageKind::of("A.CRM", 0xB108), None);
        assert!(Cr3.parseable() && Jpeg.parseable());
        assert!(!Cr2.parseable() && !Heif.parseable() && !Crw.parseable());
    }

    #[test]
    fn handle_arrays_are_bounds_checked() {
        assert_eq!(handle_array(&[1, 0, 0, 0, 1, 0, 1, 0]), Some(vec![0x0001_0001]));
        assert_eq!(handle_array(&[0, 0, 0, 0]), Some(vec![]));
        assert_eq!(handle_array(&[9, 0, 0, 0, 1, 0, 1, 0]), None);
        assert_eq!(handle_array(&[]), None);
    }
}
