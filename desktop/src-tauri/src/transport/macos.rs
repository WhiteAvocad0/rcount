//! macOS transport: ImageCaptureCore PTP pass-through.
//!
//! `ICDeviceBrowser` finds cameras, `requestOpenSession` opens one, and
//! `requestSendPTPCommand:outData:completion:` sends each [`Operation`] with
//! `outData: nil`, so no data-out phase can exist here either. No driver is
//! replaced and the USB interface is never claimed directly.
//!
//! # Threading
//!
//! ImageCaptureCore delivers its delegate callbacks on the main run loop, and
//! its objects are not safe to share between threads. The callers
//! ([`list`], [`open`], [`Session::send`]) run on a tokio blocking thread.
//!
//! So every ImageCaptureCore object lives on the main thread only, in a
//! `thread_local` that is touched solely from blocks dispatched to the main
//! queue (which Tauri's `NSApplication` run loop drains). A caller posts a
//! block, then waits on an `mpsc` channel with a deadline. Only plain data
//! (`String`, `Vec<u8>`, `Arc<Link>`) crosses threads. A private run loop on
//! the worker thread was rejected: it would work only for as long as that
//! thread lived, and tokio does not promise the same thread for the next call.
//!
//! Calling these functions from the main thread itself would wait on a block
//! that can never run, so that is refused up front instead of deadlocking.
//!
//! Each wait happens once with a fixed deadline. Nothing is retried.

use super::{Candidate, Session, TransportError, CANON_USB_VENDOR};
use crate::ptp::{Operation, Reply, MAX_REPLY_BYTES};
use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_foundation::{NSData, NSError, NSObject, NSObjectProtocol};
use objc2_image_capture_core::{
    ICCameraDevice, ICCameraDeviceCanAcceptPTPCommands, ICDevice, ICDeviceBrowser,
    ICDeviceBrowserDelegate, ICDeviceDelegate, ICDeviceLocationTypeMask, ICDeviceTypeMask,
};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the main thread may take to run one posted block.
const MAIN_THREAD_WAIT: Duration = Duration::from_secs(3);
const BROWSE_WAIT: Duration = Duration::from_secs(3);
const OPEN_WAIT: Duration = Duration::from_secs(10);
const COMMAND_WAIT: Duration = Duration::from_secs(10);
const CLOSE_WAIT: Duration = Duration::from_secs(3);

// ImageCaptureCore error codes (ImageCaptureConstants.h).
const IC_SESSION_ALREADY_OPEN: isize = -21347;
const IC_CLOSED_SESSION_SUDDENLY: isize = -21349;
const IC_COMMUNICATION_TIMED_OUT: isize = -9923;
const IC_DEVICE_FAILED_TO_OPEN_SESSION: isize = -9927;
const IC_DEVICE_IS_BUSY_ENUMERATING: isize = -9954;

const BUSY_HINT: &str =
    "Quit EOS Utility, Photos, Image Capture and any other camera app, then try again";

/// What the main thread reports to a waiting caller.
enum Event {
    Opened(Result<(), TransportError>),
    Reply(Result<Reply, TransportError>),
    Closed,
    Removed,
}

/// The thread-safe half of one session: how the main thread reaches the
/// caller that is currently waiting on it.
#[derive(Default)]
struct Link {
    removed: AtomicBool,
    waiter: Mutex<Option<Sender<Event>>>,
}

impl Link {
    fn listen(&self) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        *self.waiter.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        rx
    }
    fn sender(&self) -> Option<Sender<Event>> {
        self.waiter.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn notify(&self, event: Event) {
        if let Some(tx) = self.sender() {
            let _ = tx.send(event);
        }
    }
}

/// Main-thread state, owned by the delegate.
#[derive(Default)]
struct State {
    /// Canon cameras the browser currently reports.
    cameras: Vec<(String, Retained<ICCameraDevice>)>,
    /// The browser has finished its first pass over local devices.
    enumerated: bool,
    list_waiters: Vec<Sender<()>>,
    /// Sessions this app has requested and not yet seen closed, by device UUID.
    links: HashMap<String, Arc<Link>>,
}

impl State {
    fn camera(&self, id: &str) -> Option<Retained<ICCameraDevice>> {
        self.cameras.iter().find(|(uuid, _)| uuid == id).map(|(_, cam)| cam.clone())
    }
    fn wake_listers(&mut self) {
        for tx in self.list_waiters.drain(..) {
            let _ = tx.send(());
        }
    }
}

fn uuid_of(device: &ICDevice) -> Option<String> {
    unsafe { device.UUIDString() }.map(|s| s.to_string())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; the class is only
    // created and used on the main thread and does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RCountCameraDelegate"]
    #[ivars = RefCell<State>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl ICDeviceBrowserDelegate for Delegate {
        #[unsafe(method(deviceBrowser:didAddDevice:moreComing:))]
        fn browser_did_add(&self, _browser: &ICDeviceBrowser, device: &ICDevice, more_coming: bool) {
            if unsafe { device.usbVendorID() } != i32::from(CANON_USB_VENDOR) {
                return;
            }
            let (Some(uuid), Some(camera)) = (uuid_of(device), device.downcast_ref::<ICCameraDevice>())
            else {
                return;
            };
            let mut state = self.ivars().borrow_mut();
            if state.camera(&uuid).is_none() {
                state.cameras.push((uuid, camera.retain()));
            }
            if !more_coming {
                state.wake_listers();
            }
        }

        #[unsafe(method(deviceBrowser:didRemoveDevice:moreGoing:))]
        fn browser_did_remove(&self, _browser: &ICDeviceBrowser, device: &ICDevice, _more_going: bool) {
            self.removed(device);
        }

        #[unsafe(method(deviceBrowserDidEnumerateLocalDevices:))]
        fn browser_did_enumerate(&self, _browser: &ICDeviceBrowser) {
            let mut state = self.ivars().borrow_mut();
            state.enumerated = true;
            state.wake_listers();
        }
    }

    unsafe impl ICDeviceDelegate for Delegate {
        #[unsafe(method(device:didOpenSessionWithError:))]
        fn device_did_open(&self, device: &ICDevice, error: Option<&NSError>) {
            let link = uuid_of(device).and_then(|uuid| {
                let mut state = self.ivars().borrow_mut();
                if error.is_some() {
                    state.links.remove(&uuid)
                } else {
                    state.links.get(&uuid).cloned()
                }
            });
            match (link, error) {
                (Some(link), None) => link.notify(Event::Opened(Ok(()))),
                (Some(link), Some(e)) => link.notify(Event::Opened(Err(open_error(e)))),
                // The caller stopped waiting; do not keep a late session open.
                (None, None) => unsafe { device.requestCloseSession() },
                (None, Some(_)) => {}
            }
        }

        #[unsafe(method(device:didCloseSessionWithError:))]
        fn device_did_close(&self, device: &ICDevice, _error: Option<&NSError>) {
            let link = uuid_of(device).and_then(|uuid| self.ivars().borrow_mut().links.remove(&uuid));
            if let Some(link) = link {
                link.notify(Event::Closed);
            }
        }

        #[unsafe(method(didRemoveDevice:))]
        fn device_did_remove(&self, device: &ICDevice) {
            self.removed(device);
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(State::default()));
        unsafe { msg_send![super(this), init] }
    }

    fn removed(&self, device: &ICDevice) {
        let Some(uuid) = uuid_of(device) else { return };
        let link = {
            let mut state = self.ivars().borrow_mut();
            state.cameras.retain(|(id, _)| *id != uuid);
            state.links.remove(&uuid)
        };
        if let Some(link) = link {
            link.removed.store(true, Ordering::SeqCst);
            link.notify(Event::Removed);
        }
    }
}

/// The browser and its delegate. Created on first use, kept for the life of
/// the app so that device add/remove notifications stay current.
struct Main {
    _browser: Retained<ICDeviceBrowser>,
    delegate: Retained<Delegate>,
}

thread_local! {
    static MAIN: OnceCell<Main> = const { OnceCell::new() };
}

fn start_browser(mtm: MainThreadMarker) -> Main {
    let delegate = Delegate::new(mtm);
    unsafe {
        let browser: Retained<ICDeviceBrowser> = msg_send![ICDeviceBrowser::class(), new];
        browser.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // Cameras attached to this Mac only (USB); no network or shared devices.
        browser.setBrowsedDeviceTypeMask(ICDeviceTypeMask(
            ICDeviceTypeMask::Camera.0 | ICDeviceLocationTypeMask::Local.0,
        ));
        browser.start();
        Main { _browser: browser, delegate }
    }
}

/// Runs `f` on the main thread without waiting for it.
fn post<F>(f: F)
where
    F: FnOnce(&Delegate) + Send + 'static,
{
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        MAIN.with(|main| f(&main.get_or_init(|| start_browser(mtm)).delegate));
    });
}

/// Runs `f` on the main thread and waits for its result.
fn on_main<R, F>(f: F) -> Result<R, TransportError>
where
    R: Send + 'static,
    F: FnOnce(&Delegate) -> R + Send + 'static,
{
    if MainThreadMarker::new().is_some() {
        return Err(TransportError::Os("camera access must not be requested from the main thread".into()));
    }
    let (tx, rx) = mpsc::channel();
    post(move |delegate| {
        let _ = tx.send(f(delegate));
    });
    rx.recv_timeout(MAIN_THREAD_WAIT).map_err(|_| TransportError::Timeout)
}

fn snapshot(state: &State) -> Vec<Candidate> {
    state
        .cameras
        .iter()
        .map(|(uuid, cam)| unsafe {
            Candidate {
                id: uuid.clone(),
                name: cam.name().map(|n| n.to_string()).unwrap_or_else(|| "Canon camera".into()),
                usb_vendor_id: u16::try_from(cam.usbVendorID()).ok(),
                usb_product_id: u16::try_from(cam.usbProductID()).ok(),
            }
        })
        .collect()
}

pub fn list() -> Result<Vec<Candidate>, TransportError> {
    let (tx, rx) = mpsc::channel();
    let ready = on_main(move |delegate| {
        let mut state = delegate.ivars().borrow_mut();
        if state.enumerated {
            Some(snapshot(&state))
        } else {
            state.list_waiters.push(tx);
            None
        }
    })?;
    if let Some(cameras) = ready {
        return Ok(cameras);
    }
    // First pass still running: wait for it once. If the browser never says
    // it finished, report what it has found so far (possibly nothing).
    let _ = rx.recv_timeout(BROWSE_WAIT);
    on_main(|delegate| snapshot(&delegate.ivars().borrow()))
}

fn open_error(error: &NSError) -> TransportError {
    let code = error.code();
    let text = format!("{} (ImageCaptureCore {code})", error.localizedDescription());
    match code {
        IC_CLOSED_SESSION_SUDDENLY => TransportError::Disconnected,
        IC_SESSION_ALREADY_OPEN | IC_DEVICE_FAILED_TO_OPEN_SESSION | IC_DEVICE_IS_BUSY_ENUMERATING => {
            TransportError::Busy(format!("{BUSY_HINT}. macOS said: {text}"))
        }
        _ => TransportError::Os(text),
    }
}

fn command_error(error: &NSError) -> TransportError {
    let code = error.code();
    match code {
        IC_CLOSED_SESSION_SUDDENLY => TransportError::Disconnected,
        IC_COMMUNICATION_TIMED_OUT => TransportError::Timeout,
        _ => TransportError::Os(format!("{} (ImageCaptureCore {code})", error.localizedDescription())),
    }
}

/// Waits for the next event until `deadline`.
fn wait(rx: &Receiver<Event>, deadline: Instant) -> Result<Event, TransportError> {
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(event) => Ok(event),
        Err(RecvTimeoutError::Timeout) => Err(TransportError::Timeout),
        Err(RecvTimeoutError::Disconnected) => Err(TransportError::Disconnected),
    }
}

struct IccSession {
    id: String,
    link: Arc<Link>,
}

pub fn open(id: &str) -> Result<Box<dyn Session>, TransportError> {
    let link = Arc::new(Link::default());
    let rx = link.listen();
    let (uuid, registered) = (id.to_owned(), link.clone());
    let requested = on_main(move |delegate| -> Result<(), TransportError> {
        let mut state = delegate.ivars().borrow_mut();
        let camera = state.camera(&uuid).ok_or(TransportError::NoCamera)?;
        unsafe {
            if !camera.capabilities().containsObject(ICCameraDeviceCanAcceptPTPCommands) {
                return Err(TransportError::Os("this camera does not accept PTP commands from macOS apps".into()));
            }
            if state.links.contains_key(&uuid) || camera.hasOpenSession() {
                return Err(TransportError::Busy("RCount is already talking to this camera".into()));
            }
            state.links.insert(uuid, registered);
            drop(state);
            camera.setDelegate(Some(ProtocolObject::from_ref(delegate)));
            camera.requestOpenSession();
        }
        Ok(())
    });

    let outcome = requested.and_then(|registered| registered).and_then(|()| match wait(&rx, Instant::now() + OPEN_WAIT) {
        Ok(Event::Opened(result)) => result,
        Ok(Event::Removed | Event::Closed) => Err(TransportError::Disconnected),
        Ok(Event::Reply(_)) => Err(TransportError::Os("unexpected reply while opening".into())),
        Err(e) => Err(e),
    });
    match outcome {
        Ok(()) => Ok(Box::new(IccSession { id: id.to_owned(), link })),
        Err(e) => {
            abandon(id.to_owned(), link);
            Err(e)
        }
    }
}

/// Gives up an open request that failed or was not answered in time, so no
/// session stays open without an owner. This also covers a request block the
/// main thread ran only after the caller stopped waiting for it.
///
/// - Session not open yet: the link is forgotten, so if it opens late the
///   delegate finds no link for it and closes it straight away.
/// - Session opened while the caller was giving up: it is closed here.
/// - The link in the table belongs to another session: nothing is touched.
fn abandon(uuid: String, link: Arc<Link>) {
    post(move |delegate| {
        let camera = {
            let mut state = delegate.ivars().borrow_mut();
            if !state.links.get(&uuid).is_some_and(|registered| Arc::ptr_eq(registered, &link)) {
                return;
            }
            state.links.remove(&uuid);
            state.camera(&uuid)
        };
        if let Some(camera) = camera {
            // SAFETY: main thread; plain ImageCaptureCore calls on a retained device.
            unsafe {
                if camera.hasOpenSession() {
                    camera.requestCloseSession();
                }
            }
        }
    });
}

impl Session for IccSession {
    fn send(&mut self, op: &Operation) -> Result<Reply, TransportError> {
        if self.link.removed.load(Ordering::SeqCst) {
            return Err(TransportError::Disconnected);
        }
        let rx = self.link.listen();
        let reply_to = self.link.sender();
        let (uuid, command) = (self.id.clone(), op.to_container());
        on_main(move |delegate| -> Result<(), TransportError> {
            let camera = {
                let state = delegate.ivars().borrow();
                if !state.links.contains_key(&uuid) {
                    return Err(TransportError::Disconnected);
                }
                state.camera(&uuid).ok_or(TransportError::Disconnected)?
            };
            let command = NSData::with_bytes(&command);
            // May run on any thread: it only copies bytes into the channel.
            let completion = RcBlock::new(move |data: *mut NSData, response: *mut NSData, error: *mut NSError| {
                // SAFETY: ImageCaptureCore passes valid objects or nil.
                let (data, response, error) = unsafe { (data.as_ref(), response.as_ref(), error.as_ref()) };
                let response = response.map(|r| r.to_vec()).unwrap_or_default();
                let result = match (error, response.get(6..8)) {
                    (Some(e), _) => Err(command_error(e)),
                    (None, _) if data.is_some_and(|d| d.length() > MAX_REPLY_BYTES) => {
                        Err(TransportError::Os("the camera sent more data than one reply may hold".into()))
                    }
                    (None, Some(code)) => Ok(Reply {
                        code: u16::from_le_bytes([code[0], code[1]]),
                        data: data.map(|d| d.to_vec()).unwrap_or_default(),
                    }),
                    (None, None) => Err(TransportError::Os("the camera sent no PTP response".into())),
                };
                if let Some(tx) = &reply_to {
                    let _ = tx.send(Event::Reply(result));
                }
            });
            let completion: &DynBlock<dyn Fn(*mut NSData, *mut NSData, *mut NSError)> = &completion;
            // SAFETY: same selector as the generated binding, with nullable
            // block arguments. `outData` is always nil: there is no data-out phase.
            unsafe {
                let _: () = msg_send![
                    &*camera,
                    requestSendPTPCommand: &*command,
                    outData: Option::<&NSData>::None,
                    completion: completion
                ];
            }
            Ok(())
        })??;

        match wait(&rx, Instant::now() + COMMAND_WAIT)? {
            Event::Reply(result) => result,
            Event::Removed | Event::Closed => Err(TransportError::Disconnected),
            Event::Opened(_) => Err(TransportError::Os("unexpected session event".into())),
        }
    }
}

impl Drop for IccSession {
    fn drop(&mut self) {
        if self.link.removed.load(Ordering::SeqCst) {
            return;
        }
        let rx = self.link.listen();
        let uuid = self.id.clone();
        let requested = on_main(move |delegate| {
            let camera = {
                let state = delegate.ivars().borrow();
                state.links.contains_key(&uuid).then(|| state.camera(&uuid)).flatten()
            };
            match camera {
                Some(camera) => {
                    unsafe { camera.requestCloseSession() };
                    true
                }
                None => false,
            }
        });
        // Wait briefly so that a read started right afterwards finds the
        // camera free. The delegate drops the link when the close lands.
        if matches!(requested, Ok(true)) {
            let deadline = Instant::now() + CLOSE_WAIT;
            while let Ok(event) = wait(&rx, deadline) {
                if matches!(event, Event::Closed | Event::Removed) {
                    break;
                }
            }
        }
    }
}
