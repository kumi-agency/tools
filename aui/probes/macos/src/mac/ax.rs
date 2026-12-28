use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFNumber, CFRange, CFRetained, CFString, CFType, CGPoint, CGSize,
};
use std::ffi::c_void;
use std::ptr::NonNull;

pub type Res<T> = Result<T, i32>;

pub fn err_name(code: i32) -> String {
    let n = match code {
        0 => "success",
        -25200 => "failure",
        -25201 => "illegalArgument",
        -25202 => "invalidUIElement",
        -25204 => "cannotComplete",
        -25205 => "attributeUnsupported",
        -25206 => "actionUnsupported",
        -25208 => "notImplemented",
        -25211 => "apiDisabled",
        -25212 => "noValue",
        _ => return format!("AXError({code})"),
    };
    format!("{n}({code})")
}

#[derive(Clone)]
pub struct El(pub CFRetained<AXUIElement>);

fn check(e: AXError) -> Res<()> {
    if e == AXError::Success {
        Ok(())
    } else {
        Err(e.0)
    }
}

impl El {
    pub fn app(pid: i32) -> El {
        let e = unsafe { AXUIElement::new_application(pid) };
        let _ = unsafe { e.set_messaging_timeout(20.0) };
        El(e)
    }
    pub fn attr(&self, name: &str) -> Res<CFRetained<CFType>> {
        let mut v: *const CFType = std::ptr::null();
        check(unsafe {
            self.0
                .copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut v))
        })?;
        NonNull::new(v as *mut CFType)
            .map(|p| unsafe { CFRetained::from_raw(p) })
            .ok_or(AXError::NoValue.0)
    }
    pub fn text(&self, name: &str) -> Option<String> {
        let v = self.attr(name).ok()?;
        if let Some(s) = v.downcast_ref::<CFString>() {
            Some(s.to_string())
        } else if let Some(n) = v.downcast_ref::<CFNumber>() {
            n.as_f64().map(|f| f.to_string())
        } else {
            v.downcast_ref::<CFBoolean>()
                .map(|b| b.as_bool().to_string())
        }
    }
    pub fn role(&self) -> String {
        self.text("AXRole").unwrap_or_default()
    }
    pub fn elements(&self, name: &str) -> Res<Vec<El>> {
        let v = self.attr(name)?;
        let Some(a) = v.downcast_ref::<CFArray>() else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for i in 0..a.count() {
            let p = unsafe { a.value_at_index(i) } as *mut CFType;
            if let Some(p) = NonNull::new(p) {
                let t = unsafe { CFRetained::retain(p) };
                if let Ok(e) = t.downcast::<AXUIElement>() {
                    out.push(El(e));
                }
            }
        }
        Ok(out)
    }
    pub fn rect(&self) -> Option<[f64; 4]> {
        let (p, s) = (self.attr("AXPosition").ok()?, self.attr("AXSize").ok()?);
        let (mut pt, mut sz) = (CGPoint::default(), CGSize::default());
        let ok = unsafe {
            p.downcast_ref::<AXValue>()?.value(
                AXValueType::CGPoint,
                NonNull::from(&mut pt).cast::<c_void>(),
            ) && s
                .downcast_ref::<AXValue>()?
                .value(AXValueType::CGSize, NonNull::from(&mut sz).cast::<c_void>())
        };
        ok.then_some([pt.x, pt.y, sz.width, sz.height])
    }
    pub fn settable(&self, name: &str) -> bool {
        let mut b: u8 = 0;
        let e = unsafe {
            self.0
                .is_attribute_settable(&CFString::from_str(name), NonNull::from(&mut b))
        };
        e == AXError::Success && b != 0
    }
    pub fn set(&self, name: &str, v: &CFType) -> Res<()> {
        check(unsafe { self.0.set_attribute_value(&CFString::from_str(name), v) })
    }
    pub fn set_text(&self, name: &str, v: &str) -> Res<()> {
        self.set(name, &CFString::from_str(v))
    }
    pub fn set_bool(&self, name: &str, v: bool) -> Res<()> {
        self.set(name, CFBoolean::new(v))
    }
    pub fn set_f64(&self, name: &str, v: f64) -> Res<()> {
        self.set(name, &CFNumber::new_f64(v))
    }
    pub fn select_range(&self, location: isize, length: isize) -> Res<()> {
        let mut r = CFRange { location, length };
        let v =
            unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&mut r).cast::<c_void>()) }
                .ok_or(AXError::Failure.0)?;
        self.set("AXSelectedTextRange", &v)
    }
    pub fn perform(&self, action: &str) -> Res<()> {
        check(unsafe { self.0.perform_action(&CFString::from_str(action)) })
    }
    pub fn at(&self, x: f64, y: f64) -> Res<El> {
        let mut e: *const AXUIElement = std::ptr::null();
        check(unsafe {
            self.0
                .copy_element_at_position(x as f32, y as f32, NonNull::from(&mut e))
        })?;
        NonNull::new(e as *mut AXUIElement)
            .map(|p| El(unsafe { CFRetained::from_raw(p) }))
            .ok_or(AXError::NoValue.0)
    }
    pub fn pid(&self) -> Option<i32> {
        let mut p: i32 = 0;
        let e = unsafe { self.0.pid(NonNull::from(&mut p)) };
        (e == AXError::Success).then_some(p)
    }
    pub fn is_called(&self, id: &str) -> bool {
        [
            "AXIdentifier",
            "AXDOMIdentifier",
            "AXDescription",
            "AXTitle",
        ]
        .iter()
        .any(|a| self.text(a).as_deref() == Some(id))
    }
    pub fn up_to(&self, role: &str) -> Option<El> {
        let mut e = self.clone();
        for _ in 0..12 {
            if e.role() == role {
                return Some(e);
            }
            e = El(e.attr("AXParent").ok()?.downcast::<AXUIElement>().ok()?);
        }
        None
    }
}

pub fn walk(root: &El, limit: usize, visit: &mut dyn FnMut(&El, &[String]) -> bool) -> usize {
    fn go(
        e: &El,
        path: &mut Vec<String>,
        n: &mut usize,
        limit: usize,
        visit: &mut dyn FnMut(&El, &[String]) -> bool,
    ) -> bool {
        if *n >= limit || path.len() > 60 {
            return *n < limit;
        }
        let role = e.role();
        if role == "AXMenuBar" {
            return true;
        }
        *n += 1;
        path.push(role);
        let mut on = visit(e, path);
        if on {
            for c in e.elements("AXChildren").unwrap_or_default() {
                if !go(&c, path, n, limit, visit) {
                    on = false;
                    break;
                }
            }
        }
        path.pop();
        on
    }
    let mut n = 0;
    go(root, &mut vec![], &mut n, limit, visit);
    n
}

pub fn find(root: &El, id: &str) -> Option<(El, String)> {
    let mut hit = None;
    walk(root, 6000, &mut |e, path| {
        if e.is_called(id) {
            hit = Some((e.clone(), path.join(" > ")));
            return false;
        }
        true
    });
    hit
}
