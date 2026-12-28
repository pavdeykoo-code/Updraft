//! Opening Updraft when the user logs in: an ordinary Login Item, listed in System Settings.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSError;

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

fn me() -> Retained<AnyObject> { unsafe { msg_send![class!(SMAppService), mainAppService] } }

pub fn on() -> bool { let s: isize = unsafe { msg_send![&*me(), status] }; s == 1 }

pub fn set(on: bool) -> Result<(), String> {
    let r: Result<(), Retained<NSError>> = unsafe {
        if on { msg_send![&*me(), registerAndReturnError: _] } else { msg_send![&*me(), unregisterAndReturnError: _] }
    };
    r.map_err(|e| e.localizedDescription().to_string())
}

/// macOS opened it at login, so the box shouldn't pop up.
pub fn just_logged_in() -> bool {
    let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
    unsafe {
        let m: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let e: Option<Retained<AnyObject>> = msg_send![&*m, currentAppleEvent];
        let Some(e) = e else { return false };
        let d: Option<Retained<AnyObject>> = msg_send![&*e, paramDescriptorForKeyword: code(b"prdt")];
        d.is_some_and(|d| { let c: u32 = msg_send![&*d, enumCodeValue]; c == code(b"lgit") })
    }
}
