use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezierPath, NSButton, NSColor, NSEvent, NSEventMask,
    NSEventModifierFlags, NSEventType, NSFont, NSImage, NSImageScaling, NSImageView,
    NSLineCapStyle, NSMenu, NSMenuItem, NSPanel, NSRunningApplication, NSScreen, NSScrollView,
    NSSquareStatusItemLength, NSStatusBar, NSStatusItem, NSTextAlignment, NSTextField,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString, NSTimer, NSURL};
use objc2_quartz_core::CATransaction;

use crate::config::AppVolumePref;
use crate::slider::FeatherSlider;
use crate::tap_engine::TapEngine;

const PANEL_WIDTH: f64 = 324.0;
const HEADER_HEIGHT: f64 = 46.0;
const PERM_BANNER_HEIGHT: f64 = 32.0;
const FOOTER_HEIGHT: f64 = 32.0;
const ROW_HEIGHT: f64 = 58.0;
const ROW_PAD_Y: f64 = 6.0;
const MAX_VISIBLE_ROWS: usize = 5;
const EMPTY_BODY_HEIGHT: f64 = 76.0;

// === Quiet Apple-style icon-only / text hover button ===
pub struct IconHoverIvars {
    hovered: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[ivars = IconHoverIvars]
    pub struct IconHoverButton;

    unsafe impl NSObjectProtocol for IconHoverButton {}

    impl IconHoverButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.refresh();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.refresh();
        }
    }
);

impl IconHoverButton {
    fn new(mtm: MainThreadMarker, frame: CGRect, radius: f64) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(IconHoverIvars {
            hovered: Cell::new(false),
        });
        let btn: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        btn.setBordered(false);
        btn.setWantsLayer(true);
        btn.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        if let Some(layer) = btn.layer() {
            layer.setCornerRadius(radius);
            layer.setMasksToBounds(true);
        }
        let opts = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                mtm.alloc(),
                btn.bounds(),
                opts,
                Some(&btn),
                None,
            )
        };
        btn.addTrackingArea(&area);
        btn
    }

    fn refresh(&self) {
        if let Some(layer) = self.layer() {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            if self.ivars().hovered.get() {
                let bg = NSColor::labelColor().colorWithAlphaComponent(0.09).CGColor();
                layer.setBackgroundColor(Some(&bg));
            } else {
                layer.setBackgroundColor(None);
            }
            CATransaction::commit();
        }
    }
}

// === Subtle Control Center hoverable row container (no heavy boxes!) ===
pub struct HoverRowIvars {
    hovered: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = HoverRowIvars]
    pub struct HoverRowView;

    unsafe impl NSObjectProtocol for HoverRowView {}

    impl HoverRowView {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.refresh();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.refresh();
        }
    }
);

impl HoverRowView {
    fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(HoverRowIvars {
            hovered: Cell::new(false),
        });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(10.0);
            layer.setMasksToBounds(true);
        }
        let opts = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                mtm.alloc(),
                view.bounds(),
                opts,
                Some(&view),
                None,
            )
        };
        view.addTrackingArea(&area);
        view
    }

    fn refresh(&self) {
        if let Some(layer) = self.layer() {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            if self.ivars().hovered.get() {
                let bg = NSColor::labelColor().colorWithAlphaComponent(0.055).CGColor();
                layer.setBackgroundColor(Some(&bg));
            } else {
                layer.setBackgroundColor(None);
            }
            CATransaction::commit();
        }
    }
}

struct RowWidgets {
    app_key: String,
    percent_label: Retained<NSTextField>,
    mute_button: Retained<IconHoverButton>,
    slider: Retained<FeatherSlider>,
}

pub struct MixerControllerIvars {
    status_item: Retained<NSStatusItem>,
    panel: Retained<NSPanel>,
    effect_view: Retained<NSVisualEffectView>,
    device_icon: Retained<NSImageView>,
    device_label: Retained<NSTextField>,
    header_divider: Retained<NSView>,
    perm_banner: Retained<IconHoverButton>,
    scroll_view: Retained<NSScrollView>,
    rows_container: Retained<NSView>,
    footer_divider: Retained<NSView>,
    footer_status: Retained<NSTextField>,
    reset_btn: Retained<IconHoverButton>,
    refresh_btn: Retained<IconHoverButton>,
    more_btn: Retained<IconHoverButton>,
    row_widgets: RefCell<Vec<RowWidgets>>,
    engine: RefCell<TapEngine>,
    is_open: Cell<bool>,
    ui_timer: RefCell<Option<Retained<NSTimer>>>,
    global_click_monitor: RefCell<Option<Retained<AnyObject>>>,
    local_key_monitor: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MixerControllerIvars]
    pub struct FeatherMixerController;

    unsafe impl NSObjectProtocol for FeatherMixerController {}

    impl FeatherMixerController {
        #[unsafe(method(onStatusButtonClicked:))]
        fn on_status_button_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            let app = NSApplication::sharedApplication(mtm);
            let is_right_click = app.currentEvent().is_some_and(|ev| {
                let ty = ev.r#type();
                let mods = ev.modifierFlags();
                ty == NSEventType::RightMouseUp
                    || ty == NSEventType::RightMouseDown
                    || mods.contains(NSEventModifierFlags::Control)
            });

            if is_right_click {
                self.close_panel();
                self.show_more_menu(mtm);
                return;
            }

            if self.ivars().is_open.get() {
                self.close_panel();
            } else {
                self.open_panel(mtm);
            }
        }

        #[unsafe(method(onSliderChanged:))]
        fn on_slider_changed(&self, sender: Option<&FeatherSlider>) {
            let mtm = MainThreadMarker::from(self);
            let Some(slider) = sender else { return };
            let idx = slider.slider_tag() as usize;
            let vol = slider.value();

            let (app_key, muted) = {
                let rows = self.ivars().row_widgets.borrow();
                let Some(row) = rows.get(idx) else { return };
                let prev = self.ivars().engine.borrow().config.get(&row.app_key);
                let muted = if prev.muted && vol > 0.01 {
                    false
                } else {
                    prev.muted
                };
                Self::style_percent_label(&row.percent_label, vol, muted);
                Self::style_mute_button(&row.mute_button, vol, muted);
                row.slider.set_muted(muted);
                (row.app_key.clone(), muted)
            };

            self.ivars()
                .engine
                .borrow_mut()
                .set_app_pref(&app_key, AppVolumePref::clamped(vol, muted));
            self.update_header_and_footer();
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onMuteClicked:))]
        fn on_mute_clicked(&self, sender: Option<&NSButton>) {
            let mtm = MainThreadMarker::from(self);
            let Some(btn) = sender else { return };
            let idx = btn.tag() as usize;

            let (app_key, new_pref) = {
                let rows = self.ivars().row_widgets.borrow();
                let Some(row) = rows.get(idx) else { return };
                let prev = self.ivars().engine.borrow().config.get(&row.app_key);
                let next = AppVolumePref::clamped(prev.volume, !prev.muted);
                Self::style_percent_label(&row.percent_label, next.volume, next.muted);
                Self::style_mute_button(&row.mute_button, next.volume, next.muted);
                row.slider.set_muted(next.muted);
                (row.app_key.clone(), next)
            };

            self.ivars()
                .engine
                .borrow_mut()
                .set_app_pref(&app_key, new_pref);
            self.update_header_and_footer();
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onOpenAudioPermClicked:))]
        fn on_open_audio_perm_clicked(&self, _sender: Option<&NSObject>) {
            self.close_panel();
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
            )) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(onRefreshClicked:))]
        fn on_refresh_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.ivars().engine.borrow_mut().refresh_apps_and_sync_taps();
            self.rebuild_rows_and_layout(mtm);
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onResetAllClicked:))]
        fn on_reset_all_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.ivars().engine.borrow_mut().reset_all();
            self.rebuild_rows_and_layout(mtm);
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onMoreMenuClicked:))]
        fn on_more_menu_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.show_more_menu(mtm);
        }

        #[unsafe(method(onQuitClicked:))]
        fn on_quit_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.close_panel();
            self.stop_ui_timer();
            self.ivars().engine.borrow_mut().reset_all();
            NSApplication::sharedApplication(mtm).terminate(None);
        }

        #[unsafe(method(onUiTimerTick:))]
        fn on_ui_timer_tick(&self, _timer: Option<&NSTimer>) {
            let mtm = MainThreadMarker::from(self);
            let panel_open = self.ivars().is_open.get();
            let changed = self.ivars().engine.borrow_mut().poll_coreaudio_events();

            if panel_open {
                if changed {
                    self.rebuild_rows_and_layout(mtm);
                } else {
                    self.update_header_and_footer();
                }
                self.update_status_icon(mtm);
            } else {
                let has_active_or_saved = {
                    let eng = self.ivars().engine.borrow();
                    eng.active_tap_count() > 0 || !eng.config.apps.is_empty()
                };
                if changed {
                    self.update_status_icon(mtm);
                }
                if !has_active_or_saved {
                    self.stop_ui_timer();
                }
            }
        }
    }
);

impl FeatherMixerController {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let engine = TapEngine::new();
        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSSquareStatusItemLength);
        status_item.setAutosaveName(Some(&NSString::from_str("FeatherMixerStatus")));

        let init_h = HEADER_HEIGHT + EMPTY_BODY_HEIGHT + FOOTER_HEIGHT;
        let init_rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(PANEL_WIDTH, init_h));
        let mask = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            init_rect,
            mask,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setLevel(26);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setHidesOnDeactivate(false);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Transient,
        );

        let effect_view = NSVisualEffectView::initWithFrame(mtm.alloc(), init_rect);
        effect_view.setMaterial(NSVisualEffectMaterial::HUDWindow);
        effect_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        effect_view.setState(NSVisualEffectState::Active);
        effect_view.setWantsLayer(true);
        if let Some(layer) = effect_view.layer() {
            layer.setCornerRadius(18.0);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(0.75);
            let border = NSColor::colorWithCalibratedWhite_alpha(1.0, 0.18).CGColor();
            layer.setBorderColor(Some(&border));
        }
        panel.setContentView(Some(&effect_view));

        // === Header widgets ===
        let device_icon = NSImageView::initWithFrame(
            mtm.alloc(),
            CGRect::new(CGPoint::new(15.0, init_h - 30.0), CGSize::new(16.0, 16.0)),
        );
        device_icon.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        device_icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        effect_view.addSubview(&device_icon);

        let device_label = make_label(
            mtm,
            "Sound Output",
            CGRect::new(
                CGPoint::new(37.0, init_h - 32.0),
                CGSize::new(PANEL_WIDTH - 104.0, 19.0),
            ),
            NSFont::systemFontOfSize_weight(13.0, 0.25),
            NSColor::labelColor(),
        );
        effect_view.addSubview(&device_label);

        let refresh_btn = IconHoverButton::new(
            mtm,
            CGRect::new(
                CGPoint::new(PANEL_WIDTH - 64.0, init_h - 35.0),
                CGSize::new(26.0, 26.0),
            ),
            7.0,
        );
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("arrow.clockwise"),
            Some(&NSString::from_str("Refresh audio apps")),
        ) {
            img.setTemplate(true);
            refresh_btn.setImage(Some(&img));
        }
        refresh_btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        refresh_btn.setToolTip(Some(&NSString::from_str("Refresh audio apps")));
        effect_view.addSubview(&refresh_btn);

        let more_btn = IconHoverButton::new(
            mtm,
            CGRect::new(
                CGPoint::new(PANEL_WIDTH - 36.0, init_h - 35.0),
                CGSize::new(26.0, 26.0),
            ),
            7.0,
        );
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("ellipsis"),
            Some(&NSString::from_str("Options")),
        ) {
            img.setTemplate(true);
            more_btn.setImage(Some(&img));
        }
        more_btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        more_btn.setToolTip(Some(&NSString::from_str("Options")));
        effect_view.addSubview(&more_btn);

        let header_divider = make_hairline(mtm, init_h - HEADER_HEIGHT, 14.0);
        effect_view.addSubview(&header_divider);

        // Optional audio permission banner (hidden unless a tap looks silenced)
        let perm_banner = IconHoverButton::new(
            mtm,
            CGRect::new(
                CGPoint::new(12.0, init_h - HEADER_HEIGHT - PERM_BANNER_HEIGHT),
                CGSize::new(PANEL_WIDTH - 24.0, 26.0),
            ),
            8.0,
        );
        perm_banner.setTitle(&NSString::from_str(
            "Grant System Audio Recording Permission  →",
        ));
        perm_banner.setFont(Some(&NSFont::systemFontOfSize_weight(11.0, 0.15)));
        perm_banner.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            1.0, 0.78, 0.36, 1.0,
        )));
        perm_banner.setHidden(true);
        effect_view.addSubview(&perm_banner);

        // Scrollable app list
        let scroll_view = NSScrollView::initWithFrame(
            mtm.alloc(),
            CGRect::new(
                CGPoint::new(0.0, FOOTER_HEIGHT),
                CGSize::new(PANEL_WIDTH, EMPTY_BODY_HEIGHT),
            ),
        );
        scroll_view.setHasVerticalScroller(true);
        scroll_view.setAutohidesScrollers(true);
        scroll_view.setDrawsBackground(false);

        let rows_container = NSView::initWithFrame(
            mtm.alloc(),
            CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(PANEL_WIDTH, EMPTY_BODY_HEIGHT),
            ),
        );
        scroll_view.setDocumentView(Some(&rows_container));
        effect_view.addSubview(&scroll_view);

        // Quiet micro-footer
        let footer_divider = make_hairline(mtm, FOOTER_HEIGHT, 14.0);
        effect_view.addSubview(&footer_divider);

        let footer_status = make_label(
            mtm,
            "Idle · 0% overhead",
            CGRect::new(CGPoint::new(15.0, 8.0), CGSize::new(190.0, 15.0)),
            NSFont::systemFontOfSize(10.5),
            NSColor::tertiaryLabelColor(),
        );
        effect_view.addSubview(&footer_status);

        let reset_btn = IconHoverButton::new(
            mtm,
            CGRect::new(
                CGPoint::new(PANEL_WIDTH - 64.0, 5.0),
                CGSize::new(52.0, 22.0),
            ),
            6.0,
        );
        reset_btn.setTitle(&NSString::from_str("Reset"));
        reset_btn.setFont(Some(&NSFont::systemFontOfSize_weight(11.0, 0.15)));
        reset_btn.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        reset_btn.setToolTip(Some(&NSString::from_str("Reset all apps to 100%")));
        effect_view.addSubview(&reset_btn);

        let this = mtm.alloc::<Self>().set_ivars(MixerControllerIvars {
            status_item,
            panel,
            effect_view,
            device_icon,
            device_label,
            header_divider,
            perm_banner,
            scroll_view,
            rows_container,
            footer_divider,
            footer_status,
            reset_btn,
            refresh_btn,
            more_btn,
            row_widgets: RefCell::new(Vec::new()),
            engine: RefCell::new(engine),
            is_open: Cell::new(false),
            ui_timer: RefCell::new(None),
            global_click_monitor: RefCell::new(None),
            local_key_monitor: RefCell::new(None),
        });
        let controller: Retained<Self> = unsafe { msg_send![super(this), init] };

        unsafe {
            controller.ivars().refresh_btn.setTarget(Some(&controller));
            controller
                .ivars()
                .refresh_btn
                .setAction(Some(sel!(onRefreshClicked:)));

            controller.ivars().more_btn.setTarget(Some(&controller));
            controller
                .ivars()
                .more_btn
                .setAction(Some(sel!(onMoreMenuClicked:)));

            controller.ivars().reset_btn.setTarget(Some(&controller));
            controller
                .ivars()
                .reset_btn
                .setAction(Some(sel!(onResetAllClicked:)));

            controller.ivars().perm_banner.setTarget(Some(&controller));
            controller
                .ivars()
                .perm_banner
                .setAction(Some(sel!(onOpenAudioPermClicked:)));
        }

        if let Some(btn) = controller.ivars().status_item.button(mtm) {
            unsafe {
                btn.setTarget(Some(&controller));
                btn.setAction(Some(sel!(onStatusButtonClicked:)));
                let mask = NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp;
                btn.sendActionOn(mask);
            }
        }

        controller.update_status_icon(mtm);
        controller.update_header_and_footer();

        let should_watch = !controller.ivars().engine.borrow().config.apps.is_empty();
        if should_watch {
            controller.start_ui_timer();
        }

        controller
    }

    fn open_panel(&self, mtm: MainThreadMarker) {
        self.ivars().engine.borrow_mut().refresh_apps_and_sync_taps();
        self.rebuild_rows_and_layout(mtm);
        self.update_status_icon(mtm);
        self.ivars().is_open.set(true);
        self.ivars().panel.orderFrontRegardless();
        self.start_dismiss_monitors();
        self.start_ui_timer();
    }

    fn close_panel(&self) {
        self.ivars().is_open.set(false);
        self.stop_dismiss_monitors();
        self.ivars().panel.orderOut(None);
        let has_active_or_saved = {
            let eng = self.ivars().engine.borrow();
            eng.active_tap_count() > 0 || !eng.config.apps.is_empty()
        };
        if !has_active_or_saved {
            self.stop_ui_timer();
        }
    }

    fn start_dismiss_monitors(&self) {
        self.stop_dismiss_monitors();

        let weak_g = Weak::new(self);
        let global_block = RcBlock::new(move |_ev: NonNull<NSEvent>| {
            let Some(ctrl) = weak_g.load() else { return };
            if !ctrl.ivars().is_open.get() {
                return;
            }
            let mtm = MainThreadMarker::from(&*ctrl);
            let pt = NSEvent::mouseLocation();
            let panel_rect = ctrl.ivars().panel.frame();
            let toggle_rect = ctrl.status_button_screen_rect(mtm);
            if !point_in_rect(pt, panel_rect) && !point_in_rect(pt, toggle_rect) {
                ctrl.close_panel();
            }
        });
        let click_mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        let g_mon =
            NSEvent::addGlobalMonitorForEventsMatchingMask_handler(click_mask, &global_block);
        *self.ivars().global_click_monitor.borrow_mut() = g_mon;

        let weak_l = Weak::new(self);
        let local_block = RcBlock::new(move |ev_ptr: NonNull<NSEvent>| -> *mut NSEvent {
            let ev = unsafe { ev_ptr.as_ref() };
            if ev.r#type() == NSEventType::KeyDown && ev.keyCode() == 53 {
                if let Some(ctrl) = weak_l.load() {
                    if ctrl.ivars().is_open.get() {
                        ctrl.close_panel();
                        return std::ptr::null_mut();
                    }
                }
            }
            ev_ptr.as_ptr()
        });
        let l_mon = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown,
                &local_block,
            )
        };
        *self.ivars().local_key_monitor.borrow_mut() = l_mon;
    }

    fn stop_dismiss_monitors(&self) {
        if let Some(mon) = self.ivars().global_click_monitor.borrow_mut().take() {
            unsafe { NSEvent::removeMonitor(&mon) };
        }
        if let Some(mon) = self.ivars().local_key_monitor.borrow_mut().take() {
            unsafe { NSEvent::removeMonitor(&mon) };
        }
    }

    fn status_button_screen_rect(&self, mtm: MainThreadMarker) -> CGRect {
        if let Some(btn) = self.ivars().status_item.button(mtm) {
            if let Some(win) = btn.window() {
                let in_win = btn.convertRect_toView(btn.bounds(), None);
                return win.convertRectToScreen(in_win);
            }
        }
        CGRect::new(CGPoint::new(1120.0, 860.0), CGSize::new(24.0, 24.0))
    }

    fn position_panel(&self, mtm: MainThreadMarker, panel_h: f64) {
        let anchor = self.status_button_screen_rect(mtm);
        let screen_frame = NSScreen::mainScreen(mtm)
            .map(|s| s.visibleFrame())
            .unwrap_or_else(|| CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1440.0, 900.0)));

        let desired_x = anchor.origin.x + (anchor.size.width / 2.0) - (PANEL_WIDTH / 2.0);
        let min_x = screen_frame.origin.x + 10.0;
        let max_x = screen_frame.origin.x + screen_frame.size.width - PANEL_WIDTH - 10.0;
        let final_x = desired_x.clamp(min_x, max_x.max(min_x));
        let final_y = (anchor.origin.y - panel_h - 6.0)
            .min(screen_frame.origin.y + screen_frame.size.height - panel_h - 6.0);

        self.ivars().panel.setFrame_display(
            CGRect::new(
                CGPoint::new(final_x, final_y),
                CGSize::new(PANEL_WIDTH, panel_h),
            ),
            true,
        );
        self.ivars().effect_view.setFrame(CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(PANEL_WIDTH, panel_h),
        ));
    }

    fn show_more_menu(&self, mtm: MainThreadMarker) {
        let menu = NSMenu::new(mtm);

        let refresh_mi = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("Refresh Audio Apps"),
                Some(sel!(onRefreshClicked:)),
                &NSString::from_str("r"),
            )
        };
        unsafe { refresh_mi.setTarget(Some(self)) };
        menu.addItem(&refresh_mi);

        let reset_mi = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("Reset All Apps to 100%"),
                Some(sel!(onResetAllClicked:)),
                &NSString::from_str(""),
            )
        };
        unsafe { reset_mi.setTarget(Some(self)) };
        menu.addItem(&reset_mi);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let perm_mi = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("System Audio Permission…"),
                Some(sel!(onOpenAudioPermClicked:)),
                &NSString::from_str(""),
            )
        };
        unsafe { perm_mi.setTarget(Some(self)) };
        menu.addItem(&perm_mi);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let quit_mi = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str("Quit FeatherMixer"),
                Some(sel!(onQuitClicked:)),
                &NSString::from_str("q"),
            )
        };
        unsafe { quit_mi.setTarget(Some(self)) };
        menu.addItem(&quit_mi);

        if self.ivars().is_open.get() {
            let btn = &self.ivars().more_btn;
            let _ = menu.popUpMenuPositioningItem_atLocation_inView(
                None,
                CGPoint::new(0.0, -4.0),
                Some(btn),
            );
        } else {
            self.ivars().status_item.setMenu(Some(&menu));
            if let Some(btn) = self.ivars().status_item.button(mtm) {
                unsafe { btn.performClick(None) };
            }
            self.ivars().status_item.setMenu(None);
        }
    }

    fn start_ui_timer(&self) {
        if self.ivars().ui_timer.borrow().is_some() {
            return;
        }
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                1.5,
                self,
                sel!(onUiTimerTick:),
                None,
                true,
            )
        };
        *self.ivars().ui_timer.borrow_mut() = Some(timer);
    }

    fn stop_ui_timer(&self) {
        if let Some(timer) = self.ivars().ui_timer.borrow_mut().take() {
            timer.invalidate();
        }
    }

    fn update_status_icon(&self, mtm: MainThreadMarker) {
        let active = self.ivars().engine.borrow().active_tap_count();
        if let Some(btn) = self.ivars().status_item.button(mtm) {
            let img = make_mixer_menubar_icon(active > 0);
            btn.setImage(Some(&img));
            btn.setTitle(&NSString::from_str(""));
            let tip = if active > 0 {
                format!("FeatherMixer · {active} app(s) adjusted")
            } else {
                "FeatherMixer · Idle (0% overhead)".to_string()
            };
            btn.setToolTip(Some(&NSString::from_str(&tip)));
        }
    }

    fn update_header_and_footer(&self) {
        let eng = self.ivars().engine.borrow();
        let out_name = eng.current_output_device_name();
        let active = eng.active_tap_count();
        let silenced = eng.any_tap_looks_silenced();

        // Pick native Apple SF Symbol matching current output hardware
        let lower = out_name.to_lowercase();
        let dev_sym = if lower.contains("airpods max") {
            "airpodsmax"
        } else if lower.contains("airpods pro") {
            "airpodspro"
        } else if lower.contains("airpods") {
            "airpods"
        } else if lower.contains("headphone") || lower.contains("ear") || lower.contains("beats") {
            "headphones"
        } else if lower.contains("display") || lower.contains("hdmi") || lower.contains("tv") {
            "display"
        } else if lower.contains("macbook") || lower.contains("built-in") || lower.contains("speaker")
        {
            "laptopcomputer"
        } else {
            "hifispeaker"
        };
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(dev_sym),
            None,
        ) {
            img.setTemplate(true);
            self.ivars().device_icon.setImage(Some(&img));
        }

        let header_text = if let Some(ref err) = eng.last_error {
            format!("{out_name} · {err}")
        } else {
            out_name
        };
        self.ivars()
            .device_label
            .setStringValue(&NSString::from_str(&header_text));

        self.ivars().perm_banner.setHidden(!silenced);

        let footer_text = if silenced {
            "Audio permission required".to_string()
        } else if active == 0 {
            "Idle · 0% overhead".to_string()
        } else if active == 1 {
            "1 app adjusted".to_string()
        } else {
            format!("{active} apps adjusted")
        };
        self.ivars()
            .footer_status
            .setStringValue(&NSString::from_str(&footer_text));

        let reset_tint = if active > 0 {
            NSColor::labelColor()
        } else {
            NSColor::tertiaryLabelColor()
        };
        self.ivars().reset_btn.setContentTintColor(Some(&reset_tint));
    }

    fn style_mute_button(btn: &IconHoverButton, volume: f32, muted: bool) {
        let sym = if muted || volume < 0.005 {
            "speaker.slash.fill"
        } else if volume < 0.45 {
            "speaker.wave.1.fill"
        } else if volume <= 1.02 {
            "speaker.wave.2.fill"
        } else {
            "speaker.wave.3.fill"
        };
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(sym),
            Some(&NSString::from_str("Toggle Mute")),
        ) {
            img.setTemplate(true);
            btn.setImage(Some(&img));
            btn.setTitle(&NSString::from_str(""));
        }
        let tint = if muted {
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.42, 0.42, 0.95)
        } else if volume > 1.01 {
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.78, 0.36, 0.95)
        } else {
            NSColor::secondaryLabelColor()
        };
        btn.setContentTintColor(Some(&tint));
    }

    fn style_percent_label(lbl: &NSTextField, volume: f32, muted: bool) {
        let pct = (volume * 100.0).round() as i32;
        let text = if muted {
            "Muted".to_string()
        } else {
            format!("{pct}%")
        };
        lbl.setStringValue(&NSString::from_str(&text));

        let color = if muted {
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.48, 0.48, 0.90)
        } else if pct > 100 {
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.78, 0.36, 0.95)
        } else if pct < 100 {
            NSColor::labelColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        lbl.setTextColor(Some(&color));
    }

    fn rebuild_rows_and_layout(&self, mtm: MainThreadMarker) {
        self.update_header_and_footer();

        let (apps, prefs_snapshot, silenced) = {
            let eng = self.ivars().engine.borrow();
            let apps = eng.apps.clone();
            let prefs: Vec<AppVolumePref> = apps.iter().map(|a| eng.config.get(&a.key)).collect();
            (apps, prefs, eng.any_tap_looks_silenced())
        };

        let perm_h = if silenced { PERM_BANNER_HEIGHT } else { 0.0 };
        let visible_rows = apps.len().min(MAX_VISIBLE_ROWS);
        let body_h = if apps.is_empty() {
            EMPTY_BODY_HEIGHT
        } else {
            visible_rows as f64 * ROW_HEIGHT + ROW_PAD_Y * 2.0
        };
        let panel_h = HEADER_HEIGHT + perm_h + body_h + FOOTER_HEIGHT;
        self.position_panel(mtm, panel_h);

        // Reposition header, banner, scroll area, and footer for new dynamic height
        self.ivars().device_icon.setFrame(CGRect::new(
            CGPoint::new(15.0, panel_h - 30.0),
            CGSize::new(16.0, 16.0),
        ));
        self.ivars().device_label.setFrame(CGRect::new(
            CGPoint::new(37.0, panel_h - 32.0),
            CGSize::new(PANEL_WIDTH - 104.0, 19.0),
        ));
        self.ivars().refresh_btn.setFrame(CGRect::new(
            CGPoint::new(PANEL_WIDTH - 64.0, panel_h - 35.0),
            CGSize::new(26.0, 26.0),
        ));
        self.ivars().more_btn.setFrame(CGRect::new(
            CGPoint::new(PANEL_WIDTH - 36.0, panel_h - 35.0),
            CGSize::new(26.0, 26.0),
        ));
        self.ivars().header_divider.setFrame(CGRect::new(
            CGPoint::new(14.0, panel_h - HEADER_HEIGHT),
            CGSize::new(PANEL_WIDTH - 28.0, 0.75),
        ));
        self.ivars().perm_banner.setFrame(CGRect::new(
            CGPoint::new(12.0, panel_h - HEADER_HEIGHT - PERM_BANNER_HEIGHT + 3.0),
            CGSize::new(PANEL_WIDTH - 24.0, 26.0),
        ));
        self.ivars().scroll_view.setFrame(CGRect::new(
            CGPoint::new(0.0, FOOTER_HEIGHT),
            CGSize::new(PANEL_WIDTH, body_h),
        ));
        self.ivars().footer_divider.setFrame(CGRect::new(
            CGPoint::new(14.0, FOOTER_HEIGHT),
            CGSize::new(PANEL_WIDTH - 28.0, 0.75),
        ));

        let container = &self.ivars().rows_container;
        for v in container.subviews().iter() {
            v.removeFromSuperview();
        }
        self.ivars().row_widgets.borrow_mut().clear();

        if apps.is_empty() {
            container.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(PANEL_WIDTH, body_h),
            ));
            let empty_lbl = make_label(
                mtm,
                "No active audio apps\nPlay audio in any app to control its volume",
                CGRect::new(
                    CGPoint::new(20.0, (body_h - 34.0) / 2.0),
                    CGSize::new(PANEL_WIDTH - 40.0, 34.0),
                ),
                NSFont::systemFontOfSize(11.5),
                NSColor::secondaryLabelColor(),
            );
            empty_lbl.setAlignment(NSTextAlignment::Center);
            container.addSubview(&empty_lbl);
            return;
        }

        let content_h = (apps.len() as f64 * ROW_HEIGHT + ROW_PAD_Y * 2.0).max(body_h);
        container.setFrame(CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(PANEL_WIDTH, content_h),
        ));

        let row_w = PANEL_WIDTH - 16.0;
        let app_count = apps.len();
        let mut new_widgets = Vec::with_capacity(app_count);

        for (idx, (app, pref)) in apps.into_iter().zip(prefs_snapshot.into_iter()).enumerate() {
            let y_row = content_h - ROW_PAD_Y - ((idx + 1) as f64 * ROW_HEIGHT);

            let row = HoverRowView::new(
                mtm,
                CGRect::new(CGPoint::new(8.0, y_row), CGSize::new(row_w, ROW_HEIGHT)),
            );

            // App icon (20x20 crisp native size)
            let icon_view = NSImageView::initWithFrame(
                mtm.alloc(),
                CGRect::new(CGPoint::new(8.0, ROW_HEIGHT - 25.0), CGSize::new(20.0, 20.0)),
            );
            icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            if let Some(running) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(app.pid)
            {
                if let Some(icon) = running.icon() {
                    icon_view.setImage(Some(&icon));
                }
            }
            row.addSubview(&icon_view);

            // Subtle live playing dot (clean, understated 5pt)
            let name_x = if app.is_playing {
                let dot = NSView::initWithFrame(
                    mtm.alloc(),
                    CGRect::new(CGPoint::new(34.0, ROW_HEIGHT - 18.0), CGSize::new(5.0, 5.0)),
                );
                dot.setWantsLayer(true);
                if let Some(l) = dot.layer() {
                    l.setCornerRadius(2.5);
                    let green =
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.86, 0.56, 0.95).CGColor();
                    l.setBackgroundColor(Some(&green));
                }
                row.addSubview(&dot);
                43.0
            } else {
                34.0
            };

            // App name
            let name_lbl = make_label(
                mtm,
                &app.name,
                CGRect::new(
                    CGPoint::new(name_x, ROW_HEIGHT - 24.0),
                    CGSize::new(row_w - name_x - 54.0, 17.0),
                ),
                NSFont::systemFontOfSize_weight(12.5, 0.2),
                NSColor::labelColor(),
            );
            row.addSubview(&name_lbl);

            // Clean tabular right-aligned percentage (no neon box!)
            let pct_lbl = make_label(
                mtm,
                "100%",
                CGRect::new(
                    CGPoint::new(row_w - 50.0, ROW_HEIGHT - 23.0),
                    CGSize::new(42.0, 16.0),
                ),
                NSFont::monospacedDigitSystemFontOfSize_weight(11.5, 0.1),
                NSColor::secondaryLabelColor(),
            );
            pct_lbl.setAlignment(NSTextAlignment::Right);
            Self::style_percent_label(&pct_lbl, pref.volume, pref.muted);
            row.addSubview(&pct_lbl);

            // Dynamic mute button beside the Control Center slider
            let mute_btn = IconHoverButton::new(
                mtm,
                CGRect::new(CGPoint::new(6.0, 7.0), CGSize::new(24.0, 22.0)),
                6.0,
            );
            mute_btn.setTag(idx as isize);
            Self::style_mute_button(&mute_btn, pref.volume, pref.muted);
            mute_btn.setToolTip(Some(&NSString::from_str("Mute / Unmute")));
            unsafe {
                mute_btn.setTarget(Some(self));
                mute_btn.setAction(Some(sel!(onMuteClicked:)));
            }
            row.addSubview(&mute_btn);

            // Tactile macOS Control Center capsule slider (drag, scroll wheel, or double-click for 100%)
            let slider = FeatherSlider::new(
                mtm,
                CGRect::new(CGPoint::new(34.0, 7.0), CGSize::new(row_w - 42.0, 22.0)),
                pref.volume,
                pref.muted,
            );
            slider.set_tag(idx as isize);
            slider.set_target_action(self, sel!(onSliderChanged:));
            slider.setToolTip(Some(&NSString::from_str(
                "Drag or scroll to adjust (0–150%). Double-click for 100%.",
            )));
            row.addSubview(&slider);

            container.addSubview(&row);

            // Subtle inset hairline between rows
            if idx + 1 < app_count {
                let sep = NSView::initWithFrame(
                    mtm.alloc(),
                    CGRect::new(
                        CGPoint::new(20.0, y_row),
                        CGSize::new(PANEL_WIDTH - 40.0, 0.5),
                    ),
                );
                sep.setWantsLayer(true);
                if let Some(l) = sep.layer() {
                    let c = NSColor::labelColor().colorWithAlphaComponent(0.06).CGColor();
                    l.setBackgroundColor(Some(&c));
                }
                container.addSubview(&sep);
            }

            new_widgets.push(RowWidgets {
                app_key: app.key,
                percent_label: pct_lbl,
                mute_button: mute_btn,
                slider,
            });
        }

        *self.ivars().row_widgets.borrow_mut() = new_widgets;

        let top_point = CGPoint::new(0.0, content_h - body_h);
        self.ivars()
            .scroll_view
            .contentView()
            .scrollToPoint(top_point);
    }
}

/// Custom Retina-crisp macOS template vector icon for FeatherMixer:
/// 3 minimalist studio faders — hollow knobs when idle (0% overhead), solid knobs when shaping audio.
fn make_mixer_menubar_icon(active: bool) -> Retained<NSImage> {
    let size = CGSize::new(18.0, 18.0);
    let handler = RcBlock::new(move |_dst: CGRect| -> objc2::runtime::Bool {
        let cols: [(f64, f64); 3] = [(3.6, 12.8), (9.0, 5.2), (14.4, 10.2)];
        let top_y = 15.2;
        let bot_y = 2.8;
        let knob_r = 1.95;
        let gap = 0.85;

        for (cx, ky) in cols {
            let up_start = ky + knob_r + gap;
            if up_start + 0.8 < top_y {
                let up = NSBezierPath::bezierPath();
                up.moveToPoint(CGPoint::new(cx, up_start));
                up.lineToPoint(CGPoint::new(cx, top_y));
                up.setLineWidth(1.45);
                up.setLineCapStyle(NSLineCapStyle::Round);
                NSColor::blackColor()
                    .colorWithAlphaComponent(if active { 0.45 } else { 0.65 })
                    .setStroke();
                up.stroke();
            }

            let lo_end = ky - knob_r - gap;
            if lo_end - 0.8 > bot_y {
                let lo = NSBezierPath::bezierPath();
                lo.moveToPoint(CGPoint::new(cx, bot_y));
                lo.lineToPoint(CGPoint::new(cx, lo_end));
                lo.setLineWidth(if active { 1.85 } else { 1.45 });
                lo.setLineCapStyle(NSLineCapStyle::Round);
                NSColor::blackColor().setStroke();
                lo.stroke();
            }

            let knob_rect = CGRect::new(
                CGPoint::new(cx - knob_r, ky - knob_r),
                CGSize::new(knob_r * 2.0, knob_r * 2.0),
            );
            let kp = NSBezierPath::bezierPathWithOvalInRect(knob_rect);
            if active {
                NSColor::blackColor().setFill();
                kp.fill();
            } else {
                NSColor::blackColor().setStroke();
                kp.setLineWidth(1.45);
                kp.stroke();
            }
        }

        objc2::runtime::Bool::YES
    });

    let img = NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler);
    img.setTemplate(true);
    img
}

fn point_in_rect(pt: CGPoint, rect: CGRect) -> bool {
    pt.x >= rect.origin.x
        && pt.x <= rect.origin.x + rect.size.width
        && pt.y >= rect.origin.y
        && pt.y <= rect.origin.y + rect.size.height
}

fn make_label(
    mtm: MainThreadMarker,
    text: &str,
    frame: CGRect,
    font: Retained<NSFont>,
    color: Retained<NSColor>,
) -> Retained<NSTextField> {
    let lbl = NSTextField::initWithFrame(mtm.alloc(), frame);
    lbl.setStringValue(&NSString::from_str(text));
    lbl.setBezeled(false);
    lbl.setDrawsBackground(false);
    lbl.setEditable(false);
    lbl.setSelectable(false);
    lbl.setFont(Some(&font));
    lbl.setTextColor(Some(&color));
    lbl
}

fn make_hairline(mtm: MainThreadMarker, y: f64, inset_x: f64) -> Retained<NSView> {
    let line = NSView::initWithFrame(
        mtm.alloc(),
        CGRect::new(
            CGPoint::new(inset_x, y),
            CGSize::new(PANEL_WIDTH - inset_x * 2.0, 0.75),
        ),
    );
    line.setWantsLayer(true);
    if let Some(layer) = line.layer() {
        let c = NSColor::labelColor().colorWithAlphaComponent(0.10).CGColor();
        layer.setBackgroundColor(Some(&c));
    }
    line
}
