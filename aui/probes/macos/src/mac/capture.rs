use super::env::{dict_rect, wait_until};
use crate::pixels::Frame;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGDataProvider, CGImage, CGImageByteOrderInfo};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSError, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamFrameInfoBoundingRect, SCStreamFrameInfoContentRect, SCStreamFrameInfoContentScale,
    SCStreamFrameInfoScaleFactor, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
    SCWindow,
};
use serde_json::{json, Map, Value};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;

fn wait<T>(rx: &Receiver<T>, secs: f64, what: &str) -> Result<T, String> {
    let mut got = None;
    wait_until(secs, || {
        got = rx.try_recv().ok();
        got.is_some()
    });
    got.ok_or_else(|| format!("{what}: no answer in {secs}s"))
}
fn describe(e: *mut NSError) -> String {
    match unsafe { e.as_ref() } {
        Some(e) => format!("{} {}", e.domain(), e.code()),
        None => "unknown error".into(),
    }
}

pub struct Shareable {
    pub windows: Vec<Retained<SCWindow>>,
}
pub fn shareable() -> Result<Shareable, String> {
    let (tx, rx) = channel();
    let done = RcBlock::new(move |c: *mut SCShareableContent, e: *mut NSError| {
        let _ = tx.send(unsafe { Retained::retain(c) }.ok_or_else(|| describe(e)));
    });
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &done,
        )
    };
    let c = wait(&rx, 20.0, "shareable content")??;
    Ok(Shareable {
        windows: unsafe { c.windows() }.to_vec(),
    })
}
impl Shareable {
    pub fn window(&self, id: u32) -> Option<&SCWindow> {
        self.windows
            .iter()
            .find(|w| unsafe { w.windowID() } == id)
            .map(|w| &**w)
    }
    pub fn of_pid(&self, pid: i32) -> Vec<Value> {
        self.windows
            .iter()
            .filter(|w| {
                unsafe { w.owningApplication() }.is_some_and(|a| unsafe { a.processID() } == pid)
            })
            .map(|w| unsafe {
                let f = w.frame();
                json!({
                    "id": w.windowID(), "layer": w.windowLayer(), "onscreen": w.isOnScreen(),
                    "frame": [f.origin.x, f.origin.y, f.size.width, f.size.height],
                })
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub enum Size {
    Content,
    Points(f64, f64),
}

fn setup(
    w: &SCWindow,
    children: bool,
    size: Size,
) -> (
    Retained<SCContentFilter>,
    Retained<SCStreamConfiguration>,
    Value,
) {
    unsafe {
        let filter = SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), w);
        let (r, scale) = (filter.contentRect(), filter.pointPixelScale() as f64);
        let (pw, ph) = match size {
            Size::Content => (r.size.width, r.size.height),
            Size::Points(w, h) => (w, h),
        };
        let c = SCStreamConfiguration::new();
        c.setWidth((pw * scale).round().max(1.0) as usize);
        c.setHeight((ph * scale).round().max(1.0) as usize);
        c.setShowsCursor(false);
        c.setPixelFormat(kCVPixelFormatType_32BGRA);
        c.setColorSpaceName(kCGColorSpaceSRGB);
        c.setIgnoreShadowsSingleWindow(true);
        c.setIncludeChildWindows(children);
        c.setMinimumFrameInterval(CMTime::new(1, 10));
        let info = json!({
            "asked": [c.width(), c.height()], "filter_scale": scale,
            "filter_rect": [r.origin.x, r.origin.y, r.size.width, r.size.height],
        });
        (filter, c, info)
    }
}

pub struct Shot {
    pub frame: Option<Frame>,
    pub info: Value,
}

pub fn shot(w: &SCWindow, children: bool, size: Size) -> Shot {
    let (filter, config, mut info) = setup(w, children, size);
    let (tx, rx) = channel();
    let done = RcBlock::new(move |i: *mut CGImage, e: *mut NSError| {
        let _ = tx.send(
            unsafe { i.as_ref() }
                .and_then(copy_image)
                .ok_or_else(|| describe(e)),
        );
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &config,
            Some(&done),
        )
    };
    let frame = match wait(&rx, 5.0, "screenshot").and_then(|r| r) {
        Ok(f) => Some(f),
        Err(e) => {
            info["error"] = json!(e);
            None
        }
    };
    Shot { frame, info }
}

fn copy_image(i: &CGImage) -> Option<Frame> {
    let i = Some(i);
    if CGImage::bits_per_pixel(i) != 32 {
        return None;
    }
    let data = CGDataProvider::data(CGImage::data_provider(i).as_deref())?;
    let mut bgra = data.to_vec();
    if CGImage::byte_order_info(i) != CGImageByteOrderInfo::Order32Little {
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
    }
    Some(Frame {
        w: CGImage::width(i),
        h: CGImage::height(i),
        stride: CGImage::bytes_per_row(i),
        bgra,
    })
}

#[derive(Default)]
pub struct Seen {
    statuses: Map<String, Value>,
    last: Option<(Frame, Value)>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AuiProbeStreamOutput"]
    #[ivars = Mutex<Seen>]
    pub struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn on_frame(&self, _s: &SCStream, b: &CMSampleBuffer, _t: SCStreamOutputType) {
            let (status, info) = frame_info(b);
            let mut seen = self.ivars().lock().unwrap();
            let n = seen.statuses.get(status).and_then(Value::as_i64).unwrap_or(0);
            seen.statuses.insert(status.into(), json!(n + 1));
            if status == "complete" || status == "started" {
                if let Some(f) = copy_buffer(b) {
                    seen.last = Some((f, info));
                }
            }
        }
    }
);
impl Output {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(Mutex::new(Seen::default()));
        unsafe { msg_send![super(this), init] }
    }
}

fn frame_info(b: &CMSampleBuffer) -> (&'static str, Value) {
    let Some(a) = (unsafe { b.sample_attachments_array(false) }) else {
        return ("no_attachment", Value::Null);
    };
    if a.count() == 0 {
        return ("no_attachment", Value::Null);
    }
    let p = unsafe { a.value_at_index(0) } as *const CFDictionary<CFString, CFType>;
    let Some(d) = (unsafe { p.as_ref() }) else {
        return ("no_attachment", Value::Null);
    };
    let get = |k: &NSString| d.get(k.as_ref());
    let num = |k: &NSString| get(k)?.downcast_ref::<CFNumber>()?.as_f64();
    let rect = |k: &NSString| get(k).and_then(|v| dict_rect(&v));
    unsafe {
        let status = match num(SCStreamFrameInfoStatus).map(|s| s as i64) {
            Some(0) => "complete",
            Some(1) => "idle",
            Some(2) => "blank",
            Some(3) => "suspended",
            Some(4) => "started",
            Some(5) => "stopped",
            _ => "unknown",
        };
        let info = json!({
            "content_rect": rect(SCStreamFrameInfoContentRect),
            "bounding_rect": rect(SCStreamFrameInfoBoundingRect),
            "content_scale": num(SCStreamFrameInfoContentScale),
            "scale_factor": num(SCStreamFrameInfoScaleFactor),
        });
        (status, info)
    }
}

fn copy_buffer(b: &CMSampleBuffer) -> Option<Frame> {
    let px = unsafe { b.image_buffer() }?;
    let flags = CVPixelBufferLockFlags::ReadOnly;
    if unsafe { CVPixelBufferLockBaseAddress(&px, flags) } != 0 {
        return None;
    }
    let (w, h, stride) = (
        CVPixelBufferGetWidth(&px),
        CVPixelBufferGetHeight(&px),
        CVPixelBufferGetBytesPerRow(&px),
    );
    let base = CVPixelBufferGetBaseAddress(&px) as *const u8;
    let f = (!base.is_null()).then(|| Frame {
        w,
        h,
        stride,
        bgra: unsafe { std::slice::from_raw_parts(base, stride * h) }.to_vec(),
    });
    unsafe { CVPixelBufferUnlockBaseAddress(&px, flags) };
    f
}

pub fn stream(w: &SCWindow, children: bool, size: Size, secs: f64) -> Shot {
    let (filter, config, mut info) = setup(w, children, size);
    let out = Output::new();
    let s = unsafe {
        SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), &filter, &config, None)
    };
    let queue = DispatchQueue::new("agency.kumi.aui-probe.frames", None);
    if let Err(e) = unsafe {
        s.addStreamOutput_type_sampleHandlerQueue_error(
            ProtocolObject::from_ref(&*out),
            SCStreamOutputType::Screen,
            Some(&queue),
        )
    } {
        info["error"] = json!(format!("{} {}", e.domain(), e.code()));
        return Shot { frame: None, info };
    }
    let finish = || {
        let (tx, rx) = channel();
        let b = RcBlock::new(move |e: *mut NSError| {
            let _ = tx.send(if e.is_null() {
                Ok(())
            } else {
                Err(describe(e))
            });
        });
        (b, rx)
    };
    let (b, rx) = finish();
    unsafe { s.startCaptureWithCompletionHandler(Some(&b)) };
    if let Err(e) = wait(&rx, 8.0, "stream start").and_then(|r| r) {
        info["error"] = json!(e);
        return Shot { frame: None, info };
    }
    super::env::pump(secs);
    let seen = std::mem::take(&mut *out.ivars().lock().unwrap());
    let (b, rx) = finish();
    unsafe { s.stopCaptureWithCompletionHandler(Some(&b)) };
    let _ = wait(&rx, 4.0, "stream stop");
    info["statuses"] = Value::Object(seen.statuses);
    let frame = seen.last.map(|(f, i)| {
        info["frame_info"] = i;
        f
    });
    Shot { frame, info }
}
