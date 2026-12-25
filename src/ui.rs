use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSButton, NSColor, NSFont, NSImage, NSImageScaling, NSImageView, NSPopover,
    NSPopoverBehavior, NSRunningApplication, NSScrollView, NSStatusBar, NSStatusItem,
    NSTextAlignment, NSTextField, NSVariableStatusItemLength, NSView, NSViewController,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString, NSTimer, NSURL};

use crate::config::AppVolumePref;
use crate::slider::FeatherSlider;
use crate::tap_engine::TapEngine;

const POPOVER_WIDTH: f64 = 368.0;
const POPOVER_HEIGHT: f64 = 436.0;
const HEADER_HEIGHT: f64 = 66.0;
const FOOTER_HEIGHT: f64 = 46.0;
const CARD_HEIGHT: f64 = 74.0;
const CARD_GAP: f64 = 8.0;
const SIDE_PAD: f64 = 12.0;

struct RowWidgets {
    app_key: String,
    percent_badge: Retained<NSTextField>,
    mute_button: Retained<NSButton>,
    slider: Retained<FeatherSlider>,
}

pub struct MixerControllerIvars {
    status_item: Retained<NSStatusItem>,
    popover: Retained<NSPopover>,
    view_controller: Retained<NSViewController>,
    device_label: Retained<NSTextField>,
    status_pill: Retained<NSButton>,
    scroll_view: Retained<NSScrollView>,
    rows_container: Retained<NSView>,
    row_widgets: RefCell<Vec<RowWidgets>>,
    engine: RefCell<TapEngine>,
    ui_timer: RefCell<Option<Retained<NSTimer>>>,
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
            let popover = &self.ivars().popover;
            if popover.isShown() {
                unsafe { popover.performClose(None) };
                self.stop_ui_timer();
            } else {
                self.ivars().engine.borrow_mut().refresh_apps_and_sync_taps();
                self.rebuild_rows(mtm);
                self.update_status_icon(mtm);
                if let Some(btn) = self.ivars().status_item.button(mtm) {
                    popover.showRelativeToRect_ofView_preferredEdge(
                        btn.bounds(),
                        &btn,
                        objc2_foundation::NSRectEdge::MinY,
                    );
                    let app = NSApplication::sharedApplication(mtm);
                    #[allow(deprecated)]
                    app.activateIgnoringOtherApps(true);
                }
                self.start_ui_timer();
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
                Self::style_percent_badge(&row.percent_badge, vol, muted);
                Self::style_mute_button(&row.mute_button, muted);
                row.slider.set_muted(muted);
                (row.app_key.clone(), muted)
            };

            self.ivars()
                .engine
                .borrow_mut()
                .set_app_pref(&app_key, AppVolumePref::clamped(vol, muted));
            self.update_header();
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
                Self::style_percent_badge(&row.percent_badge, next.volume, next.muted);
                Self::style_mute_button(&row.mute_button, next.muted);
                row.slider.set_muted(next.muted);
                (row.app_key.clone(), next)
            };

            self.ivars()
                .engine
                .borrow_mut()
                .set_app_pref(&app_key, new_pref);
            self.update_header();
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onStatusPillClicked:))]
        fn on_status_pill_clicked(&self, _sender: Option<&NSObject>) {
            let silenced = self.ivars().engine.borrow().any_tap_looks_silenced();
            if silenced {
                if let Some(url) = NSURL::URLWithString(&NSString::from_str(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
                )) {
                    NSWorkspace::sharedWorkspace().openURL(&url);
                }
            }
        }

        #[unsafe(method(onRefreshClicked:))]
        fn on_refresh_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.ivars().engine.borrow_mut().refresh_apps_and_sync_taps();
            self.rebuild_rows(mtm);
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onResetAllClicked:))]
        fn on_reset_all_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.ivars().engine.borrow_mut().reset_all();
            self.rebuild_rows(mtm);
            self.update_status_icon(mtm);
        }

        #[unsafe(method(onQuitClicked:))]
        fn on_quit_clicked(&self, _sender: Option<&NSObject>) {
            let mtm = MainThreadMarker::from(self);
            self.stop_ui_timer();
            self.ivars().engine.borrow_mut().reset_all();
            NSApplication::sharedApplication(mtm).terminate(None);
        }

        #[unsafe(method(onUiTimerTick:))]
        fn on_ui_timer_tick(&self, _timer: Option<&NSTimer>) {
            let mtm = MainThreadMarker::from(self);
            let popover_open = self.ivars().popover.isShown();
            let changed = self.ivars().engine.borrow_mut().poll_coreaudio_events();

            if popover_open {
                if changed {
                    self.rebuild_rows(mtm);
                } else {
                    self.update_header();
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
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
        status_item.setAutosaveName(Some(&NSString::from_str("FeatherMixerStatus")));

        let root_frame = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(POPOVER_WIDTH, POPOVER_HEIGHT),
        );
        let root_view = NSVisualEffectView::initWithFrame(mtm.alloc(), root_frame);
        root_view.setMaterial(NSVisualEffectMaterial::HUDWindow);
        root_view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        root_view.setState(NSVisualEffectState::Active);

        // Header title
        let title_label = make_label(
            mtm,
            "FeatherMixer",
            CGRect::new(
                CGPoint::new(16.0, POPOVER_HEIGHT - 32.0),
                CGSize::new(150.0, 22.0),
            ),
            NSFont::systemFontOfSize_weight(15.0, 0.25),
            NSColor::labelColor(),
        );
        root_view.addSubview(&title_label);

        // Status pill badge (top right)
        let status_pill = NSButton::initWithFrame(
            mtm.alloc(),
            CGRect::new(
                CGPoint::new(POPOVER_WIDTH - 134.0, POPOVER_HEIGHT - 31.0),
                CGSize::new(118.0, 22.0),
            ),
        );
        status_pill.setBordered(false);
        status_pill.setWantsLayer(true);
        status_pill.setFont(Some(&NSFont::systemFontOfSize_weight(10.5, 0.2)));
        if let Some(layer) = status_pill.layer() {
            layer.setCornerRadius(11.0);
            layer.setMasksToBounds(true);
        }
        root_view.addSubview(&status_pill);

        // Device subtitle with speaker icon
        let dev_icon = NSImageView::initWithFrame(
            mtm.alloc(),
            CGRect::new(
                CGPoint::new(16.0, POPOVER_HEIGHT - 54.0),
                CGSize::new(14.0, 14.0),
            ),
        );
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("hifispeaker"),
            None,
        ) {
            img.setTemplate(true);
            dev_icon.setImage(Some(&img));
        }
        dev_icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        root_view.addSubview(&dev_icon);

        let device_label = make_label(
            mtm,
            "Default Output",
            CGRect::new(
                CGPoint::new(34.0, POPOVER_HEIGHT - 55.0),
                CGSize::new(POPOVER_WIDTH - 50.0, 16.0),
            ),
            NSFont::systemFontOfSize(11.5),
            NSColor::secondaryLabelColor(),
        );
        root_view.addSubview(&device_label);

        // Subtle header divider
        root_view.addSubview(&make_hairline(mtm, POPOVER_HEIGHT - HEADER_HEIGHT));

        // Scrollable cards area
        let scroll_h = POPOVER_HEIGHT - HEADER_HEIGHT - FOOTER_HEIGHT;
        let scroll_view = NSScrollView::initWithFrame(
            mtm.alloc(),
            CGRect::new(CGPoint::new(0.0, FOOTER_HEIGHT), CGSize::new(POPOVER_WIDTH, scroll_h)),
        );
        scroll_view.setHasVerticalScroller(true);
        scroll_view.setDrawsBackground(false);

        let rows_container = NSView::initWithFrame(
            mtm.alloc(),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(POPOVER_WIDTH, scroll_h)),
        );
        scroll_view.setDocumentView(Some(&rows_container));
        root_view.addSubview(&scroll_view);

        // Subtle footer divider
        root_view.addSubview(&make_hairline(mtm, FOOTER_HEIGHT));

        let vc = NSViewController::new(mtm);
        vc.setView(&root_view);

        let popover = NSPopover::new(mtm);
        popover.setContentSize(CGSize::new(POPOVER_WIDTH, POPOVER_HEIGHT));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentViewController(Some(&vc));

        let this = mtm.alloc::<Self>().set_ivars(MixerControllerIvars {
            status_item,
            popover,
            view_controller: vc,
            device_label,
            status_pill,
            scroll_view,
            rows_container,
            row_widgets: RefCell::new(Vec::new()),
            engine: RefCell::new(engine),
            ui_timer: RefCell::new(None),
        });
        let controller: Retained<Self> = unsafe { msg_send![super(this), init] };

        unsafe {
            controller.ivars().status_pill.setTarget(Some(&controller));
            controller
                .ivars()
                .status_pill
                .setAction(Some(sel!(onStatusPillClicked:)));
        }

        // Modern frosted pill footer buttons
        let root_ref = controller.ivars().view_controller.view();
        let refresh_btn = make_pill_button(
            mtm,
            "Refresh",
            Some("arrow.clockwise"),
            CGRect::new(CGPoint::new(12.0, 10.0), CGSize::new(84.0, 26.0)),
            &controller,
            sel!(onRefreshClicked:),
        );
        let reset_btn = make_pill_button(
            mtm,
            "Reset 100%",
            Some("arrow.uturn.backward"),
            CGRect::new(CGPoint::new(102.0, 10.0), CGSize::new(102.0, 26.0)),
            &controller,
            sel!(onResetAllClicked:),
        );
        let quit_btn = make_pill_button(
            mtm,
            "Quit",
            Some("power"),
            CGRect::new(
                CGPoint::new(POPOVER_WIDTH - 78.0, 10.0),
                CGSize::new(66.0, 26.0),
            ),
            &controller,
            sel!(onQuitClicked:),
        );
        root_ref.addSubview(&refresh_btn);
        root_ref.addSubview(&reset_btn);
        root_ref.addSubview(&quit_btn);

        if let Some(btn) = controller.ivars().status_item.button(mtm) {
            unsafe {
                btn.setTarget(Some(&controller));
                btn.setAction(Some(sel!(onStatusButtonClicked:)));
            }
        }

        controller.update_status_icon(mtm);
        controller.update_header();

        let should_watch = !controller.ivars().engine.borrow().config.apps.is_empty();
        if should_watch {
            controller.start_ui_timer();
        }

        controller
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
            let symbol = if active > 0 {
                "slider.horizontal.3"
            } else {
                "speaker.wave.2"
            };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol),
                Some(&NSString::from_str("FeatherMixer")),
            ) {
                img.setTemplate(true);
                btn.setImage(Some(&img));
                btn.setTitle(&NSString::from_str(""));
            } else {
                btn.setImage(None);
                btn.setTitle(&NSString::from_str("Mix"));
            }
            let tip = if active > 0 {
                format!("FeatherMixer ({active} app tap(s) active)")
            } else {
                "FeatherMixer (Idle — 0% audio overhead)".to_string()
            };
            btn.setToolTip(Some(&NSString::from_str(&tip)));
        }
    }

    fn update_header(&self) {
        let eng = self.ivars().engine.borrow();
        let out_name = eng.current_output_device_name();
        let active = eng.active_tap_count();

        let subtitle = if let Some(ref err) = eng.last_error {
            format!("{out_name}  •  {err}")
        } else {
            out_name
        };
        self.ivars()
            .device_label
            .setStringValue(&NSString::from_str(&subtitle));

        let pill = &self.ivars().status_pill;
        let (title, bg, fg) = if eng.any_tap_looks_silenced() {
            (
                "⚠ Grant Audio Perm",
                NSColor::colorWithSRGBRed_green_blue_alpha(0.95, 0.55, 0.15, 0.25),
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.78, 0.35, 1.0),
            )
        } else if active == 0 {
            (
                "● 0% Overhead",
                NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.80, 0.55, 0.18),
                NSColor::colorWithSRGBRed_green_blue_alpha(0.38, 0.92, 0.70, 1.0),
            )
        } else {
            (
                if active == 1 {
                    "● 1 Active Tap"
                } else {
                    "● Active Taps"
                },
                NSColor::colorWithSRGBRed_green_blue_alpha(0.18, 0.75, 0.85, 0.22),
                NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.90, 0.98, 1.0),
            )
        };
        let label = if active > 1 && !eng.any_tap_looks_silenced() {
            format!("● {active} Active Taps")
        } else {
            title.to_string()
        };
        pill.setTitle(&NSString::from_str(&label));
        pill.setContentTintColor(Some(&fg));
        if let Some(layer) = pill.layer() {
            let cg = bg.CGColor();
            layer.setBackgroundColor(Some(&cg));
        }
    }

    fn style_mute_button(btn: &NSButton, muted: bool) {
        let sym = if muted {
            "speaker.slash.fill"
        } else {
            "speaker.wave.2.fill"
        };
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(sym),
            Some(&NSString::from_str("Toggle Mute")),
        ) {
            img.setTemplate(true);
            btn.setImage(Some(&img));
            btn.setTitle(&NSString::from_str(""));
        } else {
            btn.setTitle(&NSString::from_str(if muted { "M" } else { "♪" }));
        }
        let tint = if muted {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.98, 0.42, 0.42, 1.0)
        } else {
            NSColor::secondaryLabelColor()
        };
        btn.setContentTintColor(Some(&tint));
    }

    fn style_percent_badge(lbl: &NSTextField, volume: f32, muted: bool) {
        let pct = (volume * 100.0).round() as i32;
        let text = if muted {
            "MUTE".to_string()
        } else {
            format!("{pct}%")
        };
        lbl.setStringValue(&NSString::from_str(&text));

        let (fg, bg) = if muted {
            (
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.50, 0.50, 1.0),
                NSColor::colorWithSRGBRed_green_blue_alpha(0.95, 0.30, 0.30, 0.18),
            )
        } else if pct > 100 {
            (
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.78, 0.36, 1.0),
                NSColor::colorWithSRGBRed_green_blue_alpha(0.96, 0.65, 0.22, 0.20),
            )
        } else if pct < 100 {
            (
                NSColor::colorWithSRGBRed_green_blue_alpha(0.42, 0.94, 0.80, 1.0),
                NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.84, 0.72, 0.18),
            )
        } else {
            (
                NSColor::secondaryLabelColor(),
                NSColor::colorWithCalibratedWhite_alpha(1.0, 0.08),
            )
        };
        lbl.setTextColor(Some(&fg));
        if let Some(layer) = lbl.layer() {
            let cg = bg.CGColor();
            layer.setBackgroundColor(Some(&cg));
        }
    }

    fn rebuild_rows(&self, mtm: MainThreadMarker) {
        self.update_header();

        let container = &self.ivars().rows_container;
        let old_subviews = container.subviews();
        for v in old_subviews.iter() {
            v.removeFromSuperview();
        }
        self.ivars().row_widgets.borrow_mut().clear();

        let (apps, prefs_snapshot) = {
            let eng = self.ivars().engine.borrow();
            let apps = eng.apps.clone();
            let prefs: Vec<AppVolumePref> = apps.iter().map(|a| eng.config.get(&a.key)).collect();
            (apps, prefs)
        };

        let visible_h = POPOVER_HEIGHT - HEADER_HEIGHT - FOOTER_HEIGHT;
        if apps.is_empty() {
            container.setFrame(CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(POPOVER_WIDTH, visible_h),
            ));
            let empty_lbl = make_label(
                mtm,
                "No audio apps active right now.\nPlay sound in any app, then click Refresh.",
                CGRect::new(
                    CGPoint::new(24.0, visible_h / 2.0 - 20.0),
                    CGSize::new(POPOVER_WIDTH - 48.0, 44.0),
                ),
                NSFont::systemFontOfSize(12.0),
                NSColor::secondaryLabelColor(),
            );
            empty_lbl.setAlignment(NSTextAlignment::Center);
            container.addSubview(&empty_lbl);
            return;
        }

        let total_cards_h =
            apps.len() as f64 * CARD_HEIGHT + apps.len().saturating_sub(1) as f64 * CARD_GAP + 24.0;
        let content_h = total_cards_h.max(visible_h);
        container.setFrame(CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(POPOVER_WIDTH, content_h),
        ));

        let card_w = POPOVER_WIDTH - SIDE_PAD * 2.0;
        let mut new_widgets = Vec::with_capacity(apps.len());

        for (idx, (app, pref)) in apps.into_iter().zip(prefs_snapshot.into_iter()).enumerate() {
            let y_card = content_h - 12.0 - ((idx + 1) as f64 * CARD_HEIGHT) - (idx as f64 * CARD_GAP);

            // Glass card container
            let card = NSView::initWithFrame(
                mtm.alloc(),
                CGRect::new(CGPoint::new(SIDE_PAD, y_card), CGSize::new(card_w, CARD_HEIGHT)),
            );
            card.setWantsLayer(true);
            if let Some(layer) = card.layer() {
                layer.setCornerRadius(12.0);
                layer.setMasksToBounds(true);
                let bg = NSColor::colorWithCalibratedWhite_alpha(1.0, 0.075).CGColor();
                layer.setBackgroundColor(Some(&bg));
                layer.setBorderWidth(0.75);
                let border = if app.is_playing {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.84, 0.72, 0.35).CGColor()
                } else {
                    NSColor::colorWithCalibratedWhite_alpha(1.0, 0.11).CGColor()
                };
                layer.setBorderColor(Some(&border));
            }

            // App icon (26x26)
            let icon_view = NSImageView::initWithFrame(
                mtm.alloc(),
                CGRect::new(CGPoint::new(11.0, CARD_HEIGHT - 35.0), CGSize::new(26.0, 26.0)),
            );
            icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            if let Some(running) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(app.pid)
            {
                if let Some(icon) = running.icon() {
                    icon_view.setImage(Some(&icon));
                }
            }
            card.addSubview(&icon_view);

            // Live playing green dot indicator
            let name_x = if app.is_playing {
                let dot = NSView::initWithFrame(
                    mtm.alloc(),
                    CGRect::new(CGPoint::new(43.0, CARD_HEIGHT - 25.0), CGSize::new(6.0, 6.0)),
                );
                dot.setWantsLayer(true);
                if let Some(l) = dot.layer() {
                    l.setCornerRadius(3.0);
                    let green =
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.25, 0.90, 0.62, 1.0).CGColor();
                    l.setBackgroundColor(Some(&green));
                }
                card.addSubview(&dot);
                54.0
            } else {
                44.0
            };

            // App name
            let name_lbl = make_label(
                mtm,
                &app.name,
                CGRect::new(
                    CGPoint::new(name_x, CARD_HEIGHT - 31.0),
                    CGSize::new(card_w - name_x - 66.0, 19.0),
                ),
                NSFont::systemFontOfSize_weight(13.0, 0.2),
                NSColor::labelColor(),
            );
            card.addSubview(&name_lbl);

            // Percentage pill badge
            let pct_badge = make_label(
                mtm,
                "100%",
                CGRect::new(
                    CGPoint::new(card_w - 58.0, CARD_HEIGHT - 30.0),
                    CGSize::new(47.0, 18.0),
                ),
                NSFont::monospacedDigitSystemFontOfSize_weight(11.0, 0.2),
                NSColor::secondaryLabelColor(),
            );
            pct_badge.setAlignment(NSTextAlignment::Center);
            pct_badge.setWantsLayer(true);
            if let Some(l) = pct_badge.layer() {
                l.setCornerRadius(6.0);
                l.setMasksToBounds(true);
            }
            Self::style_percent_badge(&pct_badge, pref.volume, pref.muted);
            card.addSubview(&pct_badge);

            // Mute button
            let mute_btn = NSButton::initWithFrame(
                mtm.alloc(),
                CGRect::new(CGPoint::new(11.0, 10.0), CGSize::new(26.0, 22.0)),
            );
            mute_btn.setBordered(false);
            mute_btn.setTag(idx as isize);
            Self::style_mute_button(&mute_btn, pref.muted);
            unsafe {
                mute_btn.setTarget(Some(self));
                mute_btn.setAction(Some(sel!(onMuteClicked:)));
            }
            card.addSubview(&mute_btn);

            // Custom Control Center style pill slider (double-click resets to 100%)
            let slider = FeatherSlider::new(
                mtm,
                CGRect::new(CGPoint::new(44.0, 10.0), CGSize::new(card_w - 56.0, 22.0)),
                pref.volume,
                pref.muted,
            );
            slider.set_tag(idx as isize);
            slider.set_target_action(self, sel!(onSliderChanged:));
            slider.setToolTip(Some(&NSString::from_str(
                "Drag to adjust (0–150%). Double-click to reset to 100%.",
            )));
            card.addSubview(&slider);

            container.addSubview(&card);

            new_widgets.push(RowWidgets {
                app_key: app.key,
                percent_badge: pct_badge,
                mute_button: mute_btn,
                slider,
            });
        }

        *self.ivars().row_widgets.borrow_mut() = new_widgets;

        let top_point = CGPoint::new(0.0, content_h - visible_h);
        self.ivars()
            .scroll_view
            .contentView()
            .scrollToPoint(top_point);
    }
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

fn make_hairline(mtm: MainThreadMarker, y: f64) -> Retained<NSView> {
    let line = NSView::initWithFrame(
        mtm.alloc(),
        CGRect::new(CGPoint::new(12.0, y), CGSize::new(POPOVER_WIDTH - 24.0, 1.0)),
    );
    line.setWantsLayer(true);
    if let Some(layer) = line.layer() {
        let c = NSColor::colorWithCalibratedWhite_alpha(1.0, 0.12).CGColor();
        layer.setBackgroundColor(Some(&c));
    }
    line
}

fn make_pill_button(
    mtm: MainThreadMarker,
    title: &str,
    symbol: Option<&str>,
    frame: CGRect,
    target: &FeatherMixerController,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let btn = NSButton::initWithFrame(mtm.alloc(), frame);
    btn.setBordered(false);
    btn.setWantsLayer(true);
    btn.setTitle(&NSString::from_str(&format!(" {title}")));
    btn.setFont(Some(&NSFont::systemFontOfSize_weight(11.5, 0.15)));
    btn.setContentTintColor(Some(&NSColor::labelColor()));

    if let Some(sym) = symbol {
        if let Some(img) =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(sym), None)
        {
            img.setTemplate(true);
            btn.setImage(Some(&img));
            btn.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
        }
    }

    if let Some(layer) = btn.layer() {
        layer.setCornerRadius(8.0);
        layer.setMasksToBounds(true);
        let bg = NSColor::colorWithCalibratedWhite_alpha(1.0, 0.09).CGColor();
        layer.setBackgroundColor(Some(&bg));
        layer.setBorderWidth(0.6);
        let border = NSColor::colorWithCalibratedWhite_alpha(1.0, 0.13).CGColor();
        layer.setBorderColor(Some(&border));
    }

    unsafe {
        btn.setTarget(Some(target));
        btn.setAction(Some(action));
    }
    btn
}
