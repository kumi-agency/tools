#[path = "../ipc.rs"]
mod ipc;

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS only");
}

#[cfg(target_os = "macos")]
fn main() {
    app::run();
}

#[cfg(target_os = "macos")]
mod app {
    use super::ipc;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::*;
    use objc2_foundation::*;
    use serde_json::{json, Value};
    use std::cell::{Cell, RefCell};

    const NAME: &str = "appkit";
    const W: f64 = 1000.0;
    const H: f64 = 620.0;

    fn s(t: &str) -> Retained<NSString> {
        NSString::from_str(t)
    }
    fn r(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }


    #[derive(Clone, Copy, PartialEq)]
    enum Paint {
        Plain,
        Solid(f64, f64, f64),
        Tick,
    }
    struct PaintIvars {
        paint: Paint,
        tick: Cell<u8>,
    }
    define_class!(
        #[unsafe(super(NSView))]
        #[thread_kind = MainThreadOnly]
        #[name = "AuiProbePaintView"]
        #[ivars = PaintIvars]
        struct PaintView;

        impl PaintView {
            #[unsafe(method(isFlipped))]
            fn is_flipped(&self) -> bool {
                true
            }
            #[unsafe(method(drawRect:))]
            fn draw(&self, _dirty: NSRect) {
                match self.ivars().paint {
                    Paint::Plain => {}
                    Paint::Solid(red, g, b) => {
                        NSColor::colorWithSRGBRed_green_blue_alpha(red, g, b, 1.0).setFill();
                        NSRectFill(self.bounds());
                    }
                    Paint::Tick => {
                        for bit in 0..8 {
                            let on = self.ivars().tick.get() >> bit & 1 == 1;
                            let v = if on { 1.0 } else { 0.0 };
                            NSColor::colorWithSRGBRed_green_blue_alpha(v, v, v, 1.0).setFill();
                            NSRectFill(r(bit as f64 * 14.0, 0.0, 12.0, 12.0));
                        }
                    }
                }
            }
        }
    );
    fn view(mtm: MainThreadMarker, frame: NSRect, paint: Paint) -> Retained<PaintView> {
        let v = PaintView::alloc(mtm).set_ivars(PaintIvars {
            paint,
            tick: Cell::new(0),
        });
        unsafe { msg_send![super(v), initWithFrame: frame] }
    }
    fn mark(
        mtm: MainThreadMarker,
        frame: NSRect,
        id: &str,
        rgb: (f64, f64, f64),
    ) -> Retained<PaintView> {
        let v = view(mtm, frame, Paint::Solid(rgb.0, rgb.1, rgb.2));
        v.setAccessibilityElement(true);
        v.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        v.setAccessibilityLabel(Some(&s(id)));
        v.setAccessibilityIdentifier(Some(&s(id)));
        v
    }
    fn child_content(
        mtm: MainThreadMarker,
        w: f64,
        h: f64,
    ) -> (Retained<PaintView>, Retained<PaintView>) {
        let root = view(mtm, r(0.0, 0.0, w, h), Paint::Plain);
        let m = mark(
            mtm,
            r(20.0, 20.0, 120.0, 60.0),
            "probe-mark-child",
            (0.0, 1.0, 0.0),
        );
        root.addSubview(&m);
        (root, m)
    }


    #[derive(Default)]
    struct Model {
        count: Cell<i64>,
        check: Cell<bool>,
        field: RefCell<String>,
        area: RefCell<String>,
        popup: RefCell<String>,
    }
    struct Ui {
        window: Retained<NSWindow>,
        content: Retained<PaintView>,
        a: Retained<PaintView>,
        b: Retained<PaintView>,
        tick: Retained<PaintView>,
        button: Retained<NSButton>,
        count: Retained<NSTextField>,
        check: Retained<NSButton>,
        field: Retained<NSTextField>,
        area: Retained<NSTextView>,
        popup: Retained<NSPopUpButton>,
        scroll: Retained<NSScrollView>,
    }
    enum Child {
        Window(Retained<NSWindow>),
        Sheet(Retained<NSWindow>),
        Popover(Retained<NSPopover>),
        Menu(Retained<NSMenu>),
        Panel(Retained<NSOpenPanel>),
    }
    #[derive(Default)]
    struct Ivars {
        ui: RefCell<Option<Ui>>,
        model: Model,
        child: RefCell<Option<Child>>,
        child_mark: RefCell<Option<Retained<PaintView>>>,
        cover: RefCell<Option<Retained<NSWindow>>>,
        pending: RefCell<String>,
        last_cmd: Cell<i64>,
        fires: Cell<u64>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AuiProbeController"]
        #[ivars = Ivars]
        struct Controller;

        unsafe impl NSObjectProtocol for Controller {}

        unsafe impl NSApplicationDelegate for Controller {
            #[unsafe(method(applicationDidFinishLaunching:))]
            fn launched(&self, _n: &NSNotification) {
                self.build();
            }
            #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
            fn last_closed(&self, _a: &NSApplication) -> bool {
                true
            }
        }

        unsafe impl NSControlTextEditingDelegate for Controller {
            #[unsafe(method(controlTextDidChange:))]
            fn field_changed(&self, _n: &NSNotification) {
                if let Some(ui) = &*self.ivars().ui.borrow() {
                    *self.ivars().model.field.borrow_mut() = ui.field.stringValue().to_string();
                }
            }
        }
        unsafe impl NSTextFieldDelegate for Controller {}

        unsafe impl NSTextDelegate for Controller {
            #[unsafe(method(textDidChange:))]
            fn area_changed(&self, _n: &NSNotification) {
                if let Some(ui) = &*self.ivars().ui.borrow() {
                    *self.ivars().model.area.borrow_mut() = ui.area.string().to_string();
                }
            }
        }
        unsafe impl NSTextViewDelegate for Controller {}

        impl Controller {
            #[unsafe(method(pressed:))]
            fn pressed(&self, _s: Option<&AnyObject>) {
                let m = &self.ivars().model;
                m.count.set(m.count.get() + 1);
                if let Some(ui) = &*self.ivars().ui.borrow() {
                    ui.count.setStringValue(&s(&format!("count {}", m.count.get())));
                }
            }
            #[unsafe(method(checked:))]
            fn checked(&self, _s: Option<&AnyObject>) {
                if let Some(ui) = &*self.ivars().ui.borrow() {
                    self.ivars().model.check.set(ui.check.state() == NSControlStateValueOn);
                }
            }
            #[unsafe(method(picked:))]
            fn picked(&self, _s: Option<&AnyObject>) {
                if let Some(ui) = &*self.ivars().ui.borrow() {
                    *self.ivars().model.popup.borrow_mut() = title(&ui.popup);
                }
            }
            #[unsafe(method(tick:))]
            fn tick(&self, _t: &NSTimer) {
                self.poll();
            }
            #[unsafe(method(openPending:))]
            fn open_pending(&self, _o: Option<&AnyObject>) {
                let kind = self.ivars().pending.take();
                self.open(&kind);
            }
        }
    );

    fn title(p: &NSPopUpButton) -> String {
        p.titleOfSelectedItem()
            .map(|t| t.to_string())
            .unwrap_or_default()
    }

    impl Controller {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars::default());
            unsafe { msg_send![super(this), init] }
        }

        fn build(&self) {
            let mtm = self.mtm();
            let content = view(mtm, r(0.0, 0.0, W, H), Paint::Plain);
            let a = mark(
                mtm,
                r(16.0, 16.0, 60.0, 40.0),
                "probe-mark-a",
                (1.0, 0.0, 1.0),
            );
            let b = mark(
                mtm,
                r(W - 76.0, H - 56.0, 60.0, 40.0),
                "probe-mark-b",
                (0.0, 1.0, 1.0),
            );
            let tick = view(mtm, r(84.0, 16.0, 112.0, 12.0), Paint::Tick);

            let me: &AnyObject = self;
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &s("probe-button"),
                    Some(me),
                    Some(sel!(pressed:)),
                    mtm,
                )
            };
            button.setFrame(r(16.0, 90.0, 160.0, 30.0));
            let count = NSTextField::labelWithString(&s("count 0"), mtm);
            count.setFrame(r(190.0, 95.0, 200.0, 20.0));
            count.setAccessibilityIdentifier(Some(&s("probe-count")));
            let check = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    &s("probe-check"),
                    Some(me),
                    Some(sel!(checked:)),
                    mtm,
                )
            };
            check.setFrame(r(16.0, 130.0, 160.0, 24.0));

            let field = NSTextField::textFieldWithString(&s(""), mtm);
            field.setFrame(r(16.0, 170.0, 320.0, 24.0));
            field.setAccessibilityIdentifier(Some(&s("probe-field")));
            unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };

            let area_scroll = NSTextView::scrollableTextView(mtm);
            area_scroll.setFrame(r(16.0, 210.0, 320.0, 120.0));
            let area = area_scroll
                .documentView()
                .and_then(|d| d.downcast::<NSTextView>().ok())
                .expect("text view");
            area.setAccessibilityIdentifier(Some(&s("probe-area")));
            area.setDelegate(Some(ProtocolObject::from_ref(self)));

            let popup = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                r(16.0, 350.0, 200.0, 26.0),
                false,
            );
            for t in ["Alpha", "Beta", "Gamma"] {
                popup.addItemWithTitle(&s(t));
            }
            popup.setAccessibilityIdentifier(Some(&s("probe-popup")));
            unsafe {
                popup.setTarget(Some(me));
                popup.setAction(Some(sel!(picked:)));
            }
            *self.ivars().model.popup.borrow_mut() = "Alpha".into();

            let scroll =
                NSScrollView::initWithFrame(NSScrollView::alloc(mtm), r(400.0, 90.0, 250.0, 240.0));
            scroll.setHasVerticalScroller(true);
            let doc = view(mtm, r(0.0, 0.0, 230.0, 1200.0), Paint::Plain);
            for i in 0..40 {
                let row = NSTextField::labelWithString(&s(&format!("row {i}")), mtm);
                row.setFrame(r(8.0, i as f64 * 30.0, 200.0, 20.0));
                doc.addSubview(&row);
            }
            scroll.setDocumentView(Some(&doc));
            scroll.setAccessibilityIdentifier(Some(&s("probe-scroll")));

            for v in [&a, &b, &tick] {
                content.addSubview(v);
            }
            content.addSubview(&button);
            content.addSubview(&count);
            content.addSubview(&check);
            content.addSubview(&field);
            content.addSubview(&area_scroll);
            content.addSubview(&popup);
            content.addSubview(&scroll);

            let window = self.window(
                r(60.0, 120.0, W, H),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable,
            );
            window.setTitle(&s("aui-probe AppKit"));
            window.setContentView(Some(&content));
            window.orderFront(None);

            *self.ivars().ui.borrow_mut() = Some(Ui {
                window,
                content,
                a,
                b,
                tick,
                button,
                count,
                check,
                field,
                area,
                popup,
                scroll,
            });

            unsafe {
                let t = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                    0.05,
                    me,
                    sel!(tick:),
                    None,
                    true,
                );
                NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
            }
        }

        fn window(&self, frame: NSRect, style: NSWindowStyleMask) -> Retained<NSWindow> {
            let w = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(self.mtm()),
                    frame,
                    style,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            unsafe { w.setReleasedWhenClosed(false) };
            w
        }

        fn poll(&self) {
            let iv = self.ivars();
            iv.fires.set(iv.fires.get() + 1);
            let mut wrote = false;
            if let Some(c) = ipc::read_json(&ipc::dir(NAME).join("cmd.json")) {
                let id = c["id"].as_i64().unwrap_or(0);
                if id > iv.last_cmd.get() {
                    iv.last_cmd.set(id);
                    self.handle(ipc::s(&c, "op"), ipc::s(&c, "arg"));
                    wrote = true;
                }
            }
            if iv.fires.get() % 2 == 0 || wrote {
                if let Some(ui) = &*iv.ui.borrow() {
                    ui.tick.ivars().tick.set((iv.fires.get() / 2) as u8);
                    ui.tick.setNeedsDisplay(true);
                }
                let _ = ipc::write_atomic(&ipc::dir(NAME).join("state.json"), &self.state());
            }
        }

        fn handle(&self, op: &str, arg: &str) {
            let app = NSApplication::sharedApplication(self.mtm());
            let window = self.ivars().ui.borrow().as_ref().map(|u| u.window.clone());
            let Some(window) = window else { return };
            match (op, arg) {
                ("activate", _) => {
                    #[allow(deprecated)]
                    app.activateIgnoringOtherApps(true);
                    window.makeKeyAndOrderFront(None);
                }
                ("open", kind) => {
                    *self.ivars().pending.borrow_mut() = kind.into();
                    unsafe {
                        let _: () = msg_send![
                            self, performSelector: sel!(openPending:),
                            withObject: Option::<&AnyObject>::None, afterDelay: 0.0f64
                        ];
                    }
                }
                ("close", _) => self.close(),
                ("state", "minimize") => window.miniaturize(None),
                ("state", "hide") => app.hide(None),
                ("state", "cover") => {
                    let f = window.frame();
                    let c = self.window(
                        r(
                            f.origin.x - 30.0,
                            f.origin.y - 30.0,
                            f.size.width + 60.0,
                            f.size.height + 60.0,
                        ),
                        NSWindowStyleMask::Borderless,
                    );
                    c.setBackgroundColor(Some(&NSColor::grayColor()));
                    c.orderFrontRegardless();
                    *self.ivars().cover.borrow_mut() = Some(c);
                }
                ("state", "restore") => {
                    if let Some(c) = self.ivars().cover.take() {
                        c.orderOut(None);
                    }
                    if app.isHidden() {
                        app.unhideWithoutActivation();
                    }
                    if window.isMiniaturized() {
                        window.deminiaturize(None);
                    }
                }
                ("reset", "field") => {
                    if let Some(ui) = &*self.ivars().ui.borrow() {
                        ui.field.setStringValue(&s(""));
                    }
                    self.ivars().model.field.borrow_mut().clear();
                }
                ("reset", "area") => {
                    if let Some(ui) = &*self.ivars().ui.borrow() {
                        ui.area.setString(&s(""));
                    }
                    self.ivars().model.area.borrow_mut().clear();
                }
                ("quit", _) => app.terminate(None),
                _ => {}
            }
        }

        fn open(&self, kind: &str) {
            let mtm = self.mtm();
            let iv = self.ivars();
            let (window, content) = {
                let ui = iv.ui.borrow();
                let Some(ui) = &*ui else { return };
                (ui.window.clone(), ui.content.clone())
            };
            let titled = NSWindowStyleMask::Titled;
            let keep = |c: Child, m: Retained<PaintView>| {
                *iv.child.borrow_mut() = Some(c);
                *iv.child_mark.borrow_mut() = Some(m);
            };
            match kind {
                "childwindow" => {
                    let (root, m) = child_content(mtm, 240.0, 140.0);
                    let f = window.frame();
                    let w = self.window(
                        r(
                            f.origin.x + f.size.width - 100.0,
                            f.origin.y + 200.0,
                            240.0,
                            140.0,
                        ),
                        titled,
                    );
                    w.setContentView(Some(&root));
                    unsafe { window.addChildWindow_ordered(&w, NSWindowOrderingMode::Above) };
                    keep(Child::Window(w), m);
                }
                "sheet" => {
                    let (root, m) = child_content(mtm, 380.0, 200.0);
                    let w = self.window(r(0.0, 0.0, 380.0, 200.0), titled);
                    w.setContentView(Some(&root));
                    window.beginSheet_completionHandler(&w, None);
                    keep(Child::Sheet(w), m);
                }
                "popover" => {
                    let (root, m) = child_content(mtm, 200.0, 120.0);
                    let vc = NSViewController::new(mtm);
                    vc.setView(&root);
                    let p = NSPopover::new(mtm);
                    p.setContentViewController(Some(&vc));
                    p.setContentSize(NSSize::new(200.0, 120.0));
                    p.setBehavior(NSPopoverBehavior::ApplicationDefined);
                    p.showRelativeToRect_ofView_preferredEdge(
                        r(W - 20.0, 300.0, 10.0, 10.0),
                        &content,
                        NSRectEdge::MaxX,
                    );
                    keep(Child::Popover(p), m);
                }
                "menu" => {
                    let (root, m) = child_content(mtm, 200.0, 100.0);
                    let menu = NSMenu::new(mtm);
                    for t in ["probe-menu-item-1", "probe-menu-item-2"] {
                        let i = unsafe {
                            NSMenuItem::initWithTitle_action_keyEquivalent(
                                NSMenuItem::alloc(mtm),
                                &s(t),
                                None,
                                &s(""),
                            )
                        };
                        menu.addItem(&i);
                    }
                    let i = NSMenuItem::new(mtm);
                    i.setView(Some(&root));
                    menu.addItem(&i);
                    keep(Child::Menu(menu.clone()), m);
                    menu.popUpMenuPositioningItem_atLocation_inView(
                        None,
                        NSPoint::new(W - 60.0, 200.0),
                        Some(&content),
                    );
                    if matches!(&*iv.child.borrow(), Some(Child::Menu(_))) {
                    } else {
                        return;
                    }
                    iv.child.take();
                    iv.child_mark.take();
                }
                "filesheet" | "filepanel" => {
                    let empty = ipc::base().join("empty");
                    let _ = std::fs::create_dir_all(&empty);
                    let (root, m) = child_content(mtm, 300.0, 100.0);
                    let p = NSOpenPanel::openPanel(mtm);
                    p.setDirectoryURL(Some(&NSURL::fileURLWithPath(&s(&empty
                        .display()
                        .to_string()))));
                    p.setAccessoryView(Some(&root));
                    p.setAccessoryViewDisclosed(true);
                    let done = block2::RcBlock::new(|_r: NSModalResponse| {});
                    if kind == "filesheet" {
                        p.beginSheetModalForWindow_completionHandler(&window, &done);
                    } else {
                        p.beginWithCompletionHandler(&done);
                    }
                    keep(Child::Panel(p), m);
                }
                _ => {}
            }
        }

        fn close(&self) {
            let window = self.ivars().ui.borrow().as_ref().map(|u| u.window.clone());
            let child = self.ivars().child.take();
            self.ivars().child_mark.take();
            match child {
                Some(Child::Window(w)) => {
                    if let Some(p) = window {
                        p.removeChildWindow(&w);
                    }
                    w.orderOut(None);
                }
                Some(Child::Sheet(w)) => {
                    if let Some(p) = window {
                        p.endSheet(&w);
                    }
                    w.orderOut(None);
                }
                Some(Child::Popover(p)) => p.close(),
                Some(Child::Menu(m)) => m.cancelTracking(),
                Some(Child::Panel(p)) => unsafe { p.cancel(None) },
                None => {}
            }
        }

        fn state(&self) -> Value {
            let iv = self.ivars();
            let ui = iv.ui.borrow();
            let Some(ui) = &*ui else { return json!({}) };
            let m = &iv.model;
            let child = iv.child_mark.borrow().as_ref().and_then(|v| on_screen(v));
            json!({
                "ack": iv.last_cmd.get(),
                "pid": std::process::id(),
                "bundle": NSBundle::mainBundle().bundleIdentifier().map(|b| b.to_string()),
                "tick": (iv.fires.get() / 2) & 0xff,
                "kinds": ["childwindow", "sheet", "popover", "menu", "filesheet", "filepanel",
                          "cover", "minimize", "hide"],
                "main": {
                    "id": ui.window.windowNumber(),
                    "frame": flip(ui.window.frame()),
                    "scale": ui.window.backingScaleFactor(),
                },
                "marks": { "a": on_screen(&ui.a), "b": on_screen(&ui.b), "child": child },
                "controls": {
                    "button": on_screen(&ui.button), "field": on_screen(&ui.field),
                    "scroll": on_screen(&ui.scroll),
                },
                "model": {
                    "button_count": m.count.get(),
                    "check": m.check.get(),
                    "field": &*m.field.borrow(), "field_raw": ui.field.stringValue().to_string(),
                    "area": &*m.area.borrow(), "area_raw": ui.area.string().to_string(),
                    "popup": &*m.popup.borrow(), "popup_raw": title(&ui.popup),
                    "scroll": ui.scroll.contentView().bounds().origin.y,
                },
            })
        }
    }

    fn flip(f: NSRect) -> [f64; 4] {
        let mtm = MainThreadMarker::new().expect("main thread");
        let h = NSScreen::screens(mtm)
            .iter()
            .next()
            .map_or(0.0, |s| s.frame().size.height);
        [
            f.origin.x,
            h - f.origin.y - f.size.height,
            f.size.width,
            f.size.height,
        ]
    }
    fn on_screen(v: &NSView) -> Option<[f64; 4]> {
        let w = v.window()?;
        Some(flip(
            w.convertRectToScreen(v.convertRect_toView(v.bounds(), None)),
        ))
    }

    pub fn run() {
        let mtm = MainThreadMarker::new().expect("main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let c = Controller::new(mtm);
        app.setDelegate(Some(ProtocolObject::from_ref(&*c)));
        let _awake = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            &s("aui-probe test window"),
        );
        app.run();
    }
}
