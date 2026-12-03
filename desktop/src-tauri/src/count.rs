//! The read-only shutter-count workflow, shared by every platform.

use crate::ptp::{device_info::DeviceInfo, eos, op, prop, Operation, Reply};
use crate::transport::{Session, TransportError};
use serde::Serialize;

/// How precise the reported counters are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Precision {
    /// The value is the camera's exact counter.
    Exact,
    /// The camera rounds up to the next 1,000 shots.
    Thousands,
    /// Layout not yet verified on this model: raw values shown.
    Unverified,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub manufacturer: String,
    pub model: String,
    pub firmware: String,
    pub serial_hint: Option<String>,
    /// Total releases (all shutter types), when the camera reports it.
    pub total: Option<u32>,
    /// Mechanical shutter, when the camera reports it separately.
    pub mechanical: Option<u32>,
    pub precision: Option<Precision>,
    /// Which property the values came from (hex), for the report.
    pub source: Option<String>,
    /// Raw u32 words of that property, kept for cross-checking.
    pub raw_words: Vec<u32>,
    /// Plain-language reason when no counter was found.
    pub reason: Option<String>,
    /// Every operation sent, in order, with its response code.
    pub log: Vec<LogEntry>,
    /// Operation codes the camera advertises (DeviceInfo), for later steps of
    /// the same session. Not part of the report.
    #[serde(skip)]
    pub operations: Vec<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub operation: String,
    pub code: String,
    pub response: String,
}

#[derive(Debug, thiserror::Error, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum ReadError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("the camera did not describe itself")]
    NoDeviceInfo,
    #[error("this is not a Canon camera")]
    NotCanon,
}

/// A session that records every operation it sends, for the report.
pub struct Run<'a> {
    s: &'a mut dyn Session,
    pub log: Vec<LogEntry>,
}

impl<'a> Run<'a> {
    pub fn new(s: &'a mut dyn Session) -> Self {
        Self { s, log: Vec::new() }
    }

    pub fn send(&mut self, o: Operation) -> Result<Reply, TransportError> {
        let r = self.s.send(&o);
        let response = match &r {
            Ok(r) => format!("0x{:04X}", r.code),
            Err(e) => e.to_string(),
        };
        let params = o.params().iter().map(|p| format!("0x{p:X}")).collect::<Vec<_>>().join(", ");
        self.log.push(LogEntry {
            operation: format!("{}({params})", o.name()),
            code: format!("0x{:04X}", o.code()),
            response,
        });
        r
    }
}

/// Reads the counters. Event mode is always switched back off before returning.
pub fn read(session: &mut dyn Session) -> Result<Reading, ReadError> {
    let mut run = Run::new(session);
    let info_reply = run.send(Operation::get_device_info())?;
    let info = info_reply.ok().then(|| DeviceInfo::parse(&info_reply.data)).flatten().ok_or(ReadError::NoDeviceInfo)?;
    if !info.is_canon() {
        return Err(ReadError::NotCanon);
    }
    let mut reading = Reading {
        manufacturer: info.manufacturer.clone(),
        model: info.model.clone(),
        firmware: info.device_version.clone(),
        serial_hint: info.serial_hint(),
        total: None,
        mechanical: None,
        precision: None,
        source: None,
        raw_words: vec![],
        reason: None,
        log: vec![],
        operations: info.operations.clone(),
    };

    if !(info.supports(op::EOS_SET_EVENT_MODE) && info.supports(op::EOS_GET_EVENT)) {
        reading.reason = Some("This camera does not offer Canon's EOS event channel over USB.".into());
        reading.log = run.log;
        return Ok(reading);
    }
    if info.supports(op::EOS_GET_DEVICE_INFO_EX) {
        run.send(Operation::eos_get_device_info_ex())?;
    }

    let events = event_session(&mut run, info.supports(op::EOS_REQUEST_DEVICE_PROP_VALUE));
    match events {
        Ok(values) => interpret(&mut reading, &values),
        Err(e) => {
            reading.log = run.log;
            return Err(e.into());
        }
    }
    if reading.total.is_none() && reading.mechanical.is_none() && reading.reason.is_none() {
        reading.reason = Some("The camera did not report a shutter counter over USB.".into());
    }
    reading.log = run.log;
    Ok(reading)
}

/// SetEventMode(1) → GetEvent [→ RequestDevicePropValue → GetEvent] → SetEventMode(0).
///
/// Once SetEventMode(1) has been sent, SetEventMode(0) is always sent too:
/// also when the first one was refused or its reply was lost, because the
/// camera can have switched the mode on all the same.
fn event_session(run: &mut Run, can_request: bool) -> Result<Vec<eos::PropValue>, TransportError> {
    let result = run.send(Operation::eos_set_event_mode(true)).and_then(|on| {
        if !on.ok() {
            return Ok(vec![]);
        }
        let mut values = eos::property_values(&run.send(Operation::eos_get_event())?.data);
        let have = |v: &[eos::PropValue]| v.iter().any(|p| p.code == prop::SHUTTER_COUNTER || p.code == prop::SHUTTER_RELEASE_COUNTER);
        if !have(&values) && can_request {
            for code in [prop::SHUTTER_RELEASE_COUNTER, prop::SHUTTER_COUNTER] {
                if let Some(o) = Operation::eos_request_prop(code) {
                    run.send(o)?;
                }
            }
            values.extend(eos::property_values(&run.send(Operation::eos_get_event())?.data));
        }
        Ok(values)
    });
    // Always restore, even after an error; a restore failure must not hide the first error.
    let restored = run.send(Operation::eos_set_event_mode(false));
    match (result, restored) {
        (Err(e), _) => Err(e),
        (Ok(_), Err(e)) => Err(e),
        (Ok(v), Ok(_)) => Ok(v),
    }
}

fn interpret(reading: &mut Reading, values: &[eos::PropValue]) {
    if let Some(p) = values.iter().rev().find(|p| p.code == prop::SHUTTER_COUNTER) {
        let w = eos::words(&p.value);
        if let Some(&n) = w.first() {
            reading.total = Some(n);
            reading.precision = Some(Precision::Exact);
            reading.source = Some("0xD1AC".into());
            reading.raw_words = w;
            return;
        }
    }
    if let Some(p) = values.iter().rev().find(|p| p.code == prop::SHUTTER_RELEASE_COUNTER) {
        let w = eos::words(&p.value);
        reading.source = Some("0xD167".into());
        reading.raw_words = w.clone();
        // Layout [16 (byte size), 1, mechanical, total]. Verified on an EOS R5
        // (firmware 2.2.1, 3 Dec 2026): [16, 1, 96000, 114000] against an
        // in-menu 95,5xx mechanical / 113,3xx total, i.e. both rounded up to
        // the next 1,000. The R8 sample in libgphoto2 has the same shape.
        if w.len() >= 4 && w[0] as usize == p.value.len() {
            reading.mechanical = Some(w[2]);
            reading.total = Some(w[3]);
            reading.precision = Some(if w[2].is_multiple_of(1000) && w[3].is_multiple_of(1000) {
                Precision::Thousands
            } else {
                Precision::Unverified
            });
        } else {
            reading.precision = Some(Precision::Unverified);
            reading.reason = Some("The camera sent its counter in an unfamiliar layout.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Fake {
        replies: VecDeque<Reply>,
        sent: Vec<u16>,
    }
    impl Session for Fake {
        fn send(&mut self, o: &Operation) -> Result<Reply, TransportError> {
            self.sent.push(o.code());
            self.replies.pop_front().ok_or(TransportError::Disconnected)
        }
    }

    fn device_info(ops: &[u16]) -> Vec<u8> {
        let s = |t: &str, d: &mut Vec<u8>| {
            let u: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
            d.push(u.len() as u8);
            u.iter().for_each(|x| d.extend_from_slice(&x.to_le_bytes()));
        };
        let mut d = vec![100, 0, 11, 0, 0, 0, 100, 0, 0, 0, 0];
        d.extend_from_slice(&(ops.len() as u32).to_le_bytes());
        ops.iter().for_each(|o| d.extend_from_slice(&o.to_le_bytes()));
        for _ in 0..4 {
            d.extend_from_slice(&0u32.to_le_bytes());
        }
        for t in ["Canon Inc.", "Canon EOS R5", "3-2.2.1", "0000000003817"] {
            s(t, &mut d);
        }
        d
    }

    fn ok(data: Vec<u8>) -> Reply {
        Reply { code: crate::ptp::RC_OK, data }
    }

    fn counter_event(words: [u32; 4]) -> Vec<u8> {
        let mut d = vec![];
        d.extend_from_slice(&28u32.to_le_bytes());
        d.extend_from_slice(&eos::EVENT_PROP_VALUE_CHANGED.to_le_bytes());
        d.extend_from_slice(&prop::SHUTTER_RELEASE_COUNTER.to_le_bytes());
        words.iter().for_each(|w| d.extend_from_slice(&w.to_le_bytes()));
        d.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0]);
        d
    }

    #[test]
    fn reads_counter_and_restores_event_mode() {
        let ops = [0x1001, 0x9108, 0x9115, 0x9116, 0x9127];
        let mut f = Fake {
            replies: VecDeque::from(vec![
                ok(device_info(&ops)),
                ok(vec![]),
                ok(vec![]),
                ok(counter_event([16, 1, 96_000, 114_000])),
                ok(vec![]),
            ]),
            sent: vec![],
        };
        let r = read(&mut f).unwrap();
        assert_eq!((r.total, r.mechanical), (Some(114_000), Some(96_000)));
        assert_eq!(r.precision, Some(Precision::Thousands));
        assert_eq!(f.sent, vec![0x1001, 0x9108, 0x9115, 0x9116, 0x9115]);
    }

    #[test]
    fn switches_event_mode_off_even_when_switching_it_on_was_refused_or_unanswered() {
        let ops = [0x1001, 0x9115, 0x9116];
        // Refused: the camera may have applied it anyway.
        let refused = Reply { code: 0x2019, data: vec![] };
        let mut f = Fake { replies: VecDeque::from(vec![ok(device_info(&ops)), refused, ok(vec![])]), sent: vec![] };
        assert!(read(&mut f).unwrap().reason.is_some());
        assert_eq!(f.sent, vec![0x1001, 0x9115, 0x9115]);
        // No answer at all (timeout or lost reply).
        let mut f = Fake { replies: VecDeque::from(vec![ok(device_info(&ops))]), sent: vec![] };
        assert!(read(&mut f).is_err());
        assert_eq!(f.sent, vec![0x1001, 0x9115, 0x9115]);
    }

    #[test]
    fn restores_event_mode_after_a_failure() {
        let ops = [0x1001, 0x9115, 0x9116];
        let mut f = Fake {
            replies: VecDeque::from(vec![ok(device_info(&ops)), ok(vec![])]),
            sent: vec![],
        };
        assert!(read(&mut f).is_err());
        assert_eq!(f.sent, vec![0x1001, 0x9115, 0x9116, 0x9115]);
    }
}
