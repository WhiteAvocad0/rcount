//! Finds the newest photo on the camera's cards and reads byte ranges of it,
//! so the UI's parser can show the exact count "as of the last photo".
//!
//! Read-only: GetStorageIDs, GetObjectHandles, GetObjectInfo and
//! GetPartialObject. Nothing on the camera or its cards is written, deleted,
//! moved or re-protected, and no such operation can be built (ptp/mod.rs).
//!
//! # How "newest" is decided, and its limit
//!
//! A card can hold tens of thousands of files, and asking for every file's
//! ObjectInfo would take minutes. So for each storage (card slot) only the
//! [`MAX_CANDIDATES`] numerically highest object handles are examined, and the
//! still image with the latest capture date among them wins.
//!
//! This rests on an assumption, not a guarantee: Canon builds handles from the
//! folder and file numbers, so the highest handles are normally the most
//! recent files. It can pick an older photo when the card also holds files
//! from another camera or a reset file numbering, or when more than
//! [`MAX_CANDIDATES`] newer non-photo files (movies) sit above the last photo.
//! The result says how many objects were examined out of how many exist, so
//! the UI can state this instead of implying certainty. The capture date is
//! the camera's clock at the time of the shot.

use crate::count::Run;
use crate::ptp::object_info::{handle_array, ImageKind, ObjectInfo};
use crate::ptp::{op, Operation, MAX_PARTIAL_BYTES};
use crate::transport::{Session, TransportError};
use serde::Serialize;

/// ObjectInfo requests per storage, at most.
pub const MAX_CANDIDATES: usize = 64;
/// Storages examined, at most (an EOS R5 has two card slots).
pub const MAX_STORAGES: usize = 4;
/// Largest single `read_photo_range` (the parser's MAX_BLOCK).
pub const MAX_RANGE_BYTES: u64 = 16 << 20;
/// Most bytes served for one photo (the parser's MAX_TOTAL).
pub const MAX_TOTAL_BYTES: u64 = 32 << 20;
/// Most `read_photo_range` calls for one photo (parser MAX_READS is 16).
pub const MAX_RANGE_CALLS: u32 = 32;

/// What the UI is told about the newest photo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub name: String,
    /// "CR3", "JPEG", or another still format ("CR2", "HEIF", "CRW").
    pub format: &'static str,
    /// File size in bytes.
    pub size: u64,
    /// "YYYY-MM-DDThh:mm:ss" on the camera's clock, when the camera sent one.
    pub captured: Option<String>,
    /// PTP StorageID the photo is on.
    pub storage: u32,
    /// Card slot number (the StorageID's physical half), 1-based on Canon.
    pub slot: u32,
    /// Whether the count parser can read this format (CR3 and JPEG only).
    pub parseable: bool,
    /// Objects whose description was read, over all storages.
    pub examined: usize,
    /// Objects the camera listed, over all storages.
    pub objects: usize,
    /// True when every listed object was examined, so "newest" is certain
    /// as far as capture dates go.
    pub complete: bool,
    /// Plain-language statement of how this photo was chosen and its limit.
    pub note: String,
}

/// The object a later range read refers to. Never sent to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub handle: u32,
    pub size: u32,
}

/// The outcome of the lookup. `note` explains a missing photo.
#[derive(Debug, Default)]
pub struct Lookup {
    pub photo: Option<Photo>,
    /// Present only when the photo is parseable.
    pub target: Option<Target>,
    pub note: Option<String>,
}

impl Lookup {
    fn none(note: impl Into<String>) -> Self {
        Self { photo: None, target: None, note: Some(note.into()) }
    }
}

struct Best {
    handle: u32,
    info: ObjectInfo,
    kind: ImageKind,
}

impl Best {
    /// Later capture date first; on a tie (RAW + JPEG/HEIF pairs share one
    /// timestamp) a parseable file, then the higher handle.
    fn rank(&self) -> (Option<&str>, bool, u32) {
        (self.info.capture_key(), self.kind.parseable(), self.handle)
    }
}

/// Looks for the newest still image on every storage. Event mode must be off
/// (`count::read` restores it before returning). A transport failure is an
/// error; everything the camera merely declines becomes a `note`.
pub fn find_newest(run: &mut Run, operations: &[u16]) -> Result<Lookup, TransportError> {
    let needed = [op::GET_STORAGE_IDS, op::GET_OBJECT_HANDLES, op::GET_OBJECT_INFO, op::GET_PARTIAL_OBJECT];
    if !needed.iter().all(|o| operations.contains(o)) {
        return Ok(Lookup::none("This camera does not offer the standard operations needed to read a photo from its card over USB."));
    }
    let reply = run.send(Operation::get_storage_ids())?;
    let Some(storages) = reply.ok().then(|| handle_array(&reply.data)).flatten() else {
        return Ok(Lookup::none(format!("The camera did not list its card slots (response 0x{:04X}).", reply.code)));
    };
    // A StorageID whose logical half is 0 is a slot with no usable card.
    let storages: Vec<u32> = storages.into_iter().filter(|s| s & 0xFFFF != 0).take(MAX_STORAGES).collect();
    if storages.is_empty() {
        return Ok(Lookup::none("The camera reports no memory card."));
    }

    let (mut examined, mut objects, mut best): (usize, usize, Option<Best>) = (0, 0, None);
    for &storage in &storages {
        let reply = run.send(Operation::get_object_handles(storage))?;
        // An unreadable slot (no card, card error) must not hide the other one.
        let Some(mut handles) = reply.ok().then(|| handle_array(&reply.data)).flatten() else { continue };
        objects += handles.len();
        handles.sort_unstable();
        for &handle in handles.iter().rev().take(MAX_CANDIDATES) {
            let reply = run.send(Operation::get_object_info(handle))?;
            examined += 1;
            let Some(info) = reply.ok().then(|| ObjectInfo::parse(&reply.data)).flatten() else { continue };
            let Some(kind) = ImageKind::of(&info.filename, info.format) else { continue };
            let candidate = Best { handle, info, kind };
            if best.as_ref().is_none_or(|b| candidate.rank() > b.rank()) {
                best = Some(candidate);
            }
        }
    }

    let complete = examined == objects;
    let Some(best) = best else {
        return Ok(Lookup::none(if objects == 0 {
            "The memory card holds no files.".to_string()
        } else if complete {
            "The memory card holds no photos.".to_string()
        } else {
            format!("No photo was found among the {examined} most recent files on the card ({objects} files in total).")
        }));
    };
    let parseable = best.kind.parseable();
    let mut note = if complete {
        format!("Newest of all {objects} files on the camera's cards, by capture date.")
    } else {
        format!(
            "Newest by capture date among the {examined} most recent files examined ({objects} on the cards). \
             An even newer photo could be missed if the card also holds files from another camera or a reset file numbering."
        )
    };
    if !parseable {
        note.push_str(&format!(" It is a {} file; the exact count can only be read from a CR3 or JPEG.", best.kind.label()));
    }
    let photo = Photo {
        name: best.info.filename.clone(),
        format: best.kind.label(),
        size: u64::from(best.info.size),
        captured: best.info.captured_iso(),
        storage: best.info.storage,
        slot: best.info.storage >> 16,
        parseable,
        examined,
        objects,
        complete,
        note,
    };
    let target = parseable.then_some(Target { handle: best.handle, size: best.info.size });
    Ok(Lookup { photo: Some(photo), target, note: None })
}

#[derive(Debug, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum PhotoError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("no photo is open; read the camera again")]
    NoPhotoOpen,
    #[error("a single read is limited to 16 MiB")]
    RangeTooLarge,
    #[error("too many reads of one photo (limit 32)")]
    TooManyReads,
    #[error("reads of one photo are limited to 32 MiB in total")]
    TotalExceeded,
    #[error("the camera refused to send that part of the photo (response {0})")]
    Camera(String),
}

/// Serves byte ranges of one photo within fixed caps.
#[derive(Debug)]
pub struct Reader {
    target: Target,
    served: u64,
    calls: u32,
}

impl Reader {
    pub fn new(target: Target) -> Self {
        Self { target, served: 0, calls: 0 }
    }

    /// Checks one request against the caps and clamps it to the file. Returns
    /// the (offset, length) to read; length 0 means "nothing there".
    fn admit(&mut self, offset: u64, length: u64) -> Result<(u32, u32), PhotoError> {
        if length > MAX_RANGE_BYTES {
            return Err(PhotoError::RangeTooLarge);
        }
        if self.calls >= MAX_RANGE_CALLS {
            return Err(PhotoError::TooManyReads);
        }
        let size = u64::from(self.target.size);
        let start = offset.min(size);
        let len = length.min(size - start);
        if self.served + len > MAX_TOTAL_BYTES {
            return Err(PhotoError::TotalExceeded);
        }
        self.calls += 1;
        self.served += len;
        // Both fit: start <= size <= u32::MAX and len <= 16 MiB.
        Ok((start as u32, len as u32))
    }

    /// Reads `length` bytes at `offset`, clamped to the file. A short answer
    /// from the camera is returned as it is.
    pub fn read(&mut self, session: &mut dyn Session, offset: u64, length: u64) -> Result<Vec<u8>, PhotoError> {
        let (start, len) = self.admit(offset, length)?;
        let mut out = Vec::with_capacity(len as usize);
        while (out.len() as u32) < len {
            let want = (len - out.len() as u32).min(MAX_PARTIAL_BYTES);
            let reply = session.send(&Operation::get_partial_object(self.target.handle, start + out.len() as u32, want))?;
            if !reply.ok() {
                return Err(PhotoError::Camera(format!("0x{:04X}", reply.code)));
            }
            let got = reply.data.len().min(want as usize);
            out.extend_from_slice(&reply.data[..got]);
            if got < want as usize {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ptp::object_info::tests::dataset;
    use crate::ptp::{Reply, RC_OK};
    use std::collections::HashMap;

    /// A camera with cards, answering the photo operations from memory.
    #[derive(Default)]
    pub(crate) struct Card {
        pub storages: Vec<u32>,
        /// handle -> (storage, ObjectInfo dataset, file bytes)
        pub objects: HashMap<u32, (u32, Vec<u8>, Vec<u8>)>,
        pub sent: Vec<Operation>,
        pub fail_partial: bool,
    }

    impl Card {
        pub fn add(&mut self, handle: u32, storage: u32, format: u16, name: &str, captured: &str, bytes: Vec<u8>) {
            if !self.storages.contains(&storage) {
                self.storages.push(storage);
            }
            self.objects.insert(handle, (storage, dataset(storage, format, bytes.len() as u32, name, captured), bytes));
        }
        fn count(&self, code: u16) -> usize {
            self.sent.iter().filter(|o| o.code() == code).count()
        }
    }

    fn array(v: &[u32]) -> Vec<u8> {
        let mut d = (v.len() as u32).to_le_bytes().to_vec();
        v.iter().for_each(|x| d.extend_from_slice(&x.to_le_bytes()));
        d
    }

    impl Session for Card {
        fn send(&mut self, o: &Operation) -> Result<Reply, TransportError> {
            self.sent.push(o.clone());
            let p = o.params();
            let data = match o.code() {
                op::GET_STORAGE_IDS => array(&self.storages),
                op::GET_OBJECT_HANDLES => {
                    // Deliberately unsorted: the workflow must not rely on reply order.
                    let mut h: Vec<u32> = self.objects.iter().filter(|(_, v)| v.0 == p[0]).map(|(h, _)| *h).collect();
                    h.sort_unstable_by(|a, b| b.cmp(a));
                    array(&h)
                }
                op::GET_OBJECT_INFO => match self.objects.get(&p[0]) {
                    Some(o) => o.1.clone(),
                    None => return Ok(Reply { code: 0x2009, data: vec![] }),
                },
                op::GET_PARTIAL_OBJECT => {
                    if self.fail_partial {
                        return Err(TransportError::Disconnected);
                    }
                    let bytes = &self.objects[&p[0]].2;
                    let start = (p[1] as usize).min(bytes.len());
                    bytes[start..(start + p[2] as usize).min(bytes.len())].to_vec()
                }
                _ => return Ok(Reply { code: 0x2005, data: vec![] }),
            };
            Ok(Reply { code: RC_OK, data })
        }
    }

    pub(crate) const PHOTO_OPS: [u16; 4] = [0x1004, 0x1007, 0x1008, 0x101B];
    const SLOT1: u32 = 0x0001_0001;
    const SLOT2: u32 = 0x0002_0001;

    fn find(card: &mut Card) -> Lookup {
        find_newest(&mut Run::new(card), &PHOTO_OPS).unwrap()
    }

    #[test]
    fn picks_the_latest_capture_date_across_two_storages() {
        let mut card = Card::default();
        card.add(0x9190_0001, SLOT1, 0xB108, "5R5A0001.CR3", "20261201T100000", vec![]);
        card.add(0x9190_0002, SLOT1, 0xB108, "5R5A0002.CR3", "20261202T100000", vec![]);
        // Slot 2 has lower handles but the later photo.
        card.add(0x0000_0010, SLOT2, 0x3801, "IMG_0007.JPG", "20261203T093000", vec![0; 10]);
        card.add(0x0000_0011, SLOT2, 0x3801, "IMG_0006.JPG", "20261130T093000", vec![]);
        let found = find(&mut card);
        let photo = found.photo.unwrap();
        assert_eq!((photo.name.as_str(), photo.format, photo.storage, photo.slot), ("IMG_0007.JPG", "JPEG", SLOT2, 2));
        assert_eq!(photo.captured.as_deref(), Some("2026-12-03T09:30:00"));
        assert_eq!((photo.examined, photo.objects, photo.complete, photo.parseable), (4, 4, true, true));
        assert_eq!(found.target, Some(Target { handle: 0x10, size: 10 }));
        assert_eq!(card.count(op::GET_OBJECT_HANDLES), 2);
    }

    #[test]
    fn skips_folders_and_movies_and_reports_an_unparseable_newest_image() {
        let mut card = Card::default();
        card.add(1, SLOT1, 0x3001, "100CANON", "", vec![]);
        card.add(2, SLOT1, 0xB108, "5R5A0001.CR3", "20261201T100000", vec![]);
        card.add(3, SLOT1, 0x3000, "5R5A0002.HIF", "20261202T100000", vec![]);
        card.add(4, SLOT1, 0xB982, "5R5A0003.MP4", "20261203T100000", vec![]);
        let found = find(&mut card);
        let photo = found.photo.unwrap();
        assert_eq!((photo.name.as_str(), photo.format, photo.parseable), ("5R5A0002.HIF", "HEIF", false));
        assert!(photo.note.contains("HEIF"));
        // Not parseable: nothing to read ranges from.
        assert_eq!(found.target, None);
    }

    #[test]
    fn a_raw_and_its_heif_twin_resolve_to_the_parseable_file() {
        let mut card = Card::default();
        card.add(2, SLOT1, 0xB108, "5R5A0001.CR3", "20261202T100000", vec![]);
        card.add(3, SLOT1, 0x3000, "5R5A0001.HIF", "20261202T100000", vec![]);
        assert_eq!(find(&mut card).photo.unwrap().name, "5R5A0001.CR3");
    }

    #[test]
    fn examines_at_most_64_objects_per_storage_and_says_so() {
        let mut card = Card::default();
        for n in 0..1000u32 {
            let day = 1 + n / 40;
            card.add(0x9190_0000 + n, SLOT1, 0xB108, &format!("5R5A{n:04}.CR3"), &format!("202611{day:02}T1200{:02}", n % 40), vec![]);
        }
        for n in 0..10u32 {
            card.add(0x100 + n, SLOT2, 0x3801, &format!("IMG_{n:04}.JPG"), &format!("20261001T1200{n:02}"), vec![]);
        }
        let found = find(&mut card);
        let photo = found.photo.unwrap();
        assert_eq!(photo.name, "5R5A0999.CR3");
        assert_eq!((photo.examined, photo.objects, photo.complete), (74, 1010, false));
        assert!(photo.note.contains("74") && photo.note.contains("1010"));
        assert_eq!(card.count(op::GET_OBJECT_INFO), 74);
        // The 64 highest handles were the ones examined.
        let lowest = card.sent.iter().filter(|o| o.code() == op::GET_OBJECT_INFO && o.params()[0] >= 0x9190_0000).map(|o| o.params()[0]).min();
        assert_eq!(lowest, Some(0x9190_0000 + 1000 - 64));
    }

    #[test]
    fn explains_a_missing_photo() {
        let ops = PHOTO_OPS;
        let note = |card: &mut Card, ops: &[u16]| {
            let found = find_newest(&mut Run::new(card), ops).unwrap();
            assert!(found.photo.is_none() && found.target.is_none());
            found.note.unwrap()
        };
        let mut card = Card::default();
        assert!(note(&mut card, &ops).contains("no memory card"));
        // An empty slot: StorageID with no logical store.
        card.storages = vec![0x0001_0000];
        assert!(note(&mut card, &ops).contains("no memory card"));
        card.add(1, SLOT1, 0xB982, "A.MP4", "20261203T100000", vec![]);
        assert!(note(&mut card, &ops).contains("no photos"));
        assert!(note(&mut card, &[0x1004, 0x1007, 0x1008]).contains("does not offer"));
        // Nothing was asked of a camera that does not advertise the operations.
        assert_eq!(card.sent.last().map(Operation::code), Some(op::GET_OBJECT_INFO));
    }

    #[test]
    fn a_truncated_object_info_is_skipped() {
        let mut card = Card::default();
        card.add(1, SLOT1, 0xB108, "5R5A0001.CR3", "20261201T100000", vec![]);
        card.add(2, SLOT1, 0xB108, "5R5A0002.CR3", "20261202T100000", vec![]);
        card.objects.get_mut(&2).unwrap().1.truncate(40);
        let photo = find(&mut card).photo.unwrap();
        assert_eq!((photo.name.as_str(), photo.examined), ("5R5A0001.CR3", 2));
    }

    #[test]
    fn a_dropped_connection_is_an_error() {
        struct Gone;
        impl Session for Gone {
            fn send(&mut self, _: &Operation) -> Result<Reply, TransportError> {
                Err(TransportError::Disconnected)
            }
        }
        assert!(find_newest(&mut Run::new(&mut Gone), &PHOTO_OPS).is_err());
    }

    fn file(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn card_with_file(len: usize) -> (Card, Reader) {
        let mut card = Card::default();
        card.add(7, SLOT1, 0xB108, "5R5A0001.CR3", "20261201T100000", file(len));
        (card, Reader::new(Target { handle: 7, size: len as u32 }))
    }

    #[test]
    fn ranges_are_clamped_to_the_file() {
        let (mut card, mut reader) = card_with_file(1000);
        assert_eq!(reader.read(&mut card, 0, 128 * 1024).unwrap(), file(1000));
        assert_eq!(reader.read(&mut card, 990, 100).unwrap(), file(1000)[990..]);
        assert_eq!(reader.read(&mut card, 100, 50).unwrap(), file(1000)[100..150]);
        let before = card.sent.len();
        assert!(reader.read(&mut card, 1000, 10).unwrap().is_empty());
        assert!(reader.read(&mut card, u64::MAX, 10).unwrap().is_empty());
        assert!(reader.read(&mut card, 5, 0).unwrap().is_empty());
        // Nothing to read means nothing is sent.
        assert_eq!(card.sent.len(), before);
        assert_eq!(card.sent[0].params(), [7, 0, 1000]);
    }

    #[test]
    fn large_ranges_are_read_in_one_mebibyte_operations() {
        let len = (3 << 20) + 5;
        let (mut card, mut reader) = card_with_file(len);
        assert_eq!(reader.read(&mut card, 0, len as u64).unwrap(), file(len));
        let asked: Vec<_> = card.sent.iter().map(|o| (o.params()[1], o.params()[2])).collect();
        assert_eq!(asked, [(0, 1 << 20), (1 << 20, 1 << 20), (2 << 20, 1 << 20), (3 << 20, 5)]);
    }

    #[test]
    fn refuses_oversized_ranges_and_enforces_the_total_and_call_caps() {
        let (mut card, mut reader) = card_with_file(40 << 20);
        assert!(matches!(reader.read(&mut card, 0, MAX_RANGE_BYTES + 1), Err(PhotoError::RangeTooLarge)));
        assert!(card.sent.is_empty());
        assert_eq!(reader.read(&mut card, 0, MAX_RANGE_BYTES).unwrap().len(), 16 << 20);
        assert_eq!(reader.read(&mut card, 16 << 20, (16 << 20) - 1).unwrap().len(), (16 << 20) - 1);
        // One byte is left in the 32 MiB budget.
        assert!(matches!(reader.read(&mut card, 0, 2), Err(PhotoError::TotalExceeded)));
        assert_eq!(reader.read(&mut card, 0, 1).unwrap(), [0]);
        assert!(matches!(reader.read(&mut card, 0, 1), Err(PhotoError::TotalExceeded)));

        let (mut card, mut reader) = card_with_file(100);
        for _ in 0..MAX_RANGE_CALLS {
            reader.read(&mut card, 0, 1).unwrap();
        }
        assert!(matches!(reader.read(&mut card, 0, 1), Err(PhotoError::TooManyReads)));
        assert_eq!(card.sent.len(), MAX_RANGE_CALLS as usize);
    }

    #[test]
    fn a_refusal_or_a_short_answer_from_the_camera_is_reported_as_it_is() {
        // The camera's ObjectInfo claims more bytes than it then sends.
        let (mut card, _) = card_with_file(100);
        let mut reader = Reader::new(Target { handle: 7, size: 500 });
        assert_eq!(reader.read(&mut card, 0, 500).unwrap().len(), 100);
        card.fail_partial = true;
        assert!(matches!(reader.read(&mut card, 0, 10), Err(PhotoError::Transport(TransportError::Disconnected))));
    }
}
