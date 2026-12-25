use std::cell::{Cell, RefCell};

use objc2::rc::{Retained, Weak};
use objc2::runtime::Sel;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBezierPath, NSColor, NSEvent, NSView};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSObject, NSObjectProtocol};

const MAX_VALUE: f64 = 1.5; // 150%
const SNAP_THRESHOLD: f64 = 0.025; // Light snap to 100% (zero-overhead point)

pub struct FeatherSliderIvars {
    value: Cell<f64>,
    muted: Cell<bool>,
    dragging: Cell<bool>,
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
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: CGRect) {
            let bounds = self.bounds();
            let w = bounds.size.width;
            let h = bounds.size.height;
            let track_h = 20.0_f64.min(h - 2.0);
            let track_y = (h - track_h) / 2.0;
            let radius = track_h / 2.0;

            let track_rect = CGRect::new(CGPoint::new(0.0, track_y), CGSize::new(w, track_h));
            let track_path =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(track_rect, radius, radius);

            // Track background (frosted recessed pill)
            NSColor::colorWithCalibratedWhite_alpha(1.0, 0.10).setFill();
            track_path.fill();

            let val = self.ivars().value.get().clamp(0.0, MAX_VALUE);
            let muted = self.ivars().muted.get();
            let ratio = val / MAX_VALUE;
            let fill_w = (w * ratio).max(if val > 0.001 { track_h } else { 0.0 });

            // Filled level bar clipped inside the pill
            if fill_w > 0.5 {
                let fill_rect = CGRect::new(CGPoint::new(0.0, track_y), CGSize::new(fill_w, track_h));
                let fill_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    fill_rect, radius, radius,
                );
                let fill_color = if muted {
                    NSColor::colorWithCalibratedWhite_alpha(0.65, 0.35)
                } else if val > 1.005 {
                    // Warm amber tint for >100% boost
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.96, 0.65, 0.22, 0.90)
                } else {
                    // Crisp mint-teal accent matching FeatherMixer icon
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.84, 0.72, 0.88)
                };
                fill_color.setFill();
                fill_path.fill();
            }

            // Subtle 100% notch marker at 1.0 / 1.5 (66.7%)
            let notch_x = (w * (1.0 / MAX_VALUE)).round();
            let notch_rect = CGRect::new(
                CGPoint::new(notch_x - 0.75, track_y + 4.0),
                CGSize::new(1.5, track_h - 8.0),
            );
            NSColor::colorWithCalibratedWhite_alpha(1.0, 0.35).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(notch_rect, 0.75, 0.75).fill();

            // Crisp circular knob inside the right edge of the fill
            let knob_d = track_h - 4.0;
            let knob_x = (fill_w - knob_d - 2.0).clamp(2.0, (w - knob_d - 2.0).max(2.0));
            let knob_rect = CGRect::new(
                CGPoint::new(knob_x, track_y + 2.0),
                CGSize::new(knob_d, knob_d),
            );
            let knob_path = NSBezierPath::bezierPathWithOvalInRect(knob_rect);
            let knob_alpha = if muted { 0.55 } else { 0.96 };
            NSColor::colorWithCalibratedWhite_alpha(1.0, knob_alpha).setFill();
            knob_path.fill();

            // Hairline pill border
            NSColor::colorWithCalibratedWhite_alpha(1.0, 0.16).setStroke();
            track_path.setLineWidth(0.8);
            track_path.stroke();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.clickCount() >= 2 {
                // Double-click resets cleanly to 100% (releases Process Tap -> 0% overhead)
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
        }
    }
);

impl FeatherSlider {
    pub fn new(mtm: MainThreadMarker, frame: CGRect, initial: f32, muted: bool) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(FeatherSliderIvars {
            value: Cell::new((initial as f64).clamp(0.0, MAX_VALUE)),
            muted: Cell::new(muted),
            dragging: Cell::new(false),
            tag: Cell::new(0),
            target: RefCell::new(None),
            action: Cell::new(None),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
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
