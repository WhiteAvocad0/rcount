//! Canon EOS GetEvent stream: records of (u32 size, u32 type, payload).
//! Type 0xC189 = property value changed: (u32 property code, value bytes).

use super::Cursor;

pub const EVENT_PROP_VALUE_CHANGED: u32 = 0xC189;
/// Bound on records examined in one GetEvent reply.
const MAX_RECORDS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropValue {
    pub code: u32,
    pub value: Vec<u8>,
}

/// Property-change records in one GetEvent reply. Stops at the terminator or
/// at the first malformed record; earlier records are kept.
pub fn property_values(data: &[u8]) -> Vec<PropValue> {
    let mut out = Vec::new();
    let mut o = 0usize;
    for _ in 0..MAX_RECORDS {
        let mut c = Cursor::new(&data[o.min(data.len())..]);
        let (Some(size), Some(kind)) = (c.u32(), c.u32()) else { break };
        let size = size as usize;
        if size < 8 || size > data.len() - o || (size == 8 && kind == 0) {
            break;
        }
        if kind == EVENT_PROP_VALUE_CHANGED && size >= 12 {
            if let Some(code) = c.u32() {
                out.push(PropValue { code, value: data[o + 12..o + size].to_vec() });
            }
        }
        o += size;
    }
    out
}

/// Little-endian u32 words of a property value (trailing partial word dropped).
pub fn words(value: &[u8]) -> Vec<u32> {
    value.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(kind: u32, code: u32, value: &[u8]) -> Vec<u8> {
        let mut r = Vec::new();
        r.extend_from_slice(&((12 + value.len()) as u32).to_le_bytes());
        r.extend_from_slice(&kind.to_le_bytes());
        r.extend_from_slice(&code.to_le_bytes());
        r.extend_from_slice(value);
        r
    }

    #[test]
    fn finds_counter_record_and_stops_at_terminator() {
        let mut d = rec(EVENT_PROP_VALUE_CHANGED, 0xD101, &[1, 0, 0, 0]);
        let v: Vec<u8> = [16u32, 1, 96_000, 114_000].iter().flat_map(|x| x.to_le_bytes()).collect();
        d.extend(rec(EVENT_PROP_VALUE_CHANGED, 0xD167, &v));
        d.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0]);
        d.extend(rec(EVENT_PROP_VALUE_CHANGED, 0xD1AC, &[9, 9, 9, 9]));
        let p = property_values(&d);
        assert_eq!(p.len(), 2);
        assert_eq!(words(&p[1].value), vec![16, 1, 96_000, 114_000]);
    }

    #[test]
    fn keeps_earlier_records_when_truncated() {
        let mut d = rec(EVENT_PROP_VALUE_CHANGED, 0xD1AC, &[0x6b, 0x75, 1, 0]);
        d.extend_from_slice(&[200, 0, 0, 0, 0x89, 0xc1, 0, 0]);
        let p = property_values(&d);
        assert_eq!(p.len(), 1);
        assert_eq!(words(&p[0].value), vec![95_595]);
    }
}
