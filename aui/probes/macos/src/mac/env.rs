use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSPasteboard, NSRunningApplication, NSScreen, NSWorkspace};
use objc2_application_services::{
    kAXTrustedCheckOptionPrompt, AXIsProcessTrusted, AXIsProcessTrustedWithOptions,
};
use objc2_core_foundation::{
    kCFRunLoopDefaultMode, CFBoolean, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFString,
    CFType, CGPoint, CGRect,
};
use objc2_core_graphics::{
    CGEvent, CGPreflightListenEventAccess, CGPreflightPostEventAccess,
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGSessionCopyCurrentDictionary, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::NSProcessInfo;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

pub static PARENT: AtomicI32 = AtomicI32::new(0);

pub fn init() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let _ = NSApplication::sharedApplication(mtm);
}

pub fn pump(secs: f64) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        let parent = PARENT.load(Ordering::Relaxed);
        if parent > 0 && unsafe { libc::kill(parent, 0) } != 0 {
            std::process::exit(130);
        }
        let before = Instant::now();
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.02, false);
        if before.elapsed() < Duration::from_millis(5) {
            std::thread::sleep(Duration::from_millis(15));
        }
        if Instant::now() >= end {
            return;
        }
    }
}
pub fn wait_until(secs: f64, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    loop {
        if ok() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        pump(0.05);
    }
}

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}
pub fn trusted_for(bundle: &str) -> Option<bool> {
    let key = target_key()?;
    let id = CFString::from_str(bundle);
    let (no, id): (&CFType, &CFType) = (CFBoolean::new(false), &id);
    let d = CFDictionary::<CFString, CFType>::from_slices(
        &[unsafe { kAXTrustedCheckOptionPrompt }, key],
        &[no, id],
    );
    Some(unsafe { AXIsProcessTrustedWithOptions(Some(d.as_opaque())) })
}
pub fn ask_trust(bundle: Option<&str>) -> bool {
    let id = bundle.map(CFString::from_str);
    let mut keys: Vec<&CFString> = vec![unsafe { kAXTrustedCheckOptionPrompt }];
    let mut vals: Vec<&CFType> = vec![CFBoolean::new(true)];
    if let (Some(id), Some(k)) = (&id, target_key()) {
        keys.push(k);
        vals.push(id);
    }
    let d = CFDictionary::<CFString, CFType>::from_slices(&keys, &vals);
    unsafe { AXIsProcessTrustedWithOptions(Some(d.as_opaque())) }
}
fn target_key() -> Option<&'static CFString> {
    let p = unsafe {
        libc::dlsym(
            libc::RTLD_DEFAULT,
            c"kAXTrustedCheckOptionTargetBundleIdentifier".as_ptr(),
        )
    } as *const *const CFString;
    if p.is_null() {
        return None;
    }
    unsafe { (*p).as_ref() }
}

pub fn access(bundles: &[(&str, &str)]) -> Value {
    let mut per = serde_json::Map::new();
    for (name, b) in bundles {
        per.insert((*name).into(), json!(trusted_for(b)));
    }
    json!({
        "ax_trusted": trusted(),
        "ax_trusted_for": per,
        "post_events": CGPreflightPostEventAccess(),
        "listen_events": CGPreflightListenEventAccess(),
        "screen_capture": CGPreflightScreenCaptureAccess(),
    })
}

pub fn system() -> Value {
    let scale = MainThreadMarker::new()
        .and_then(NSScreen::mainScreen)
        .map(|s| s.backingScaleFactor());
    json!({
        "os": NSProcessInfo::processInfo().operatingSystemVersionString().to_string(),
        "arch": std::env::consts::ARCH,
        "main_scale": scale,
    })
}

pub fn frontmost() -> i32 {
    pump(0.05);
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier())
        .unwrap_or(-1)
}
pub fn pid_of(bundle: &str) -> Option<i32> {
    let l = NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &objc2_foundation::NSString::from_str(bundle),
    );
    l.iter().next().map(|a| a.processIdentifier())
}
pub fn helper_bundles(pid: i32) -> Vec<String> {
    let Some(me) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return vec![];
    };
    let Some(root) = me
        .bundleURL()
        .and_then(|u| u.path())
        .map(|p| format!("{p}/"))
    else {
        return vec![];
    };
    let mut out: Vec<String> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|a| {
            a.bundleURL()
                .and_then(|u| u.path())
                .is_some_and(|p| p.to_string().starts_with(&root))
        })
        .filter_map(|a| a.bundleIdentifier().map(|b| b.to_string()))
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn mouse() -> CGPoint {
    let e = CGEvent::new(None);
    CGEvent::location(e.as_deref())
}

#[derive(PartialEq, Clone, Debug)]
pub struct Calm {
    front: i32,
    mouse: (i64, i64),
    paste: isize,
    order: Vec<u32>,
}
pub fn calm() -> Calm {
    let m = mouse();
    Calm {
        front: frontmost(),
        mouse: (m.x as i64, m.y as i64),
        paste: NSPasteboard::generalPasteboard().changeCount(),
        order: visible_windows()
            .iter()
            .filter(|w| w.layer == 0)
            .map(|w| w.id)
            .collect(),
    }
}
impl Calm {
    pub fn changed(&self, now: &Calm) -> Vec<&'static str> {
        let mut v = vec![];
        if self.front != now.front {
            v.push("frontmost_app");
        }
        if self.mouse != now.mouse {
            v.push("mouse");
        }
        if self.paste != now.paste {
            v.push("pasteboard");
        }
        if self.order != now.order {
            v.push("window_order");
        }
        v
    }
}

#[derive(Clone, Debug)]
pub struct Win {
    pub id: u32,
    pub pid: i32,
    pub layer: i64,
    pub onscreen: bool,
    pub frame: [f64; 4],
    pub open_panel_service: bool,
}
pub fn windows() -> Vec<Win> {
    list(CGWindowListOption::OptionAll)
}
pub fn visible_windows() -> Vec<Win> {
    list(CGWindowListOption::OptionOnScreenOnly)
}
fn list(option: CGWindowListOption) -> Vec<Win> {
    let Some(a) = CGWindowListCopyWindowInfo(option, 0) else {
        return vec![];
    };
    let mut out = vec![];
    for i in 0..a.count() {
        let p = unsafe { a.value_at_index(i) } as *const CFDictionary<CFString, CFType>;
        let Some(d) = (unsafe { p.as_ref() }) else {
            continue;
        };
        let num = |k: &str| -> Option<f64> { get(d, k)?.downcast_ref::<CFNumber>()?.as_f64() };
        let (Some(id), Some(pid)) = (num("kCGWindowNumber"), num("kCGWindowOwnerPID")) else {
            continue;
        };
        let owner = get(d, "kCGWindowOwnerName")
            .and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string()))
            .unwrap_or_default();
        out.push(Win {
            id: id as u32,
            pid: pid as i32,
            layer: num("kCGWindowLayer").unwrap_or(0.0) as i64,
            onscreen: get(d, "kCGWindowIsOnscreen")
                .and_then(|v| v.downcast_ref::<CFBoolean>().map(|b| b.as_bool()))
                .unwrap_or(false),
            frame: get(d, "kCGWindowBounds")
                .and_then(|v| dict_rect(&v))
                .unwrap_or_default(),
            open_panel_service: owner.to_lowercase().contains("openandsave"),
        });
    }
    out
}
fn get(d: &CFDictionary<CFString, CFType>, k: &str) -> Option<CFRetained<CFType>> {
    d.get(&CFString::from_str(k))
}
pub fn dict_rect(v: &CFType) -> Option<[f64; 4]> {
    let d = v.downcast_ref::<CFDictionary>()?;
    let mut r = CGRect::default();
    unsafe { CGRectMakeWithDictionaryRepresentation(Some(d), &mut r) }.then_some([
        r.origin.x,
        r.origin.y,
        r.size.width,
        r.size.height,
    ])
}

pub fn screen_locked() -> bool {
    let Some(d) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    let d: &CFDictionary<CFString, CFType> =
        unsafe { &*(&*d as *const CFDictionary as *const CFDictionary<CFString, CFType>) };
    get(d, "CGSSessionScreenIsLocked")
        .and_then(|v| v.downcast_ref::<CFBoolean>().map(|b| b.as_bool()))
        .unwrap_or(false)
}
