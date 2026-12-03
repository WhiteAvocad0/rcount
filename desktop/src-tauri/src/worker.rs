//! The one thread that owns the camera session.
//!
//! Reading the exact count from a photo takes several Tauri commands
//! (`read_camera`, then a few `read_photo_range`), and all of them must use
//! the same PTP session. Sessions cannot move between threads on every
//! platform (the Windows one holds COM objects and is not `Send`), and Tauri
//! runs each command on whichever pool thread is free. So one dedicated
//! thread opens the session, keeps it, and serves requests from a channel.
//! On macOS the session itself still forwards each operation to the main
//! thread (transport/macos.rs); this thread is only its single caller.
//!
//! The session is closed (dropped, on this thread) when:
//! - `close_camera` asks for it,
//! - a new `read_camera` starts,
//! - the newest photo is missing or not parseable (nothing more to read),
//! - any range read fails, including a refused over-limit request,
//! - no request arrived for [`IDLE_CLOSE`],
//! - the app drops the [`Worker`].

use crate::count::{self, ReadError, Reading};
use crate::photo::{self, Photo, PhotoError, Reader};
use crate::transport::{Session, TransportError};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How long an open photo session may sit unused before it is closed.
pub const IDLE_CLOSE: Duration = Duration::from_secs(20);

/// What `read_camera` produced.
pub struct Outcome {
    pub reading: Result<Reading, ReadError>,
    pub photo: Option<Photo>,
    /// Why there is no photo, when the counters were read but `photo` is `None`.
    pub photo_note: Option<String>,
}

enum Job {
    Read { id: String, reply: Sender<Outcome> },
    Range { offset: u64, length: u64, reply: Sender<Result<Vec<u8>, PhotoError>> },
    Close { reply: Sender<()> },
}

/// A session kept open for range reads of one photo.
struct Open {
    session: Box<dyn Session>,
    reader: Reader,
    last_used: Instant,
}

/// Handle to the worker thread. Cheap to share; requests are served in order.
pub struct Worker {
    jobs: Sender<Job>,
}

impl Worker {
    /// Starts the thread. `open` is called on it for every `read_camera`.
    pub fn spawn<F>(open: F, idle: Duration) -> Self
    where
        F: Fn(&str) -> Result<Box<dyn Session>, TransportError> + Send + 'static,
    {
        let (jobs, rx) = mpsc::channel();
        // If the thread cannot start, `rx` is dropped and every request
        // answers "worker stopped" instead of hanging.
        let _ = std::thread::Builder::new().name("rcount-camera".into()).spawn(move || serve(rx, open, idle));
        Self { jobs }
    }

    fn ask<R>(&self, job: impl FnOnce(Sender<R>) -> Job) -> Option<R> {
        let (reply, answer) = mpsc::channel();
        self.jobs.send(job(reply)).ok()?;
        answer.recv().ok()
    }

    /// Reads the counters and looks for the newest photo. Leaves the session
    /// open only when that photo is parseable.
    pub fn read_camera(&self, id: String) -> Outcome {
        self.ask(|reply| Job::Read { id, reply }).unwrap_or_else(|| Outcome {
            reading: Err(TransportError::Os("the camera worker stopped".into()).into()),
            photo: None,
            photo_note: None,
        })
    }

    /// Reads bytes of the photo found by the last `read_camera`.
    pub fn read_photo_range(&self, offset: u64, length: u64) -> Result<Vec<u8>, PhotoError> {
        self.ask(|reply| Job::Range { offset, length, reply })
            .unwrap_or_else(|| Err(TransportError::Os("the camera worker stopped".into()).into()))
    }

    /// Closes the session if one is open. Always safe to call.
    pub fn close_camera(&self) {
        let _ = self.ask(|reply| Job::Close { reply });
    }
}

fn serve<F>(rx: Receiver<Job>, open: F, idle: Duration)
where
    F: Fn(&str) -> Result<Box<dyn Session>, TransportError>,
{
    let mut current: Option<Open> = None;
    loop {
        let job = match &current {
            None => match rx.recv() {
                Ok(job) => job,
                Err(_) => return,
            },
            Some(o) => match rx.recv_timeout(idle.saturating_sub(o.last_used.elapsed())) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    current = None; // idle: close the session
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return, // drops `current`
            },
        };
        match job {
            Job::Read { id, reply } => {
                // Close any earlier session first: one camera, one session.
                drop(current.take());
                let (outcome, kept) = read(&open, &id);
                current = kept;
                let _ = reply.send(outcome);
            }
            Job::Range { offset, length, reply } => {
                let result = match current.as_mut() {
                    None => Err(PhotoError::NoPhotoOpen),
                    Some(o) => {
                        let r = o.reader.read(o.session.as_mut(), offset, length);
                        o.last_used = Instant::now();
                        r
                    }
                };
                if result.is_err() {
                    current = None;
                }
                let _ = reply.send(result);
            }
            Job::Close { reply } => {
                current = None;
                let _ = reply.send(());
            }
        }
    }
}

fn read<F>(open: &F, id: &str) -> (Outcome, Option<Open>)
where
    F: Fn(&str) -> Result<Box<dyn Session>, TransportError>,
{
    let failed = |e: ReadError| (Outcome { reading: Err(e), photo: None, photo_note: None }, None);
    let mut session = match open(id) {
        Ok(s) => s,
        Err(e) => return failed(e.into()),
    };
    // Event mode is off again when this returns, as the photo lookup needs.
    let mut reading = match count::read(session.as_mut()) {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let mut run = count::Run::new(session.as_mut());
    let lookup = photo::find_newest(&mut run, &reading.operations);
    reading.log.append(&mut run.log);
    match lookup {
        // The counters were read; a failed photo lookup must not discard them.
        Err(e) => (
            Outcome { reading: Ok(reading), photo: None, photo_note: Some(format!("Looking for the newest photo failed: {e}.")) },
            None,
        ),
        Ok(found) => {
            let kept = found.target.map(|target| Open { session, reader: Reader::new(target), last_used: Instant::now() });
            (Outcome { reading: Ok(reading), photo: found.photo, photo_note: found.note }, kept)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photo::tests::{Card, PHOTO_OPS};
    use crate::ptp::{Operation, Reply, RC_OK};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Probe {
        opened: AtomicUsize,
        closed: AtomicUsize,
        sent: Mutex<Vec<u16>>,
    }

    impl Probe {
        fn open_now(&self) -> usize {
            self.opened.load(Ordering::SeqCst) - self.closed.load(Ordering::SeqCst)
        }
        fn count(&self, code: u16) -> usize {
            self.sent.lock().unwrap().iter().filter(|c| **c == code).count()
        }
    }

    /// A camera: DeviceInfo without the EOS event channel, plus a card.
    struct Camera {
        card: Card,
        probe: Arc<Probe>,
    }

    impl Session for Camera {
        fn send(&mut self, o: &Operation) -> Result<Reply, TransportError> {
            self.probe.sent.lock().unwrap().push(o.code());
            if o.code() == 0x1001 {
                return Ok(Reply { code: RC_OK, data: device_info(&PHOTO_OPS) });
            }
            self.card.send(o)
        }
    }

    impl Drop for Camera {
        fn drop(&mut self) {
            self.probe.closed.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn device_info(ops: &[u16]) -> Vec<u8> {
        let mut d = vec![100, 0, 11, 0, 0, 0, 100, 0, 0, 0, 0];
        d.extend_from_slice(&(ops.len() as u32).to_le_bytes());
        ops.iter().for_each(|o| d.extend_from_slice(&o.to_le_bytes()));
        d.extend_from_slice(&[0; 16]);
        for t in ["Canon Inc.", "Canon EOS R5", "3-2.2.1", "0000000003817"] {
            let u: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
            d.push(u.len() as u8);
            u.iter().for_each(|x| d.extend_from_slice(&x.to_le_bytes()));
        }
        d
    }

    /// A worker whose camera holds one file with the given name.
    fn worker(name: &'static str, idle: Duration) -> (Worker, Arc<Probe>) {
        let probe = Arc::new(Probe::default());
        let p = probe.clone();
        let w = Worker::spawn(
            move |id| {
                if id != "r5" {
                    return Err(TransportError::NoCamera);
                }
                p.opened.fetch_add(1, Ordering::SeqCst);
                let mut card = Card::default();
                card.add(7, 0x0001_0001, 0x3000, name, "20261203T140509", (0..=255).collect());
                Ok(Box::new(Camera { card, probe: p.clone() }) as Box<dyn Session>)
            },
            idle,
        );
        (w, probe)
    }

    const LONG: Duration = Duration::from_secs(600);

    #[test]
    fn keeps_one_session_open_across_range_reads_until_closed() {
        let (w, probe) = worker("5R5A0001.CR3", LONG);
        let out = w.read_camera("r5".into());
        let photo = out.photo.unwrap();
        assert!(photo.parseable && out.photo_note.is_none());
        assert_eq!((photo.name.as_str(), photo.size), ("5R5A0001.CR3", 256));
        // The report log covers the photo lookup too.
        let log: Vec<_> = out.reading.unwrap().log.into_iter().map(|l| l.code).collect();
        assert_eq!(log, ["0x1001", "0x1004", "0x1007", "0x1008"]);
        assert_eq!(probe.open_now(), 1);

        assert_eq!(w.read_photo_range(0, 4).unwrap(), [0, 1, 2, 3]);
        assert_eq!(w.read_photo_range(250, 100).unwrap(), [250, 251, 252, 253, 254, 255]);
        assert_eq!((probe.opened.load(Ordering::SeqCst), probe.open_now()), (1, 1));

        w.close_camera();
        assert_eq!(probe.open_now(), 0);
        assert!(matches!(w.read_photo_range(0, 4), Err(PhotoError::NoPhotoOpen)));
        w.close_camera(); // closing twice is harmless
        assert_eq!(probe.count(0x101B), 2);
    }

    #[test]
    fn closes_at_once_when_the_newest_photo_cannot_be_parsed() {
        let (w, probe) = worker("5R5A0001.HIF", LONG);
        let out = w.read_camera("r5".into());
        assert!(out.reading.is_ok());
        assert!(!out.photo.unwrap().parseable);
        assert_eq!(probe.open_now(), 0);
        assert!(matches!(w.read_photo_range(0, 4), Err(PhotoError::NoPhotoOpen)));
        assert_eq!(probe.count(0x101B), 0);
    }

    #[test]
    fn closes_when_there_is_no_photo_and_says_why() {
        let (w, probe) = worker("5R5A0001.MP4", LONG);
        let out = w.read_camera("r5".into());
        assert!(out.reading.is_ok() && out.photo.is_none());
        assert!(out.photo_note.unwrap().contains("no photos"));
        assert_eq!(probe.open_now(), 0);
    }

    #[test]
    fn closes_after_a_refused_range_and_before_a_new_read() {
        let (w, probe) = worker("IMG_0001.JPG", LONG);
        w.read_camera("r5".into());
        assert!(matches!(w.read_photo_range(0, photo::MAX_RANGE_BYTES + 1), Err(PhotoError::RangeTooLarge)));
        assert_eq!(probe.open_now(), 0);

        w.read_camera("r5".into());
        w.read_camera("r5".into());
        // The second read closed the first session before opening its own.
        assert_eq!((probe.opened.load(Ordering::SeqCst), probe.open_now()), (3, 1));
        drop(w);
        wait_until(|| probe.open_now() == 0);
    }

    #[test]
    fn an_open_failure_is_reported_and_leaves_nothing_open() {
        let (w, probe) = worker("IMG_0001.JPG", LONG);
        let out = w.read_camera("other".into());
        assert!(matches!(out.reading, Err(ReadError::Transport(TransportError::NoCamera))));
        assert!(out.photo.is_none());
        assert_eq!(probe.opened.load(Ordering::SeqCst), 0);
    }

    /// A camera that answers every operation with random bytes, lies about
    /// lengths and sometimes drops the connection.
    struct Hostile {
        noise: crate::ptp::tests::Noise,
        sent: Vec<Operation>,
        /// Whether the last SetEventMode that reached the camera was "on".
        event_mode: bool,
    }

    impl Session for Hostile {
        fn send(&mut self, o: &Operation) -> Result<Reply, TransportError> {
            self.sent.push(o.clone());
            assert!(self.sent.len() < 2_000, "the workflow does not stop");
            if self.noise.below(40) == 0 {
                return Err(if self.noise.below(2) == 0 { TransportError::Timeout } else { TransportError::Disconnected });
            }
            if o.code() == 0x9115 {
                self.event_mode = o.params() == [1];
            }
            let code = if self.noise.below(8) == 0 { self.noise.next() as u16 } else { RC_OK };
            let data = match (o.code(), self.noise.below(3)) {
                // Mostly a camera that passes the first checks, to get further in.
                (0x1001, 0 | 1) => self.noise.damage(&device_info(&[0x1001, 0x1004, 0x1007, 0x1008, 0x101B, 0x9108, 0x9115, 0x9116, 0x9127])),
                (0x1008, 0 | 1) => {
                    let name = ["A.CR3", "B.JPG", "C.HIF", "D.MP4", ""][self.noise.below(5)];
                    let valid = crate::ptp::object_info::tests::dataset(self.noise.next() as u32, 0x3801, self.noise.next() as u32, name, "20261203T140509");
                    self.noise.damage(&valid)
                }
                (0x1004 | 0x1007, 0 | 1) => {
                    let n = self.noise.below(200) as u32;
                    let mut d = n.to_le_bytes().to_vec();
                    (0..n).for_each(|_| d.extend_from_slice(&(self.noise.next() as u32).to_le_bytes()));
                    self.noise.damage(&d)
                }
                // More bytes than were asked for, or fewer.
                (0x101B, _) => vec![0xA5; self.noise.below(o.params()[2] as usize + 16)],
                _ => self.noise.bytes(400),
            };
            Ok(Reply { code, data })
        }
    }

    /// The whole workflow against hostile replies: no panic, a bounded number
    /// of operations, nothing outside the allowlist, range reads never larger
    /// than asked, and event mode never left on while the camera still answers.
    #[test]
    fn the_workflow_survives_a_hostile_camera() {
        for seed in 1..=3_000u64 {
            let mut cam = Hostile { noise: crate::ptp::tests::Noise(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)), sent: vec![], event_mode: false };
            let reading = count::read(&mut cam);
            let restore_failed = cam.sent.last().is_some_and(|o| o.code() == 0x9115 && o.params() == [0]);
            // Left on only if the restore itself was sent last and got no answer.
            assert!(!cam.event_mode || restore_failed, "seed {seed}: event mode left on");
            if let Ok(reading) = reading {
                assert!(reading.serial_hint.as_ref().is_none_or(|h| h.chars().count() == 4));
                let lookup = photo::find_newest(&mut count::Run::new(&mut cam), &reading.operations);
                if let Ok(photo::Lookup { target: Some(target), .. }) = lookup {
                    let mut reader = Reader::new(target);
                    for _ in 0..40 {
                        let (offset, length) = match cam.noise.below(4) {
                            0 => (cam.noise.next(), cam.noise.next()),
                            1 => (u64::from(target.size).saturating_sub(cam.noise.below(64) as u64), cam.noise.below(4096) as u64),
                            2 => (cam.noise.below(1 << 20) as u64, cam.noise.below(3 << 20) as u64),
                            _ => (cam.noise.below(1 << 20) as u64, cam.noise.below(4096) as u64),
                        };
                        if let Ok(bytes) = reader.read(&mut cam, offset, length) {
                            assert!(bytes.len() as u64 <= length.min(u64::from(target.size).saturating_sub(offset)));
                        }
                    }
                }
            }
            const ALLOWED: [u16; 9] = [0x1001, 0x1004, 0x1007, 0x1008, 0x101B, 0x9108, 0x9115, 0x9116, 0x9127];
            for o in &cam.sent {
                assert!(ALLOWED.contains(&o.code()), "seed {seed}: 0x{:04X}", o.code());
                assert!(o.code() != 0x101B || o.params()[2] <= crate::ptp::MAX_PARTIAL_BYTES);
                assert!(o.code() != 0x9127 || [0xD1AC, 0xD167].contains(&o.params()[0]));
            }
        }
    }

    fn wait_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn closes_the_session_after_the_idle_time() {
        let (w, probe) = worker("5R5A0001.CR3", Duration::from_millis(300));
        assert!(w.read_camera("r5".into()).photo.is_some());
        assert_eq!(w.read_photo_range(0, 1).unwrap(), [0]);
        wait_until(|| probe.open_now() == 0);
        assert_eq!(probe.opened.load(Ordering::SeqCst), 1);
        assert!(matches!(w.read_photo_range(0, 1), Err(PhotoError::NoPhotoOpen)));
        // The worker is still alive for the next read.
        assert!(w.read_camera("r5".into()).photo.is_some());
        assert_eq!(probe.open_now(), 1);
    }
}
