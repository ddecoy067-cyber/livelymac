//! Launch at Login, through ServiceManagement.
//!
//! SMAppService needs a real .app bundle.  When it is not there, the switch in
//! the page is disabled and the app keeps working.

use std::ffi::CStr;

use objc2::runtime::AnyClass;
use objc2_foundation::NSBundle;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use super::store::LoginItem as LoginItemTrait;

pub struct LoginItem;

fn has_class() -> bool {
    let name = CStr::from_bytes_with_nul(b"SMAppService\0").expect("static C string");
    AnyClass::get(name).is_some()
}

impl LoginItem {
    pub fn is_supported() -> bool {
        has_class()
            && NSBundle::mainBundle()
                .bundleIdentifier()
                .map(|value| !value.to_string().is_empty())
                .unwrap_or(false)
    }

    pub fn is_enabled() -> bool {
        if !Self::is_supported() {
            return false;
        }
        unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
    }

    pub fn set(enabled: bool) -> bool {
        if !Self::is_supported() {
            return false;
        }
        unsafe {
            let service = SMAppService::mainAppService();
            let result = if enabled {
                service.registerAndReturnError()
            } else {
                service.unregisterAndReturnError()
            };
            result.is_ok()
        }
    }
}

impl LoginItemTrait for LoginItem {
    fn is_supported(&self) -> bool {
        LoginItem::is_supported()
    }
    fn is_enabled(&self) -> bool {
        LoginItem::is_enabled()
    }
    fn set(&self, enabled: bool) -> bool {
        LoginItem::set(enabled)
    }
}
