//! Read the selected macOS input method, not the underlying keyboard layout
//! (Pinyin also uses an ASCII layout). Never change the user's input source.
use std::ffi::{c_char, c_void, CStr};
use std::time::{Duration, Instant};

type CFTypeRef = *const c_void;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyInputSourceLanguages: CFTypeRef;
    fn TISCopyCurrentKeyboardInputSource() -> CFTypeRef;
    fn TISGetInputSourceProperty(source: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, size: isize, encoding: u32) -> u8;
}

fn token(language: &str) -> &'static str {
    match language.split(['-', '_']).next() {
        Some("zh" | "yue" | "cmn") => "CHINESE",
        Some("ja") => "JAPANESE",
        Some("ko") => "KOREAN",
        _ => "ROMAN",
    }
}

fn current() -> Option<&'static str> {
    const UTF8: u32 = 0x0800_0100;
    let mut buf = [0 as c_char; 128];
    // SAFETY: TIS is queried on the main thread. The source owns the borrowed
    // language array and its strings until release. Copy only the primary tag.
    unsafe {
        let source = TISCopyCurrentKeyboardInputSource();
        if source.is_null() {
            return None;
        }
        let languages = TISGetInputSourceProperty(source, kTISPropertyInputSourceLanguages);
        let ok = !languages.is_null() && CFArrayGetCount(languages) > 0 && {
            let first = CFArrayGetValueAtIndex(languages, 0);
            !first.is_null() && CFStringGetCString(first, buf.as_mut_ptr(), 128, UTF8) != 0
        };
        CFRelease(source);
        if ok {
            CStr::from_ptr(buf.as_ptr()).to_str().ok().map(token)
        } else {
            None
        }
    }
}

/// Source switching need not produce a key or composition event in the game.
#[derive(Default)]
pub(crate) struct LanguageMonitor(Option<Instant>);

impl LanguageMonitor {
    pub(crate) fn poll(&mut self, active: bool) -> Option<&'static str> {
        if !active {
            self.0 = None;
            return None;
        }
        if self
            .0
            .is_some_and(|last| last.elapsed() < Duration::from_millis(100))
        {
            return None;
        }
        self.0 = Some(Instant::now());
        objc2_foundation::MainThreadMarker::new()?;
        current()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn input_language_matches_framexml_tokens() {
        for code in ["zh-Hans", "zh-Hant", "zh_CN", "yue-Hant", "zh"] {
            assert_eq!(super::token(code), "CHINESE");
        }
        assert_eq!(super::token("en-US"), "ROMAN");
        assert_eq!(super::token("ja"), "JAPANESE");
        assert_eq!(super::token("ko"), "KOREAN");
    }
}
