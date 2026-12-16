//! PTP/IP (CIPA DC-005): the PTP operations of ptp/mod.rs over two TCP
//! connections to a Canon camera.
//!
//! The order is the one proven on a real EOS R5: command connection and
//! Init_Command_Request, the owner's OK on the camera, event connection,
//! GetDeviceInfo, OpenSession, then everything else, CloseSession at the end.
//! OpenSession and CloseSession are the only operations built here.
//!
//! Everything the camera sends is untrusted: lengths are checked before the
//! bytes are read, replies are bounded, and every wait has a deadline.

use crate::ptp::{op, Operation, Reply, MAX_REPLY_BYTES};
use crate::transport::{Session, TransportError};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const PORT: u16 = 15740;
/// The name the camera shows and remembers.
const NAME: &str = "RCount";

const INIT_COMMAND_REQUEST: u32 = 1;
const INIT_COMMAND_ACK: u32 = 2;
const INIT_EVENT_REQUEST: u32 = 3;
const INIT_EVENT_ACK: u32 = 4;
const INIT_FAIL: u32 = 5;
const REQUEST: u32 = 6;
const RESPONSE: u32 = 7;
const START_DATA: u32 = 9;
const DATA: u32 = 10;
const END_DATA: u32 = 12;
const PING: u32 = 13;
const PONG: u32 = 14;

/// Handshake and event packets.
const MAX_SMALL_PACKET: usize = 4096;
const MAX_PACKET: usize = MAX_REPLY_BYTES + 12;
/// "Length not known in advance", in a Start_Data packet.
const UNKNOWN_LENGTH: u64 = u64::MAX;
/// How long one read waits before the other connection and the Cancel button get a turn.
const TICK: Duration = Duration::from_millis(50);

/// How long to wait for what.
pub struct Limits {
    pub connect: Duration,
    /// While the system refuses the connection: macOS does, until the user
    /// has answered its question about the local network.
    pub permission: Duration,
    pub approval: Duration,
    /// Silence in the middle of one reply.
    pub silence: Duration,
    /// One whole reply.
    pub reply: Duration,
    pub close: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(6),
            permission: Duration::from_secs(45),
            approval: Duration::from_secs(120),
            silence: Duration::from_secs(15),
            reply: Duration::from_secs(60),
            close: Duration::from_secs(3),
        }
    }
}

fn protocol(what: impl Into<String>) -> TransportError {
    TransportError::Protocol(what.into())
}

/// One TCP connection, cut into packets. An incomplete packet stays buffered,
/// so a wait that ends early never loses the framing.
struct Channel {
    sock: TcpStream,
    buf: Vec<u8>,
    limit: usize,
}

impl Channel {
    fn new(sock: TcpStream) -> Result<Self, TransportError> {
        let set = |r: std::io::Result<()>| r.map_err(|_| TransportError::Disconnected);
        set(sock.set_nodelay(true))?;
        set(sock.set_read_timeout(Some(TICK)))?;
        set(sock.set_write_timeout(Some(Duration::from_secs(5))))?;
        Ok(Self { sock, buf: Vec::new(), limit: MAX_SMALL_PACKET })
    }

    fn word(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.buf.get(at..at + 4)?.try_into().ok()?))
    }

    /// The length of the packet at the front of the buffer, once it is known.
    fn length(&self) -> Result<Option<usize>, TransportError> {
        match self.word(0).map(|n| n as usize) {
            Some(n) if !(8..=self.limit).contains(&n) => Err(protocol(format!("a packet of {n} bytes"))),
            n => Ok(n),
        }
    }

    /// The next complete packet already received, as (type, body).
    fn packet(&mut self) -> Result<Option<(u32, Vec<u8>)>, TransportError> {
        let (Some(length), Some(kind)) = (self.length()?, self.word(4)) else { return Ok(None) };
        if self.buf.len() < length {
            return Ok(None);
        }
        let body = self.buf[8..length].to_vec();
        self.buf.drain(..length);
        Ok(Some((kind, body)))
    }

    /// Reads once, never past the current packet. True when something came.
    fn fill(&mut self) -> Result<bool, TransportError> {
        let missing = match self.length()? {
            Some(n) if self.buf.len() >= 8 => n - self.buf.len().min(n),
            _ => 8 - self.buf.len(),
        };
        let mut chunk = [0u8; 64 * 1024];
        let want = missing.clamp(1, chunk.len());
        match self.sock.read(&mut chunk[..want]) {
            Ok(0) => Err(TransportError::Disconnected),
            Ok(n) => {
                self.buf.extend_from_slice(&chunk[..n]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(false),
            Err(_) => Err(TransportError::Disconnected),
        }
    }

    fn write(&mut self, kind: u32, body: &[u8]) -> Result<(), TransportError> {
        let mut packet = Vec::with_capacity(8 + body.len());
        packet.extend_from_slice(&((8 + body.len()) as u32).to_le_bytes());
        packet.extend_from_slice(&kind.to_le_bytes());
        packet.extend_from_slice(body);
        self.sock.write_all(&packet).map_err(|_| TransportError::Disconnected)
    }

    /// Handshake only: the next packet that is not a ping.
    fn wait(&mut self, limit: Duration, cancel: &AtomicBool) -> Result<Option<(u32, Vec<u8>)>, TransportError> {
        let deadline = Instant::now() + limit;
        loop {
            match self.packet()? {
                Some((PING, _)) => self.write(PONG, &[])?,
                Some(packet) => return Ok(Some(packet)),
                None if cancel.load(Ordering::SeqCst) => return Err(TransportError::Cancelled),
                None if Instant::now() >= deadline => return Ok(None),
                None => {
                    self.fill()?;
                }
            }
        }
    }

    /// Unread data at close makes TCP reset the connection, and a reset can
    /// destroy the last command before the camera sees it. So: say goodbye,
    /// then discard what still arrives, for at most half a second.
    fn close(&mut self) {
        if self.sock.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut sink = [0u8; 4096];
        while Instant::now() < deadline {
            match self.sock.read(&mut sink) {
                Ok(0) => return,
                Err(e) if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => return,
                _ => {}
            }
        }
    }
}

fn tcp(address: SocketAddr, cancel: &AtomicBool, limits: &Limits) -> Result<Channel, TransportError> {
    let deadline = Instant::now() + limits.permission;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(TransportError::Cancelled);
        }
        match TcpStream::connect_timeout(&address, limits.connect) {
            Ok(sock) => return Channel::new(sock),
            Err(e) => match e.kind() {
                ErrorKind::ConnectionRefused => return Err(TransportError::NotWaiting),
                // The system itself said no, so nothing has reached the camera
                // and asking again costs none of its patience.
                ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::PermissionDenied => {
                    if Instant::now() >= deadline {
                        return Err(TransportError::Blocked);
                    }
                    std::thread::sleep(Duration::from_millis(500).min(limits.permission));
                }
                _ => return Err(TransportError::NoAnswer),
            },
        }
    }
}

/// Connects and waits for the owner to press OK on the camera.
pub fn connect(address: SocketAddr, client: &[u8; 16], cancel: &AtomicBool, limits: &Limits) -> Result<WifiSession, TransportError> {
    let mut command = tcp(address, cancel, limits)?;
    let mut hello = client.to_vec();
    NAME.encode_utf16().chain(std::iter::once(0)).for_each(|u| hello.extend_from_slice(&u.to_le_bytes()));
    hello.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    command.write(INIT_COMMAND_REQUEST, &hello)?;
    let connection = match command.wait(limits.approval, cancel)? {
        None => return Err(TransportError::NotApproved),
        Some((INIT_FAIL, _)) => return Err(TransportError::Refused),
        // Connection number, then the camera's own id and name, which are not used.
        Some((INIT_COMMAND_ACK, body)) if body.len() >= 20 => body[..4].to_vec(),
        Some((kind, _)) => return Err(protocol(format!("packet type {kind} instead of an answer to the greeting"))),
    };

    let mut event = tcp(address, cancel, limits)?;
    event.write(INIT_EVENT_REQUEST, &connection)?;
    match event.wait(limits.connect, cancel)? {
        None => return Err(TransportError::Timeout),
        Some((INIT_EVENT_ACK, _)) => {}
        Some((INIT_FAIL, _)) => return Err(TransportError::Refused),
        Some((kind, _)) => return Err(protocol(format!("packet type {kind} on the event connection"))),
    }
    // From here on it is only looked at in passing, for pings.
    event.sock.set_nonblocking(true).map_err(|_| TransportError::Disconnected)?;
    command.limit = MAX_PACKET;
    Ok(WifiSession { command, event: Some(event), transaction: 0, opened: false, broken: false, silence: limits.silence, reply: limits.reply, close: limits.close })
}

pub struct WifiSession {
    command: Channel,
    /// None once it failed: Canon reports changes through GetEvent, so this
    /// connection only matters for its pings.
    event: Option<Channel>,
    transaction: u32,
    opened: bool,
    /// The framing can no longer be trusted: nothing more is sent.
    broken: bool,
    silence: Duration,
    reply: Duration,
    close: Duration,
}

impl WifiSession {
    fn request(&mut self, code: u16, params: &[u32], silence: Duration, limit: Duration) -> Result<Reply, TransportError> {
        if self.broken {
            return Err(TransportError::Disconnected);
        }
        let mut body = Vec::with_capacity(10 + 4 * params.len());
        body.extend_from_slice(&1u32.to_le_bytes()); // no data, or data from the camera; never data to it
        body.extend_from_slice(&code.to_le_bytes());
        body.extend_from_slice(&self.transaction.to_le_bytes());
        params.iter().for_each(|p| body.extend_from_slice(&p.to_le_bytes()));
        let result = self.command.write(REQUEST, &body).and_then(|()| self.answer(silence, limit));
        // A late answer is skipped by its number, so a timeout is survivable.
        self.broken = matches!(&result, Err(e) if !matches!(e, TransportError::Timeout));
        result
    }

    fn answer(&mut self, silence: Duration, limit: Duration) -> Result<Reply, TransportError> {
        let end = Instant::now() + limit;
        let mut quiet = Instant::now() + silence;
        let mut data = Vec::new();
        let mut announced: Option<u64> = None;
        let mut ended = false;
        loop {
            let Some((kind, body)) = self.command.packet()? else {
                if Instant::now() >= end.min(quiet) {
                    return Err(TransportError::Timeout);
                }
                self.answer_pings();
                if self.command.fill()? {
                    quiet = Instant::now() + silence;
                }
                continue;
            };
            let at = match kind {
                PING => {
                    self.command.write(PONG, &[])?;
                    continue;
                }
                RESPONSE => 2,
                START_DATA | DATA | END_DATA => 0,
                _ => return Err(protocol(format!("packet type {kind} in a reply"))),
            };
            let word = |at: usize| body.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
            match word(at) {
                None => return Err(protocol("a packet that is too short")),
                Some(n) if n < self.transaction => continue, // the late end of a request given up on
                Some(n) if n > self.transaction => return Err(protocol("an answer to a request never sent")),
                Some(_) => {}
            }
            match kind {
                RESPONSE => {
                    let whole = announced.is_none_or(|n| ended && (n == UNKNOWN_LENGTH || n == data.len() as u64));
                    if !whole {
                        return Err(protocol("less data than it announced"));
                    }
                    return Ok(Reply { code: u16::from_le_bytes([body[0], body[1]]), data });
                }
                START_DATA => {
                    let (Some(low), None) = (word(4), announced) else { return Err(protocol("a damaged start of data")) };
                    let length = u64::from(low) | u64::from(word(8).unwrap_or(0)) << 32;
                    if length != UNKNOWN_LENGTH && length > MAX_REPLY_BYTES as u64 {
                        return Err(protocol("more data than one reply may hold"));
                    }
                    announced = Some(length);
                }
                _ => {
                    if announced.is_none() || ended || data.len() + body.len() - 4 > MAX_REPLY_BYTES {
                        return Err(protocol("more data than it announced"));
                    }
                    data.extend_from_slice(&body[4..]);
                    ended = kind == END_DATA;
                }
            }
        }
    }

    fn answer_pings(&mut self) {
        let Some(event) = self.event.as_mut() else { return };
        let mut look = || -> Result<(), TransportError> {
            event.fill()?;
            while let Some((kind, _)) = event.packet()? {
                if kind == PING {
                    event.write(PONG, &[])?;
                }
            }
            Ok(())
        };
        if look().is_err() {
            self.event = None;
        }
    }
}

impl Session for WifiSession {
    fn send(&mut self, o: &Operation) -> Result<Reply, TransportError> {
        if !self.opened && o.code() != op::GET_DEVICE_INFO {
            self.opened = true; // before the answer: the camera may have opened it and the answer got lost
            let reply = self.request(op::OPEN_SESSION, &[1], self.silence, self.reply)?;
            if !reply.ok() {
                return Err(protocol(format!("0x{:04X} to OpenSession", reply.code)));
            }
        }
        if self.opened {
            self.transaction += 1; // what came before the session, and OpenSession itself, carry 0
        }
        self.request(o.code(), o.params(), self.silence, self.reply)
    }
}

impl Drop for WifiSession {
    fn drop(&mut self) {
        if self.opened && !self.broken {
            self.transaction += 1;
            let _ = self.request(op::CLOSE_SESSION, &[], self.close, self.close);
        }
        self.command.close();
        if let Some(event) = self.event.as_mut() {
            let _ = event.sock.set_nonblocking(false);
            event.close();
        }
    }
}

#[cfg(test)]
mod tests;
