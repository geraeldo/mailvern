//! Network change detection and cross-task cancellation signal for IMAP connections.
//!
//! When macOS switches Wi-Fi, VPN, or Ethernet interfaces, existing TCP sockets become half-open
//! blackholes because the local IP changes without a FIN/RST. `NetworkSignal` lets every active
//! `TrackedStream` abort immediately instead of stalling until a 60–120s timeout, and wakes IDLE
//! and retry loops as soon as a route is back up.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::futures::OwnedNotified;
use tokio::sync::Notify;

/// Shared network generation and online-recovery signal cloned into every worker and stream.
#[derive(Clone, Default)]
pub struct NetworkSignal {
    gen: Arc<AtomicU64>,
    change_notify: Arc<Notify>,
    online_gen: Arc<AtomicU64>,
    online_notify: Arc<Notify>,
}

impl NetworkSignal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current network generation; sockets born before a later bump will abort immediately.
    pub fn current(&self) -> u64 {
        self.gen.load(Ordering::SeqCst)
    }

    /// Current online-recovery generation.
    pub fn online_gen(&self) -> u64 {
        self.online_gen.load(Ordering::SeqCst)
    }

    /// Bumps the network generation and wakes every socket/connect waiting on an older generation.
    pub fn bump(&self) -> u64 {
        let next = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.change_notify.notify_waiters();
        next
    }

    /// Marks the network as online/settled and wakes backoff & retry waiters.
    pub fn mark_online(&self) -> u64 {
        let next = self.online_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.online_notify.notify_waiters();
        next
    }

    /// Owned notification future for use inside `AsyncRead`/`AsyncWrite` poll loops.
    pub(crate) fn change_notified_owned(&self) -> OwnedNotified {
        self.change_notify.clone().notified_owned()
    }

    /// Waits until `current()` advances past `since`.
    pub async fn wait_change(&self, since: u64) -> u64 {
        loop {
            let notified = self.change_notify.notified();
            let cur = self.current();
            if cur != since {
                return cur;
            }
            notified.await;
        }
    }

    /// Waits until `online_gen()` advances past `since`.
    pub async fn wait_online(&self, since: u64) -> u64 {
        loop {
            let notified = self.online_notify.notified();
            let cur = self.online_gen();
            if cur != since {
                return cur;
            }
            notified.await;
        }
    }
}

/// Summary of a macOS network configuration change event.
#[derive(Clone, Copy, Debug)]
pub struct NetworkChange {
    /// True when IPv4 or IPv6 primary route/interface changed (existing sockets may be dead).
    pub route_changed: bool,
    /// True when at least one primary IPv4 or IPv6 route is currently present.
    pub has_route: bool,
}

/// Starts a low-overhead OS network path monitor on a dedicated background thread.
/// On macOS this watches `State:/Network/Global/{IPv4,IPv6,DNS}` via `SCDynamicStore`.
#[cfg(target_os = "macos")]
pub fn spawn_monitor(on_change: impl Fn(NetworkChange) + Send + Sync + 'static) {
    let cb: Box<dyn Fn(NetworkChange) + Send + Sync> = Box::new(on_change);
    let _ = std::thread::Builder::new()
        .name("mailvern-netwatch".into())
        .spawn(move || macos::run_monitor(cb));
}

#[cfg(not(target_os = "macos"))]
pub fn spawn_monitor(_on_change: impl Fn(NetworkChange) + Send + Sync + 'static) {}

#[cfg(target_os = "macos")]
mod macos {
    use super::NetworkChange;
    use std::ffi::{c_char, c_void};
    use std::ptr;

    type CFAllocatorRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFIndex = isize;
    type CFPropertyListRef = *const c_void;
    type CFRunLoopRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type SCDynamicStoreRef = *mut c_void;
    type Boolean = u8;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    struct SCDynamicStoreContext {
        version: CFIndex,
        info: *mut c_void,
        retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<extern "C" fn(*const c_void)>,
        copy_description: Option<extern "C" fn(*const c_void) -> *const c_void>,
    }

    type SCDynamicStoreCallBack =
        extern "C" fn(store: SCDynamicStoreRef, changed_keys: CFArrayRef, info: *mut c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        static kCFRunLoopCommonModes: CFStringRef;

        fn CFStringCreateWithCString(alloc: CFAllocatorRef, c_str: *const c_char, encoding: u32) -> CFStringRef;
        fn CFArrayCreate(
            alloc: CFAllocatorRef,
            values: *const *const c_void,
            num_values: CFIndex,
            call_backs: *const c_void,
        ) -> CFArrayRef;
        fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
        fn CFEqual(cf1: CFTypeRef, cf2: CFTypeRef) -> Boolean;
        fn CFRelease(cf: CFTypeRef);
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    extern "C" {
        fn SCDynamicStoreCreate(
            allocator: CFAllocatorRef,
            name: CFStringRef,
            callout: SCDynamicStoreCallBack,
            context: *mut SCDynamicStoreContext,
        ) -> SCDynamicStoreRef;
        fn SCDynamicStoreSetNotificationKeys(
            store: SCDynamicStoreRef,
            keys: CFArrayRef,
            patterns: CFArrayRef,
        ) -> Boolean;
        fn SCDynamicStoreCreateRunLoopSource(
            allocator: CFAllocatorRef,
            store: SCDynamicStoreRef,
            order: CFIndex,
        ) -> CFRunLoopSourceRef;
        fn SCDynamicStoreCopyValue(store: SCDynamicStoreRef, key: CFStringRef) -> CFPropertyListRef;
    }

    struct MonitorState {
        ipv4_key: CFStringRef,
        ipv6_key: CFStringRef,
        on_change: Box<dyn Fn(NetworkChange) + Send + Sync>,
    }

    unsafe fn cf_str(s: &std::ffi::CStr) -> CFStringRef {
        CFStringCreateWithCString(ptr::null(), s.as_ptr(), K_CF_STRING_ENCODING_UTF8)
    }

    unsafe fn store_has_value(store: SCDynamicStoreRef, key: CFStringRef) -> bool {
        let val = SCDynamicStoreCopyValue(store, key);
        if val.is_null() {
            false
        } else {
            CFRelease(val);
            true
        }
    }

    extern "C" fn on_store_changed(store: SCDynamicStoreRef, changed_keys: CFArrayRef, info: *mut c_void) {
        if info.is_null() || store.is_null() {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            let state = &*(info as *const MonitorState);
            let mut route_changed = false;
            if !changed_keys.is_null() {
                let count = CFArrayGetCount(changed_keys);
                for i in 0..count {
                    let key = CFArrayGetValueAtIndex(changed_keys, i);
                    if !key.is_null()
                        && (CFEqual(key, state.ipv4_key) != 0 || CFEqual(key, state.ipv6_key) != 0)
                    {
                        route_changed = true;
                        break;
                    }
                }
            } else {
                route_changed = true;
            }
            let has_route = store_has_value(store, state.ipv4_key) || store_has_value(store, state.ipv6_key);
            (state.on_change)(NetworkChange { route_changed, has_route });
        }));
    }

    pub fn run_monitor(on_change: Box<dyn Fn(NetworkChange) + Send + Sync>) {
        unsafe {
            let name = cf_str(c"app.mailvern.netwatch");
            let ipv4_key = cf_str(c"State:/Network/Global/IPv4");
            let ipv6_key = cf_str(c"State:/Network/Global/IPv6");
            let dns_key = cf_str(c"State:/Network/Global/DNS");
            if name.is_null() || ipv4_key.is_null() || ipv6_key.is_null() || dns_key.is_null() {
                for p in [name, ipv4_key, ipv6_key, dns_key] {
                    if !p.is_null() {
                        CFRelease(p);
                    }
                }
                return;
            }

            let state = Box::into_raw(Box::new(MonitorState { ipv4_key, ipv6_key, on_change }));
            let mut ctx = SCDynamicStoreContext {
                version: 0,
                info: state as *mut c_void,
                retain: None,
                release: None,
                copy_description: None,
            };
            let store = SCDynamicStoreCreate(ptr::null(), name, on_store_changed, &mut ctx);
            CFRelease(name);
            if store.is_null() {
                let _ = Box::from_raw(state);
                CFRelease(ipv4_key);
                CFRelease(ipv6_key);
                CFRelease(dns_key);
                return;
            }

            let keys = [ipv4_key, ipv6_key, dns_key];
            let keys_arr = CFArrayCreate(ptr::null(), keys.as_ptr(), keys.len() as CFIndex, &kCFTypeArrayCallBacks);
            let ok = !keys_arr.is_null() && SCDynamicStoreSetNotificationKeys(store, keys_arr, ptr::null()) != 0;
            if !keys_arr.is_null() {
                CFRelease(keys_arr);
            }
            if ok {
                let source = SCDynamicStoreCreateRunLoopSource(ptr::null(), store, 0);
                if !source.is_null() {
                    let rl = CFRunLoopGetCurrent();
                    CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                    CFRelease(source);
                    CFRunLoopRun();
                }
            }

            CFRelease(store as CFTypeRef);
            let _ = Box::from_raw(state);
            CFRelease(ipv4_key);
            CFRelease(ipv6_key);
            CFRelease(dns_key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn signal_wakes_change_and_online_waiters() {
        let sig = NetworkSignal::new();
        let g0 = sig.current();
        let o0 = sig.online_gen();

        let s1 = sig.clone();
        let wait_change = tokio::spawn(async move { s1.wait_change(g0).await });
        let s2 = sig.clone();
        let wait_online = tokio::spawn(async move { s2.wait_online(o0).await });

        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(sig.bump(), g0 + 1);
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), wait_change).await.unwrap().unwrap(), g0 + 1);

        assert_eq!(sig.mark_online(), o0 + 1);
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), wait_online).await.unwrap().unwrap(), o0 + 1);
    }

    #[tokio::test]
    async fn wait_change_returns_immediately_if_already_bumped() {
        let sig = NetworkSignal::new();
        let g0 = sig.current();
        sig.bump();
        let g1 = tokio::time::timeout(Duration::from_millis(100), sig.wait_change(g0)).await.unwrap();
        assert_eq!(g1, g0 + 1);
    }
}
