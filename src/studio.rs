//! The voice panel: who speaks, and how it sounds.
use crate::{App, VOICES};
use objc2::rc::Retained;
use objc2::{sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;

/// Name, what the ends mean, lowest, highest, normal.
pub const KNOBS: [(&str, &str, &str, f64, f64, f64); 4] = [
    ("Pitch", "Deeper", "Higher", -6.0, 6.0, 0.0),
    ("Speed", "Slower", "Faster", 0.7, 1.4, 1.0),
    ("Tone", "Crisp", "Warm", -1.0, 1.0, 0.0),
    ("Echo", "None", "Big room", 0.0, 1.0, 0.0),
];
pub const PLAIN: [f64; 4] = [0.0, 1.0, 0.0, 0.0];

fn ns(s: &str) -> Retained<NSString> { NSString::from_str(s) }
fn key(n: usize) -> Retained<NSString> { ns(&format!("tune{}", KNOBS[n].0)) }

/// Close to the middle counts as the middle, so normal is easy to find again.
pub fn snap(n: usize, v: f64) -> f64 {
    let k = KNOBS[n];
    let v = if v.is_finite() { v.clamp(k.3, k.4) } else { k.5 };
    if (v - k.5).abs() < (k.4 - k.3) * 0.03 { k.5 } else { v }
}

pub fn load() -> [f64; 4] {
    let d = NSUserDefaults::standardUserDefaults();
    std::array::from_fn(|n| if d.objectForKey(&key(n)).is_some() { snap(n, d.doubleForKey(&key(n))) } else { PLAIN[n] })
}

pub fn command(t: [f64; 4]) -> String { format!("tune {:.2} {:.2} {:.2} {:.2}", t[0], t[1], t[2], t[3]) }

impl App {
    /// One knob was moved, and the user hears the difference.
    pub fn tune(&self, n: usize, v: f64) {
        if n >= KNOBS.len() { return }
        let mut t = self.ivars().tuned.get();
        t[n] = snap(n, v);
        self.retune(t);
    }

    pub fn retune(&self, t: [f64; 4]) {
        self.ivars().tuned.set(t);
        let d = NSUserDefaults::standardUserDefaults();
        for (n, v) in t.iter().enumerate() { d.setDouble_forKey(*v, &key(n)); }
        self.tell_ears(&command(t));
        self.try_voice();
    }

    pub fn studio(&self) -> Retained<NSView> {
        let mtm = self.mtm();
        let v = NSView::initWithFrame(NSView::alloc(mtm), crate::rect(0.0, 0.0, 380.0, 236.0));
        let label = |s: &str, x: f64, y: f64, w: f64, small: bool, align: NSTextAlignment| {
            let l = NSTextField::labelWithString(&ns(s), mtm);
            l.setFont(Some(&NSFont::systemFontOfSize(if small { 10.0 } else { 13.0 })));
            if small { l.setTextColor(Some(&NSColor::secondaryLabelColor())) }
            l.setAlignment(align);
            l.setFrame(crate::rect(x, y, w, if small { 13.0 } else { 18.0 }));
            v.addSubview(&l);
        };
        label("Voice", 0.0, 209.0, 60.0, false, NSTextAlignment::Left);
        let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), crate::rect(64.0, 204.0, 226.0, 26.0), false);
        for x in VOICES { p.addItemWithTitle(&ns(x.0)); }
        p.selectItemAtIndex(self.ivars().speaker.get() as isize);
        unsafe { p.setTarget(Some(self)); p.setAction(Some(sel!(studioVoice:))) };
        v.addSubview(&p);
        let play = unsafe { NSButton::buttonWithTitle_target_action(&ns("Play"), Some(self), Some(sel!(studioPlay:)), mtm) };
        play.setFrame(crate::rect(296.0, 202.0, 84.0, 30.0));
        v.addSubview(&play);
        for (n, k) in KNOBS.iter().enumerate() {
            let y = 156.0 - 50.0 * n as f64;
            label(k.0, 0.0, y + 14.0, 60.0, false, NSTextAlignment::Left);
            let s = unsafe { NSSlider::sliderWithValue_minValue_maxValue_target_action(self.ivars().tuned.get()[n], k.3, k.4, Some(self), Some(sel!(studioKnob:)), mtm) };
            s.setContinuous(false); // once, on letting go
            s.setTag(n as isize);
            s.setTrackFillColor(Some(&NSColor::systemOrangeColor()));
            s.setAccessibilityLabel(Some(&ns(k.0)));
            s.setFrame(crate::rect(66.0, y + 12.0, 312.0, 24.0));
            v.addSubview(&s);
            label(k.1, 68.0, y - 2.0, 100.0, true, NSTextAlignment::Left);
            label(k.2, 276.0, y - 2.0, 100.0, true, NSTextAlignment::Right);
        }
        v
    }

    pub fn studio_window(&self) {
        loop {
            let a = self.alert("Voice", "Move a slider and let go to hear it. Your changes are saved as you go.", "Done", Some("Back to normal"));
            let v = self.studio();
            a.setAccessoryView(Some(&v));
            a.layout();
            if self.run(&a) == NSAlertFirstButtonReturn { return }
            self.retune(PLAIN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn knobs_stay_in_range_and_find_the_middle() {
        assert_eq!(snap(0, 99.0), 6.0);
        assert_eq!(snap(0, 0.2), 0.0);
        assert_eq!(snap(1, f64::NAN), 1.0);
        assert_eq!(snap(1, 0.1), 0.7);
        assert_eq!(command(PLAIN), "tune 0.00 1.00 0.00 0.00");
    }
}
