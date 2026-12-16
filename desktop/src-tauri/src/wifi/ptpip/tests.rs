//! A Canon camera on 127.0.0.1, well-behaved or not. Loopback only: nothing
//! here reaches a network.

use super::*;
use crate::count::{self, Precision};
use crate::photo::{self, Reader};
use crate::ptp::{object_info::tests::dataset, tests::Noise, RC_OK};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

const CLIENT: [u8; 16] = [7; 16];
const PHOTO: u32 = 0x9190_0103;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mood {
    Normal,
    Pings,
    NeverApproves,
    Refuses,
    /// Announces a huge packet instead of greeting.
    Huge,
    /// Announces more data than one reply may hold.
    TooMuchData,
    /// Sends less than it announced.
    ShortData,
    /// Hangs up in the middle of the events.
    HangsUp,
    /// Answers GetEvent only after the client gave up on it.
    LateEvents,
    Noise(u64),
}

#[derive(Default)]
struct Seen {
    ops: Vec<(u16, u32, Vec<u32>)>,
    hello: Vec<u8>,
    pongs: usize,
    event_mode: bool,
}

fn read_packet(c: &mut TcpStream) -> Option<(u32, Vec<u8>)> {
    let mut head = [0; 8];
    c.read_exact(&mut head).ok()?;
    let n = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    assert!((8..=4096).contains(&n), "client sent a packet of {n} bytes");
    let mut body = vec![0; n - 8];
    c.read_exact(&mut body).ok()?;
    Some((u32::from_le_bytes(head[4..].try_into().unwrap()), body))
}

fn packet(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut d = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    d.extend_from_slice(&kind.to_le_bytes());
    d.extend_from_slice(body);
    d
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn response(transaction: u32) -> Vec<u8> {
    let mut b = RC_OK.to_le_bytes().to_vec();
    b.extend_from_slice(&transaction.to_le_bytes());
    packet(RESPONSE, &b)
}

/// Data in two packets, as a large reply would be, then the response.
fn data_reply(t: u32, data: &[u8], announced: u64) -> Vec<u8> {
    let with = |d: &[u8]| [&t.to_le_bytes(), d].concat();
    let (a, b) = data.split_at(data.len() / 2);
    [packet(START_DATA, &with(&announced.to_le_bytes())), packet(DATA, &with(a)), packet(END_DATA, &with(b)), response(t)].concat()
}

fn device_info() -> Vec<u8> {
    let ops = [0x1001u16, 0x1002, 0x1003, 0x1004, 0x1007, 0x1008, 0x101B, 0x9108, 0x9115, 0x9116, 0x9127];
    let mut d = vec![100, 0, 11, 0, 0, 0, 100, 0, 0, 0, 0];
    d.extend_from_slice(&(ops.len() as u32).to_le_bytes());
    ops.iter().for_each(|o| d.extend_from_slice(&o.to_le_bytes()));
    d.extend_from_slice(&[0; 16]);
    for t in ["Canon.Inc", "Canon EOS R5", "3-2.2.1", "0000000003817"] {
        d.push(t.len() as u8 + 1);
        t.encode_utf16().chain(std::iter::once(0)).for_each(|u| d.extend_from_slice(&u.to_le_bytes()));
    }
    d
}

fn answer(code: u16, params: &[u32]) -> Option<Vec<u8>> {
    Some(match code {
        0x1001 => device_info(),
        // What the owner's R5 sent over Wi-Fi on 16 Dec 2026.
        0x9116 => words(&[28, 0xC189, 0xD167, 16, 1, 97_000, 115_000, 8, 0]),
        0x1004 => words(&[2, 0x0001_0000, 0x0002_0001]),
        0x1007 => words(&[1, PHOTO]),
        0x1008 => dataset(params[0], 0xB108, 5000, "5R5A0003.CR3", "20261216T144456"),
        0x101B => (0..5000u32).map(|i| i as u8).skip(params[1] as usize).take(params[2] as usize).collect(),
        _ => return None,
    })
}

fn camera(mood: Mood) -> (SocketAddr, Arc<Mutex<Seen>>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = seen.clone();
    thread::spawn(move || {
        for c in server.incoming().flatten() {
            let seen = shared.clone();
            thread::spawn(move || serve(c, mood, &seen));
        }
    });
    (address, seen)
}

fn serve(mut c: TcpStream, mood: Mood, seen: &Mutex<Seen>) -> Option<()> {
    let mut noise = Noise(if let Mood::Noise(s) = mood { s } else { 1 });
    let (kind, body) = read_packet(&mut c)?;
    if kind == INIT_EVENT_REQUEST {
        assert_eq!(body, 7u32.to_le_bytes());
        c.write_all(&packet(INIT_EVENT_ACK, &[])).ok()?;
        if mood == Mood::Pings {
            c.write_all(&packet(PING, &[])).ok()?;
        }
        while let Some((kind, _)) = read_packet(&mut c) {
            seen.lock().unwrap().pongs += usize::from(kind == PONG);
        }
        return None;
    }
    assert_eq!(kind, INIT_COMMAND_REQUEST);
    seen.lock().unwrap().hello = body;
    match mood {
        Mood::NeverApproves => return read_packet(&mut c).map(|_| ()),
        Mood::Refuses => return c.write_all(&packet(INIT_FAIL, &1u32.to_le_bytes())).ok(),
        Mood::Huge => return c.write_all(&words(&[0x7FFF_FFFF, 2])).ok(),
        _ => {}
    }
    let mut ack = words(&[7, 1, 2, 3, 4]);
    ack.extend("EOSR5\0".encode_utf16().flat_map(|u| u.to_le_bytes()));
    ack.extend_from_slice(&words(&[0x10000]));
    c.write_all(&packet(INIT_COMMAND_ACK, &ack)).ok()?;
    loop {
        let (kind, body) = read_packet(&mut c)?;
        if kind == PONG {
            seen.lock().unwrap().pongs += 1;
            continue;
        }
        assert_eq!(kind, REQUEST);
        assert_eq!(body[..4], 1u32.to_le_bytes(), "data to the camera");
        let code = u16::from_le_bytes([body[4], body[5]]);
        let t = u32::from_le_bytes(body[6..10].try_into().unwrap());
        let params: Vec<u32> = body[10..].as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p)).collect();
        {
            let mut s = seen.lock().unwrap();
            s.ops.push((code, t, params.clone()));
            if code == 0x9115 {
                s.event_mode = params == [1];
            }
        }
        let reply = match (answer(code, &params), mood) {
            (Some(d), Mood::TooMuchData) if code == 0x9116 => data_reply(t, &d, 1 << 40),
            (Some(d), Mood::ShortData) if code == 0x9116 => data_reply(t, &d, d.len() as u64 + 9),
            (Some(d), Mood::HangsUp) if code == 0x9116 => {
                let whole = data_reply(t, &d, d.len() as u64);
                return c.write_all(&whole[..whole.len() / 2]).ok();
            }
            (Some(d), Mood::LateEvents) if code == 0x9116 => {
                thread::sleep(Duration::from_millis(700));
                data_reply(t, &d, d.len() as u64)
            }
            (Some(d), _) => data_reply(t, &d, d.len() as u64),
            (None, _) => response(t),
        };
        match mood {
            Mood::Noise(_) if noise.below(3) == 0 => c.write_all(&noise.damage(&reply)).ok()?,
            Mood::Pings => {
                c.write_all(&packet(PING, &[])).ok()?;
                c.write_all(&reply).ok()?;
            }
            _ => c.write_all(&reply).ok()?,
        }
        if code == 0x1003 {
            return Some(());
        }
    }
}

fn quick() -> Limits {
    let ms = Duration::from_millis;
    Limits { connect: ms(1000), permission: ms(100), approval: ms(400), silence: ms(400), reply: ms(2000), close: ms(300) }
}

fn open(mood: Mood) -> (Result<WifiSession, TransportError>, Arc<Mutex<Seen>>) {
    let (address, seen) = camera(mood);
    (connect(address, &CLIENT, &AtomicBool::new(false), &quick()), seen)
}

fn settle(seen: &Mutex<Seen>, done: impl Fn(&Seen) -> bool) {
    let end = Instant::now() + Duration::from_secs(3);
    while !done(&seen.lock().unwrap()) {
        assert!(Instant::now() < end, "timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The whole reading as the worker does it, in the order proven on a real R5.
#[test]
fn reads_the_counter_and_the_photo_and_says_goodbye() {
    for mood in [Mood::Normal, Mood::Pings] {
        let (s, seen) = open(mood);
        let mut s = s.unwrap();
        let reading = count::read(&mut s).unwrap();
        assert_eq!((reading.total, reading.mechanical, reading.precision), (Some(115_000), Some(97_000), Some(Precision::Thousands)));
        let found = photo::find_newest(&mut count::Run::new(&mut s), &reading.operations).unwrap();
        assert_eq!(found.photo.unwrap().name, "5R5A0003.CR3");
        let mut reader = Reader::new(found.target.unwrap());
        let bytes = reader.read(&mut s, 4990, 100).unwrap();
        assert_eq!(bytes, (4990..5000u32).map(|i| i as u8).collect::<Vec<_>>());
        drop(s);
        settle(&seen, |s| s.ops.last().is_some_and(|o| o.0 == 0x1003));
        let seen = seen.lock().unwrap();
        let codes: Vec<u16> = seen.ops.iter().map(|o| o.0).collect();
        assert_eq!(codes, [0x1001, 0x1002, 0x9108, 0x9115, 0x9116, 0x9115, 0x1004, 0x1007, 0x1008, 0x101B, 0x1003]);
        // 0 for GetDeviceInfo and OpenSession, then 1, 2, 3 ...
        assert!(seen.ops.iter().enumerate().all(|(i, o)| o.1 == i.saturating_sub(1) as u32), "{:?}", seen.ops);
        assert!(!seen.event_mode);
        assert_eq!(seen.hello[..16], CLIENT);
        let name: Vec<u8> = "RCount\0".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(seen.hello[16..], [name, words(&[0x10000])].concat());
        assert_eq!(seen.pongs > 5, mood == Mood::Pings);
    }
}

#[test]
fn a_refusal_and_silence_are_told_apart() {
    assert!(matches!(open(Mood::Refuses).0.err(), Some(TransportError::Refused)));
    assert!(matches!(open(Mood::NeverApproves).0.err(), Some(TransportError::NotApproved)));
    assert!(matches!(open(Mood::Huge).0.err(), Some(TransportError::Protocol(_))));
    // Nothing listens there: the device is up, but not waiting for a computer.
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert!(matches!(connect(closed, &CLIENT, &AtomicBool::new(false), &quick()).err(), Some(TransportError::NotWaiting | TransportError::NoAnswer)));
}

#[test]
fn cancel_ends_the_wait_for_approval() {
    let (address, _) = camera(Mood::NeverApproves);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        flag.store(true, Ordering::SeqCst);
    });
    let begun = Instant::now();
    let r = connect(address, &CLIENT, &cancel, &Limits { approval: Duration::from_secs(30), ..quick() });
    assert!(matches!(r.err(), Some(TransportError::Cancelled)));
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn bad_replies_end_the_session_without_more_requests() {
    for mood in [Mood::TooMuchData, Mood::ShortData, Mood::HangsUp] {
        let (s, seen) = open(mood);
        let mut s = s.unwrap();
        assert!(count::read(&mut s).is_err(), "{mood:?}");
        drop(s);
        assert_eq!(seen.lock().unwrap().ops.last().unwrap().0, 0x9116, "{mood:?}");
    }
}

/// A slow answer is given up on, but event mode is still switched off and the
/// late answer is not mistaken for that of a later request.
#[test]
fn event_mode_is_restored_after_a_timeout() {
    let (s, seen) = open(Mood::LateEvents);
    let mut s = s.unwrap();
    assert!(matches!(count::read(&mut s), Err(count::ReadError::Transport(TransportError::Timeout))));
    drop(s);
    settle(&seen, |s| s.ops.last().is_some_and(|o| o.0 == 0x1003));
    assert!(!seen.lock().unwrap().event_mode);
}

/// Damaged replies: no panic, no hang, and nothing outside the allowlist.
#[test]
fn survives_a_noisy_camera() {
    let limits = || Limits { silence: Duration::from_millis(60), close: Duration::from_millis(40), ..quick() };
    let runs: Vec<_> = (1..=120u64)
        .map(|seed| {
            thread::spawn(move || {
                let (address, seen) = camera(Mood::Noise(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
                let Ok(mut s) = connect(address, &CLIENT, &AtomicBool::new(false), &limits()) else { return };
                if let Ok(r) = count::read(&mut s) {
                    let found = photo::find_newest(&mut count::Run::new(&mut s), &r.operations);
                    if let Ok(photo::Lookup { target: Some(t), .. }) = found {
                        let _ = Reader::new(t).read(&mut s, 0, 4096);
                    }
                }
                drop(s);
                const ALLOWED: [u16; 11] = [0x1001, 0x1002, 0x1003, 0x1004, 0x1007, 0x1008, 0x101B, 0x9108, 0x9115, 0x9116, 0x9127];
                assert!(seen.lock().unwrap().ops.iter().all(|o| ALLOWED.contains(&o.0)));
            })
        })
        .collect();
    runs.into_iter().for_each(|r| r.join().unwrap());
}
