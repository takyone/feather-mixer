use std::cell::{Cell, RefCell};

use objc2::rc::{Retained, Weak};
use objc2::runtime::Sel;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEvent, NSGraphicsContext, NSShadow, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol};

const MAX_VALUE: f64 = 1.5; // 150%
const SNAP_THRESHOLD: f64 = 0.025; // Gentle magnetic detent at 100% (0% audio overhead point)

pub struct FeatherSliderIvars {
    value: Cell<f64>,
    muted: Cell<bool>,
    dragging: Cell<bool>,
    hovered: Cell<bool>,
    tag: Cell<isize>,
    target: RefCell<Option<Weak<NSObject>>>,
    action: Cell<Option<Sel>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = FeatherSliderIvars]
    pub struct FeatherSlider;

    unsafe impl NSObjectProtocol for FeatherSlider {}

    impl FeatherSlider {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: CGRect) {
            let bounds = self.bounds();
            let w = bounds.size.width;
            let h = bounds.size.height;
            let track_h = 22.0_f64.min(h - 2.0);
            let track_y = ((h - track_h) / 2.0).floor();
            let radius = track_h / 2.0;

            let track_rect = CGRect::new(CGPoint::new(0.5, track_y), CGSize::new(w - 1.0, track_h));
            let track_path =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track_rect, radius, radius);

            // 1. Native Control Center recessed translucent capsule track
            let hovered = self.ivars().hovered.get() || self.ivars().dragging.get();
            let track_bg_alpha = if hovered { 0.14 } else { 0.10 };
            NSColor::labelColor()
                .colorWithAlphaComponent(track_bg_alpha)
                .setFill();
            track_path.fill();

            // Subtle inner track border
            NSColor::labelColor()
                .colorWithAlphaComponent(if hovered { 0.16 } else { 0.11 })
                .setStroke();
            track_path.setLineWidth(0.6);
            track_path.stroke();

            let val = self.ivars().value.get().clamp(0.0, MAX_VALUE);
            let muted = self.ivars().muted.get();
            let ratio = val / MAX_VALUE;
            let inner_w = (w - 1.0).max(track_h);
            let fill_w = if val > 0.002 {
                (inner_w * ratio).max(track_h)
            } else {
                track_h
            };

            // 2. Clipped Control Center luminous fill bar
            if let Some(ctx) = NSGraphicsContext::currentContext() {
                ctx.saveGraphicsState();
                track_path.addClip();

                if val > 0.002 || muted {
                    let fill_rect =
                        CGRect::new(CGPoint::new(0.5, track_y), CGSize::new(fill_w, track_h));
                    let fill_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        fill_rect, radius, radius,
                    );
                    let fill_color = if muted {
                        NSColor::secondaryLabelColor().colorWithAlphaComponent(0.28)
                    } else if val > 1.005 {
                        // Subtle warm amber tint only when boosting above 100%
                        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.76, 0.32, 0.92)
                    } else {
                        // Classic macOS Control Center crisp luminous white fill
                        NSColor::colorWithCalibratedWhite_alpha(
                            1.0,
                            if hovered { 0.96 } else { 0.90 },
                        )
                    };
                    fill_color.setFill();
                    fill_path.fill();
                }

                // 3. Subtle 100% zero-overhead detent tick mark at 66.7%
                let notch_x = 0.5 + (inner_w * (1.0 / MAX_VALUE)).round();
                let notch_rect = CGRect::new(
                    CGPoint::new(notch_x - 0.5, track_y + 6.5),
                    CGSize::new(1.0, track_h - 13.0),
                );
                let notch_covered = !muted && fill_w > (notch_x + 4.0);
                let notch_color = if notch_covered {
                    NSColor::colorWithCalibratedWhite_alpha(0.0, 0.22)
                } else {
                    NSColor::labelColor().colorWithAlphaComponent(0.28)
                };
                notch_color.setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(notch_rect, 0.5, 0.5).fill();

                ctx.restoreGraphicsState();
            }

            // 4. Tactile circular thumb cap with soft Apple-style drop shadow
            let knob_inset = 1.0;
            let knob_d = track_h - knob_inset * 2.0;
            let knob_x = (0.5 + fill_w - knob_d - knob_inset)
                .clamp(0.5 + knob_inset, (w - 0.5 - knob_d - knob_inset).max(0.5 + knob_inset));
            let knob_rect = CGRect::new(
                CGPoint::new(knob_x, track_y + knob_inset),
                CGSize::new(knob_d, knob_d),
            );
            let knob_path = NSBezierPath::bezierPathWithOvalInRect(knob_rect);

            if let Some(ctx) = NSGraphicsContext::currentContext() {
                ctx.saveGraphicsState();
                let shadow = NSShadow::new();
                shadow.setShadowOffset(CGSize::new(-0.5, -0.5));
                shadow.setShadowBlurRadius(3.0);
                shadow.setShadowColor(Some(&NSColor::colorWithCalibratedWhite_alpha(
                    0.0,
                    if muted { 0.14 } else { 0.26 },
                )));
                shadow.set();

                let knob_color = if muted {
                    NSColor::colorWithCalibratedWhite_alpha(0.92, 0.72)
                } else {
                    NSColor::colorWithCalibratedWhite_alpha(1.0, 0.99)
                };
                knob_color.setFill();
                knob_path.fill();
                ctx.restoreGraphicsState();
            }

            // Subtle crisp specular edge on the thumb
            NSColor::colorWithCalibratedWhite_alpha(0.0, 0.10).setStroke();
            knob_path.setLineWidth(0.5);
            knob_path.stroke();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.clickCount() >= 2 {
                // Double-click snaps straight back to 100% (zero-overhead state)
                self.ivars().value.set(1.0);
                self.ivars().muted.set(false);
                self.setNeedsDisplay(true);
                self.send_action();
                return;
            }
            self.ivars().dragging.set(true);
            self.update_from_event(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if self.ivars().dragging.get() {
                self.update_from_event(event);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.ivars().dragging.set(false);
            self.setNeedsDisplay(true);
        }

        /// Silky two-finger trackpad scroll for effortless fine volume adjustment.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let dy = event.scrollingDeltaY();
            let dx = event.scrollingDeltaX();
            let delta = if dx.abs() > dy.abs() { -dx } else { dy };
            if delta.abs() < 0.05 {
                return;
            }
            let step = if event.hasPreciseScrollingDeltas() {
                delta * 0.0045
            } else {
                delta * 0.04
            };
            let mut next = (self.ivars().value.get() + step).clamp(0.0, MAX_VALUE);
            if (next - 1.0).abs() < 0.015 {
                next = 1.0;
            }
            self.ivars().value.set(next);
            if next > 0.01 && self.ivars().muted.get() {
                self.ivars().muted.set(false);
            }
            self.setNeedsDisplay(true);
            self.send_action();
        }
    }
);

impl FeatherSlider {
    pub fn new(mtm: MainThreadMarker, frame: CGRect, initial: f32, muted: bool) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(FeatherSliderIvars {
            value: Cell::new((initial as f64).clamp(0.0, MAX_VALUE)),
            muted: Cell::new(muted),
            dragging: Cell::new(false),
            hovered: Cell::new(false),
            tag: Cell::new(0),
            target: RefCell::new(None),
            action: Cell::new(None),
        });
        let slider: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };

        let opts = NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                mtm.alloc(),
                slider.bounds(),
                opts,
                Some(&slider),
                None,
            )
        };
        slider.addTrackingArea(&area);
        slider
    }

    pub fn set_tag(&self, tag: isize) {
        self.ivars().tag.set(tag);
    }

    pub fn slider_tag(&self) -> isize {
        self.ivars().tag.get()
    }

    pub fn value(&self) -> f32 {
        self.ivars().value.get() as f32
    }

    pub fn is_dragging(&self) -> bool {
        self.ivars().dragging.get()
    }

    pub fn set_muted(&self, muted: bool) {
        self.ivars().muted.set(muted);
        self.setNeedsDisplay(true);
    }

    pub fn set_target_action(&self, target: &NSObject, action: Sel) {
        *self.ivars().target.borrow_mut() = Some(Weak::new(target));
        self.ivars().action.set(Some(action));
    }

    fn update_from_event(&self, event: &NSEvent) {
        let loc = self.convertPoint_fromView(event.locationInWindow(), None);
        let w = self.bounds().size.width.max(1.0);
        let mut val = (loc.x / w).clamp(0.0, 1.0) * MAX_VALUE;
        // Light magnetic snap around 100% so returning to zero-overhead is effortless
        if (val - 1.0).abs() < SNAP_THRESHOLD {
            val = 1.0;
        }
        self.ivars().value.set(val);
        if val > 0.01 && self.ivars().muted.get() {
            self.ivars().muted.set(false);
        }
        self.setNeedsDisplay(true);
        self.send_action();
    }

    fn send_action(&self) {
        let target = self
            .ivars()
            .target
            .borrow()
            .as_ref()
            .and_then(|w| w.load());
        let Some(target) = target else {
            return;
        };
        let Some(action) = self.ivars().action.get() else {
            return;
        };
        unsafe {
            let _: () = msg_send![&*target, performSelector: action, withObject: self];
        }
    }
}
