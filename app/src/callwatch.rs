//! Watches which apps hold the microphone and play audio (CoreAudio's
//! per-process `IsRunningInput`/`IsRunningOutput`, macOS 14.2+) and whether
//! any camera runs (CoreMediaIO's `DeviceIsRunningSomewhere`). Neither needs
//! a permission prompt.
//!
//! macOS accepts listeners on the per-process flags but never fires them, so
//! changes are caught two ways: every audio device's and camera's
//! `DeviceIsRunningSomewhere` (which fires when anyone starts or stops using
//! it), and, only while the mic or a camera is in use, a re-check every
//! [`ACTIVE_RECHECK`] (a call can end while another app keeps the device
//! running). Bursts coalesce into one re-read on the main thread.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::Thread;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_foundation::NSString;

use crate::util::on_main;

#[repr(C)]
#[derive(Clone, Copy)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

/// `AudioObjectPropertyListenerBlock` (the addresses are not read).
type Listener = block2::Block<dyn Fn(u32, *const c_void)>;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(id: u32, addr: *const PropertyAddress, qsize: u32, qdata: *const c_void, size: *mut u32) -> i32;
    fn AudioObjectGetPropertyData(id: u32, addr: *const PropertyAddress, qsize: u32, qdata: *const c_void, size: *mut u32, data: *mut c_void) -> i32;
    fn AudioObjectAddPropertyListenerBlock(id: u32, addr: *const PropertyAddress, queue: *const c_void, block: &Listener) -> i32;
}

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C" {
    fn CMIOObjectGetPropertyDataSize(id: u32, addr: *const PropertyAddress, qsize: u32, qdata: *const c_void, size: *mut u32) -> i32;
    fn CMIOObjectGetPropertyData(id: u32, addr: *const PropertyAddress, qsize: u32, qdata: *const c_void, size: u32, used: *mut u32, data: *mut c_void) -> i32;
    fn CMIOObjectAddPropertyListenerBlock(id: u32, addr: *const PropertyAddress, queue: *const c_void, block: &Listener) -> i32;
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const SYSTEM_OBJECT: u32 = 1;
const fn global(selector: &[u8; 4]) -> PropertyAddress {
    PropertyAddress { selector: fourcc(selector), scope: fourcc(b"glob"), element: 0 }
}
const PROCESS_LIST: PropertyAddress = global(b"prs#");
const PROCESS_BUNDLE_ID: PropertyAddress = global(b"pbid");
const PROCESS_RUNNING_INPUT: PropertyAddress = global(b"piri");
const PROCESS_RUNNING_OUTPUT: PropertyAddress = global(b"piro");
const AUDIO_DEVICES: PropertyAddress = global(b"dev#");
/// `kAudioDevicePropertyDeviceIsRunningSomewhere` (audio devices and cameras).
const RUNNING_SOMEWHERE: PropertyAddress = global(b"gone");
const CAMERA_DEVICES: PropertyAddress = global(b"dev#");

/// How often the state is re-read while the mic or a camera is in use.
const ACTIVE_RECHECK: Duration = Duration::from_secs(2);

/// The microphone and camera as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    pub mic_apps: Vec<String>,
    /// Of `mic_apps`, those also playing audio (a call, not just listening).
    pub two_way_apps: Vec<String>,
    pub camera_on: bool,
}

pub struct CallWatch {
    /// Devices that already have a listener (audio devices and cameras).
    watched_devices: HashSet<u32>,
    watched_cameras: HashSet<u32>,
    listener: RcBlock<dyn Fn(u32, *const c_void)>,
    /// The re-check thread; it sleeps (parked) while nothing is in use.
    rechecker: Thread,
}

static PENDING: AtomicBool = AtomicBool::new(false);
static IN_USE: AtomicBool = AtomicBool::new(false);

/// Asks for one re-read on the main thread (coalesced).
fn trigger(changed: fn()) {
    if !PENDING.swap(true, Ordering::AcqRel) {
        on_main(move || {
            PENDING.store(false, Ordering::Release);
            changed();
        });
    }
}

impl CallWatch {
    /// Starts watching; `changed` runs on the main thread after a change
    /// and should call [`CallWatch::read`].
    pub fn start(changed: fn()) -> CallWatch {
        let listener = RcBlock::new(move |_count: u32, _addresses: *const c_void| trigger(changed));
        unsafe {
            AudioObjectAddPropertyListenerBlock(SYSTEM_OBJECT, &PROCESS_LIST, std::ptr::null(), &listener);
            AudioObjectAddPropertyListenerBlock(SYSTEM_OBJECT, &AUDIO_DEVICES, std::ptr::null(), &listener);
            CMIOObjectAddPropertyListenerBlock(SYSTEM_OBJECT, &CAMERA_DEVICES, std::ptr::null(), &listener);
        }
        let rechecker = std::thread::Builder::new()
            .name("callwatch-recheck".into())
            .spawn(move || loop {
                if IN_USE.load(Ordering::Acquire) {
                    std::thread::sleep(ACTIVE_RECHECK);
                    trigger(changed);
                } else {
                    std::thread::park();
                }
            })
            .map(|handle| handle.thread().clone())
            .unwrap_or_else(|_| std::thread::current());
        CallWatch { watched_devices: HashSet::new(), watched_cameras: HashSet::new(), listener, rechecker }
    }

    /// Reads the current state and watches objects that appeared since.
    pub fn read(&mut self) -> Reading {
        for id in unsafe { audio_ids(SYSTEM_OBJECT, &AUDIO_DEVICES) } {
            if self.watched_devices.insert(id) {
                unsafe { AudioObjectAddPropertyListenerBlock(id, &RUNNING_SOMEWHERE, std::ptr::null(), &self.listener) };
            }
        }
        let processes = unsafe { audio_ids(SYSTEM_OBJECT, &PROCESS_LIST) };
        let (mut mic_apps, mut two_way_apps) = (Vec::new(), Vec::new());
        for id in processes {
            if unsafe { audio_u32(id, &PROCESS_RUNNING_INPUT) } == Some(1) {
                if let Some(bundle_id) = unsafe { audio_string(id, &PROCESS_BUNDLE_ID) } {
                    if unsafe { audio_u32(id, &PROCESS_RUNNING_OUTPUT) } == Some(1) {
                        two_way_apps.push(bundle_id.clone());
                    }
                    mic_apps.push(bundle_id);
                }
            }
        }
        for apps in [&mut mic_apps, &mut two_way_apps] {
            apps.sort();
            apps.dedup();
        }

        let mut camera_on = false;
        for id in unsafe { camera_ids() } {
            if self.watched_cameras.insert(id) {
                unsafe { CMIOObjectAddPropertyListenerBlock(id, &RUNNING_SOMEWHERE, std::ptr::null(), &self.listener) };
            }
            camera_on |= unsafe { camera_u32(id, &RUNNING_SOMEWHERE) } == Some(1);
        }
        let in_use = !mic_apps.is_empty() || camera_on;
        if in_use && !IN_USE.swap(true, Ordering::AcqRel) {
            self.rechecker.unpark();
        } else if !in_use {
            IN_USE.store(false, Ordering::Release);
        }
        Reading { mic_apps, two_way_apps, camera_on }
    }
}

unsafe fn audio_ids(object: u32, address: &PropertyAddress) -> Vec<u32> {
    let mut size = 0u32;
    if unsafe { AudioObjectGetPropertyDataSize(object, address, 0, std::ptr::null(), &mut size) } != 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; size as usize / 4];
    let ok = unsafe { AudioObjectGetPropertyData(object, address, 0, std::ptr::null(), &mut size, ids.as_mut_ptr().cast()) } == 0;
    ids.truncate(size as usize / 4);
    if ok { ids } else { Vec::new() }
}

unsafe fn audio_u32(object: u32, address: &PropertyAddress) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4u32);
    let status = unsafe { AudioObjectGetPropertyData(object, address, 0, std::ptr::null(), &mut size, (&raw mut value).cast()) };
    (status == 0).then_some(value)
}

/// A CFString property (returned +1), as a Rust string.
unsafe fn audio_string(object: u32, address: &PropertyAddress) -> Option<String> {
    let mut value: *mut NSString = std::ptr::null_mut();
    let mut size = size_of::<*mut NSString>() as u32;
    let status = unsafe { AudioObjectGetPropertyData(object, address, 0, std::ptr::null(), &mut size, (&raw mut value).cast()) };
    let string = unsafe { Retained::from_raw(value) }?;
    (status == 0).then(|| string.to_string()).filter(|s| !s.is_empty())
}

unsafe fn camera_ids() -> Vec<u32> {
    let mut size = 0u32;
    if unsafe { CMIOObjectGetPropertyDataSize(SYSTEM_OBJECT, &CAMERA_DEVICES, 0, std::ptr::null(), &mut size) } != 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; size as usize / 4];
    let mut used = 0u32;
    let status = unsafe {
        CMIOObjectGetPropertyData(SYSTEM_OBJECT, &CAMERA_DEVICES, 0, std::ptr::null(), size, &mut used, ids.as_mut_ptr().cast())
    };
    ids.truncate(used as usize / 4);
    if status == 0 { ids } else { Vec::new() }
}

unsafe fn camera_u32(object: u32, address: &PropertyAddress) -> Option<u32> {
    let (mut value, mut used) = (0u32, 0u32);
    let status = unsafe { CMIOObjectGetPropertyData(object, address, 0, std::ptr::null(), 4, &mut used, (&raw mut value).cast()) };
    (status == 0).then_some(value)
}
