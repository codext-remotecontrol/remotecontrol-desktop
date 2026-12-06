//! WebKit settings Tauri does not expose (macOS).

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObjectProtocol};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_foundation::{NSArray, NSString};
use objc2_web_kit::WKWebViewConfiguration;

/// WebKit's flag that limits page rendering to about 60 fps even on 120 Hz displays.
const NEAR_60_FPS: &str = "PreferPageRenderingUpdatesNear60FPSEnabled";

/// A webview configuration whose pages render at the display's refresh rate (120 Hz on ProMotion) instead of
/// about 60 fps. The flag is private WebKit API ( `_WKFeature`) and only takes effect for pages created
/// afterwards; where it is missing the configuration is a plain one.
pub fn full_refresh_rate_configuration(mtm: MainThreadMarker) -> Retained<WKWebViewConfiguration> {
    let config = unsafe { WKWebViewConfiguration::new(mtm) };
    let prefs = unsafe { config.preferences() };
    let Some(cls) = AnyClass::get(c"WKPreferences") else {
        return config;
    };
    let has_features: Bool = unsafe { msg_send![cls, respondsToSelector: sel!(_features)] };
    if !has_features.as_bool() || !prefs.respondsToSelector(sel!(_setEnabled:forFeature:)) {
        tracing::debug!("WebKit has no feature flags; pages render at about 60 fps");
        return config;
    }
    let features: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![cls, _features] };
    for feature in features.iter().flat_map(|f| f.iter()) {
        let key: Option<Retained<NSString>> = unsafe { msg_send![&*feature, key] };
        if key.is_some_and(|k| k.to_string() == NEAR_60_FPS) {
            let _: () = unsafe { msg_send![&*prefs, _setEnabled: Bool::NO, forFeature: &*feature] };
        }
    }
    config
}
