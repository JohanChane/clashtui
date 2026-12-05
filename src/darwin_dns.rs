//! Minimal macOS wrapper for `sing-box` system launchd services.
//!
//! Registers a session-scoped temporary DNS resolver via macOS `SystemConfiguration`
//! (`SCDynamicStoreAddTemporaryValue`) whenever `sing-box` runs with TUN `auto_route`
//! enabled and at least one non-`local` DNS upstream configured. When the wrapper
//! exits (or is killed), `configd` removes the key automatically without modifying
//! persistent network preferences.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TunDnsSpec {
    tun_addrs: Vec<IpAddr>,
    dns_servers: Vec<IpAddr>,
}

#[cfg(target_os = "macos")]
mod runtime {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Command, ExitStatus};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

    const POLL_WAIT_TUN_MS: c_int = 50;

    static TERM_SIGNAL: AtomicI32 = AtomicI32::new(0);
    static HUP_RECEIVED: AtomicBool = AtomicBool::new(false);
    static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);
    static STORE_KEY_SEQ: AtomicU64 = AtomicU64::new(0);

    struct WakeFdGuard;
    impl Drop for WakeFdGuard {
        fn drop(&mut self) {
            WAKE_WRITE_FD.store(-1, Ordering::Release);
        }
    }

    fn notify_wake() {
        let fd = WAKE_WRITE_FD.load(Ordering::Acquire);
        if fd < 0 {
            return;
        }
        let saved = nix::errno::Errno::last_raw();
        let byte = 1u8;
        let _ = unsafe { libc::write(fd, (&raw const byte).cast(), 1) };
        nix::errno::Errno::set_raw(saved);
    }

    fn drain_wake(read_fd: c_int) {
        let mut buf = [0u8; 64];
        loop {
            let count = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            if count > 0 {
                continue;
            }
            if count < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }

    fn wait_wake(read_fd: c_int, timeout_ms: c_int) {
        let mut pfd = libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let _ = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
    }

    /// Entry point invoked by `/Library/LaunchDaemons/clashtui_singbox.plist`.
    pub(crate) fn run(config_path: &Path, command_args: &[String]) -> i32 {
        let Some((program, args)) = command_args.split_first() else {
            eprintln!("[clashtui] missing sing-box command to execute");
            return 2;
        };

        TERM_SIGNAL.store(0, Ordering::Relaxed);
        HUP_RECEIVED.store(false, Ordering::Relaxed);

        run_loop(config_path, program, args)
    }

    pub(super) fn run_loop(config_path: &Path, program: &str, args: &[String]) -> i32 {
        let (wake_read, wake_write) = match io::pipe() {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("[clashtui] failed to create signal wake pipe: {err}");
                return 1;
            }
        };
        if let Err(err) = crate::command::prepare_pipe(&wake_read)
            .and_then(|()| crate::command::prepare_pipe(&wake_write))
        {
            eprintln!("[clashtui] failed to configure signal wake pipe: {err}");
            return 1;
        }
        WAKE_WRITE_FD.store(wake_write.as_raw_fd(), Ordering::Release);
        let _wake_guard = WakeFdGuard;
        let wake_read_fd = wake_read.as_raw_fd();

        install_signal_handlers();

        let mut desired = load_tun_dns_spec(config_path);
        let mut active_spec: Option<TunDnsSpec> = None;
        let mut registration: Option<DnsRegistration> = None;
        let mut failed_spec: Option<TunDnsSpec> = None;

        let mut child = match Command::new(program).args(args).spawn() {
            Ok(child) => child,
            Err(err) => {
                eprintln!("[clashtui] failed to spawn {program}: {err}");
                return 1;
            }
        };
        let child_pid = child.id() as libc::pid_t;

        loop {
            drain_wake(wake_read_fd);

            let term = TERM_SIGNAL.load(Ordering::Acquire);
            if term != 0 {
                clear_dns(&mut registration, &mut active_spec);
                forward_signal(child_pid, term);
                return match child.wait() {
                    Ok(status) => exit_code(status),
                    Err(_) => 128 + term,
                };
            }

            if HUP_RECEIVED.swap(false, Ordering::AcqRel) {
                forward_signal(child_pid, libc::SIGHUP);
                desired = load_tun_dns_spec(config_path);
                failed_spec = None;
                if desired != active_spec {
                    clear_dns(&mut registration, &mut active_spec);
                }
            }

            match child.try_wait() {
                Ok(Some(status)) => {
                    clear_dns(&mut registration, &mut active_spec);
                    return exit_code(status);
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!("[clashtui] failed to wait on child process: {err}");
                    clear_dns(&mut registration, &mut active_spec);
                    return 1;
                }
            }

            let waiting_for_tun = if let Some(spec) = desired.as_ref() {
                if active_spec.as_ref() != Some(spec) && failed_spec.as_ref() != Some(spec) {
                    if has_interface_addr(&spec.tun_addrs) {
                        match DnsRegistration::register(&spec.dns_servers) {
                            Ok(reg) => {
                                registration = Some(reg);
                                active_spec = Some(spec.clone());
                                flush_dns_cache();
                            }
                            Err(err) => {
                                eprintln!("[clashtui] macOS TUN DNS registration failed: {err}");
                                failed_spec = Some(spec.clone());
                            }
                        }
                        false
                    } else {
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            };

            let timeout_ms = if waiting_for_tun {
                POLL_WAIT_TUN_MS
            } else {
                -1
            };
            wait_wake(wake_read_fd, timeout_ms);
        }
    }

    fn clear_dns(registration: &mut Option<DnsRegistration>, active_spec: &mut Option<TunDnsSpec>) {
        if registration.take().is_some() {
            *active_spec = None;
            flush_dns_cache();
        }
    }

    fn exit_code(status: ExitStatus) -> i32 {
        if let Some(code) = status.code() {
            code
        } else if let Some(sig) = status.signal() {
            128 + sig
        } else {
            1
        }
    }

    fn forward_signal(pid: libc::pid_t, sig: c_int) {
        if pid > 0 {
            // SAFETY: `pid > 0` targets only the spawned sing-box child process.
            unsafe {
                libc::kill(pid, sig);
            }
        }
    }

    extern "C" fn handle_term_signal(sig: c_int) {
        let _ = TERM_SIGNAL.compare_exchange(0, sig, Ordering::AcqRel, Ordering::Acquire);
        notify_wake();
    }

    extern "C" fn handle_hup_signal(_sig: c_int) {
        HUP_RECEIVED.store(true, Ordering::Release);
        notify_wake();
    }

    extern "C" fn handle_chld_signal(_sig: c_int) {
        notify_wake();
    }

    fn install_signal_handlers() {
        register_signal(libc::SIGTERM, handle_term_signal);
        register_signal(libc::SIGINT, handle_term_signal);
        register_signal(libc::SIGHUP, handle_hup_signal);
        register_signal(libc::SIGCHLD, handle_chld_signal);
    }

    fn register_signal(sig: c_int, handler: extern "C" fn(c_int)) {
        // SAFETY: `sigaction` is initialized before passing to `libc::sigaction`, and
        // the handlers only perform async-signal-safe atomic stores and pipe writes.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handler as *const () as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut sa.sa_mask);
            libc::sigaction(sig, &raw const sa, ptr::null_mut());
        }
    }

    fn flush_dns_cache() {
        let _ = Command::new("/usr/bin/dscacheutil")
            .arg("-flushcache")
            .status();
    }

    fn load_tun_dns_spec(config_path: &Path) -> Option<TunDnsSpec> {
        let content = match std::fs::read_to_string(config_path) {
            Ok(content) => content,
            Err(err) => {
                eprintln!(
                    "[clashtui] macOS TUN DNS skipped: cannot read {}: {err}",
                    config_path.display()
                );
                return None;
            }
        };
        let root: Value = match serde_json::from_str(&content) {
            Ok(val) => val,
            Err(err) => {
                eprintln!(
                    "[clashtui] macOS TUN DNS skipped: invalid JSON in {}: {err}",
                    config_path.display()
                );
                return None;
            }
        };

        match parse_tun_dns_spec(&root) {
            ParseOutcome::Enabled(spec) => Some(spec),
            ParseOutcome::Disabled => None,
            ParseOutcome::MissingUpstreamDns => {
                eprintln!(
                    "[clashtui] macOS TUN DNS skipped: no non-local dns.servers configured in {}",
                    config_path.display()
                );
                None
            }
        }
    }

    // ── Network interface probe ───────────────────────────────────────────

    pub(super) fn has_interface_addr(targets: &[IpAddr]) -> bool {
        let mut head: *mut libc::ifaddrs = ptr::null_mut();
        // SAFETY: `head` is a valid out-pointer and freed via `freeifaddrs` on success.
        if unsafe { libc::getifaddrs(&raw mut head) } != 0 || head.is_null() {
            return false;
        }

        let mut found = false;
        let mut cur = head;
        while !cur.is_null() {
            // SAFETY: `cur` walks the valid linked list returned by `getifaddrs`.
            let ifa = unsafe { &*cur };
            if !ifa.ifa_addr.is_null() {
                // SAFETY: `ifa_addr` is non-null and its family matches the cast struct.
                let ip = unsafe {
                    match i32::from((*ifa.ifa_addr).sa_family) {
                        libc::AF_INET => {
                            let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                                sin.sin_addr.s_addr,
                            ))))
                        }
                        libc::AF_INET6 => {
                            let sin6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                            Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
                        }
                        _ => None,
                    }
                };
                if let Some(ip) = ip
                    && targets.contains(&ip)
                {
                    found = true;
                    break;
                }
            }
            cur = ifa.ifa_next;
        }

        // SAFETY: `head` was allocated by `getifaddrs`.
        unsafe {
            libc::freeifaddrs(head);
        }
        found
    }

    // ── macOS SystemConfiguration FFI ─────────────────────────────────────

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    type CFTypeRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFNumberRef = *const c_void;
    type SCDynamicStoreRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;

        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFArrayCreate(
            allocator: CFAllocatorRef,
            values: *const CFTypeRef,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
        fn CFDictionaryCreate(
            allocator: CFAllocatorRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFDictionaryRef;
        fn CFNumberCreate(
            allocator: CFAllocatorRef,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFNumberRef;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCreate(
            allocator: CFAllocatorRef,
            name: CFStringRef,
            callout: *const c_void,
            context: *const c_void,
        ) -> SCDynamicStoreRef;
        fn SCDynamicStoreAddTemporaryValue(
            store: SCDynamicStoreRef,
            key: CFStringRef,
            value: CFTypeRef,
        ) -> u8;
        fn SCError() -> c_int;
        fn SCErrorString(status: c_int) -> *const c_char;
    }

    struct CfRef(CFTypeRef);

    impl CfRef {
        fn from_raw(raw: CFTypeRef) -> Result<Self, String> {
            if raw.is_null() {
                Err("CoreFoundation allocation returned null".to_string())
            } else {
                Ok(Self(raw))
            }
        }

        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfRef {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a non-null owned CoreFoundation reference.
            unsafe {
                CFRelease(self.0);
            }
        }
    }

    struct DnsRegistration {
        _session: CfRef,
    }

    impl DnsRegistration {
        fn register(servers: &[IpAddr]) -> Result<Self, String> {
            let label = cf_string("clashtui-singbox")?;
            // SAFETY: `label` is a valid CFStringRef; null callout/context creates a plain session.
            let raw_session = unsafe {
                SCDynamicStoreCreate(ptr::null(), label.as_ptr(), ptr::null(), ptr::null())
            };
            if raw_session.is_null() {
                return Err(format!("SCDynamicStoreCreate: {}", last_sc_error()));
            }
            let session = CfRef(raw_session);

            let seq = STORE_KEY_SEQ.fetch_add(1, Ordering::Relaxed);
            let key_name = format!(
                "State:/Network/Service/clashtui-singbox-{}-{seq}/DNS",
                std::process::id()
            );
            let key = cf_string(&key_name)?;
            let dict = build_dns_dictionary(servers)?;

            // SAFETY: `session`, `key`, and `dict` are valid CoreFoundation objects.
            let ok = unsafe {
                SCDynamicStoreAddTemporaryValue(session.as_ptr(), key.as_ptr(), dict.as_ptr())
            };
            if ok == 0 {
                return Err(format!(
                    "SCDynamicStoreAddTemporaryValue: {}",
                    last_sc_error()
                ));
            }

            Ok(Self { _session: session })
        }
    }

    fn build_dns_dictionary(servers: &[IpAddr]) -> Result<CfRef, String> {
        let server_strings: Vec<String> = servers.iter().map(ToString::to_string).collect();
        let server_array = cf_string_array(&server_strings)?;
        let match_domains = cf_string_array(&[String::new()])?;

        let order: i32 = 1;
        // SAFETY: `order` is a valid `i32` matching `K_CF_NUMBER_SINT32_TYPE`.
        let order_num = CfRef::from_raw(unsafe {
            CFNumberCreate(
                ptr::null(),
                K_CF_NUMBER_SINT32_TYPE,
                (&raw const order).cast::<c_void>(),
            )
        })?;
        let order_ptrs = [order_num.as_ptr()];
        // SAFETY: `order_ptrs` has length 1 and points to a valid CFNumberRef.
        let match_orders = CfRef::from_raw(unsafe {
            CFArrayCreate(
                ptr::null(),
                order_ptrs.as_ptr(),
                1,
                &raw const kCFTypeArrayCallBacks,
            )
        })?;

        let k_servers = cf_string("ServerAddresses")?;
        let k_domains = cf_string("SupplementalMatchDomains")?;
        let k_orders = cf_string("SupplementalMatchOrders")?;

        let keys = [k_servers.as_ptr(), k_domains.as_ptr(), k_orders.as_ptr()];
        let values = [
            server_array.as_ptr(),
            match_domains.as_ptr(),
            match_orders.as_ptr(),
        ];

        // SAFETY: `keys` and `values` each contain 3 valid CoreFoundation object pointers.
        CfRef::from_raw(unsafe {
            CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                keys.len() as isize,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        })
    }

    fn cf_string(value: &str) -> Result<CfRef, String> {
        let cstr = CString::new(value).map_err(|e| format!("invalid CString: {e}"))?;
        // SAFETY: `cstr` is a valid NUL-terminated UTF-8 string.
        CfRef::from_raw(unsafe {
            CFStringCreateWithCString(ptr::null(), cstr.as_ptr(), K_CF_STRING_ENCODING_UTF8)
        })
    }

    fn cf_string_array(values: &[String]) -> Result<CfRef, String> {
        let refs: Vec<CfRef> = values
            .iter()
            .map(|s| cf_string(s))
            .collect::<Result<_, _>>()?;
        let ptrs: Vec<CFTypeRef> = refs.iter().map(CfRef::as_ptr).collect();
        // SAFETY: `ptrs` holds `refs.len()` valid CFStringRefs while `CFArrayCreate` retains them.
        CfRef::from_raw(unsafe {
            CFArrayCreate(
                ptr::null(),
                ptrs.as_ptr(),
                ptrs.len() as isize,
                &raw const kCFTypeArrayCallBacks,
            )
        })
    }

    fn last_sc_error() -> String {
        // SAFETY: `SCError` and `SCErrorString` return a static C string owned by SystemConfiguration.
        unsafe {
            let code = SCError();
            let msg = SCErrorString(code);
            if msg.is_null() {
                format!("code {code}")
            } else {
                CStr::from_ptr(msg).to_string_lossy().into_owned()
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use runtime::run;

// ── Config parsing (cross-platform testable) ──────────────────────────

#[derive(Debug, PartialEq, Eq)]
enum ParseOutcome {
    Enabled(TunDnsSpec),
    Disabled,
    MissingUpstreamDns,
}

fn parse_tun_dns_spec(root: &Value) -> ParseOutcome {
    let Some(inbounds) = root.get("inbounds").and_then(Value::as_array) else {
        return ParseOutcome::Disabled;
    };
    let Some(tun) = inbounds
        .iter()
        .find(|item| item.get("type").and_then(Value::as_str) == Some("tun"))
    else {
        return ParseOutcome::Disabled;
    };

    if tun.get("auto_route").and_then(Value::as_bool) != Some(true) {
        return ParseOutcome::Disabled;
    }
    if tun.get("dns_mode").and_then(Value::as_str) == Some("disabled") {
        return ParseOutcome::Disabled;
    }

    let mut inet4_prefixes = Vec::new();
    let mut inet6_prefixes = Vec::new();
    for raw in crate::config::singbox::tun_addresses(tun) {
        if let Some((ip, prefix)) = parse_cidr(raw) {
            match ip {
                IpAddr::V4(v4) => inet4_prefixes.push((v4, prefix)),
                IpAddr::V6(v6) => inet6_prefixes.push((v6, prefix)),
            }
        }
    }
    if inet4_prefixes.is_empty() && inet6_prefixes.is_empty() {
        return ParseOutcome::Disabled;
    }

    if !has_upstream_dns(root) {
        return ParseOutcome::MissingUpstreamDns;
    }

    let explicit_dns: Vec<IpAddr> = crate::config::singbox::string_values(tun.get("dns_address"))
        .into_iter()
        .filter_map(|s| s.parse::<IpAddr>().ok())
        .collect();

    let mut dns_servers = Vec::new();
    if !explicit_dns.is_empty() {
        if !inet4_prefixes.is_empty() {
            dns_servers.extend(explicit_dns.iter().copied().filter(IpAddr::is_ipv4));
        }
        if !inet6_prefixes.is_empty() {
            dns_servers.extend(explicit_dns.iter().copied().filter(IpAddr::is_ipv6));
        }
    } else {
        if let Some(&(v4, prefix)) = inet4_prefixes.first()
            && let Some(next) = next_ipv4_in_prefix(v4, prefix)
        {
            dns_servers.push(IpAddr::V4(next));
        }
        if let Some(&(v6, prefix)) = inet6_prefixes.first()
            && let Some(next) = next_ipv6_in_prefix(v6, prefix)
        {
            dns_servers.push(IpAddr::V6(next));
        }
    }

    if dns_servers.is_empty() {
        return ParseOutcome::Disabled;
    }

    let mut tun_addrs = Vec::new();
    tun_addrs.extend(inet4_prefixes.into_iter().map(|(ip, _)| IpAddr::V4(ip)));
    tun_addrs.extend(inet6_prefixes.into_iter().map(|(ip, _)| IpAddr::V6(ip)));

    ParseOutcome::Enabled(TunDnsSpec {
        tun_addrs,
        dns_servers,
    })
}

fn is_non_upstream_dns_type(kind: &str) -> bool {
    matches!(kind, "local" | "fakeip" | "hosts" | "predefined" | "block")
}

fn is_non_upstream_dns_address(addr: &str) -> bool {
    matches!(addr, "local" | "fakeip" | "hosts" | "predefined" | "block")
        || addr.starts_with("rcode://")
}

fn has_upstream_dns(root: &Value) -> bool {
    let Some(servers) = root
        .get("dns")
        .and_then(|d| d.get("servers"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    servers.iter().any(|server| {
        if let Some(kind) = server.get("type").and_then(Value::as_str) {
            !is_non_upstream_dns_type(kind)
        } else if let Some(addr) = server.get("address").and_then(Value::as_str) {
            !is_non_upstream_dns_address(addr)
        } else {
            false
        }
    })
}

fn parse_cidr(raw: &str) -> Option<(IpAddr, u8)> {
    let (addr_str, prefix_str) = raw.split_once('/')?;
    let addr: IpAddr = addr_str.parse().ok()?;
    let prefix: u8 = prefix_str.parse().ok()?;
    let max_prefix = match addr {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    (prefix <= max_prefix).then_some((addr, prefix))
}

fn next_ipv4_in_prefix(addr: Ipv4Addr, prefix: u8) -> Option<Ipv4Addr> {
    let raw = u32::from(addr);
    let next = raw.checked_add(1)?;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    ((raw & mask) == (next & mask)).then_some(Ipv4Addr::from(next))
}

fn next_ipv6_in_prefix(addr: Ipv6Addr, prefix: u8) -> Option<Ipv6Addr> {
    let raw = u128::from(addr);
    let next = raw.checked_add(1)?;
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    ((raw & mask) == (next & mask)).then_some(Ipv6Addr::from(next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_dual_stack_tun_with_upstream_dns() {
        let cfg = json!({
            "dns": {
                "servers": [
                    { "tag": "remote", "type": "tls", "server": "8.8.8.8" },
                    { "tag": "local", "type": "https", "server": "223.5.5.5" }
                ]
            },
            "inbounds": [
                {
                    "type": "tun",
                    "address": ["172.18.0.1/30", "fdfe:dcba:9876::1/126"],
                    "auto_route": true,
                    "strict_route": true
                }
            ]
        });

        assert_eq!(
            parse_tun_dns_spec(&cfg),
            ParseOutcome::Enabled(TunDnsSpec {
                tun_addrs: vec![
                    "172.18.0.1".parse().unwrap(),
                    "fdfe:dcba:9876::1".parse().unwrap(),
                ],
                dns_servers: vec![
                    "172.18.0.2".parse().unwrap(),
                    "fdfe:dcba:9876::2".parse().unwrap(),
                ],
            })
        );
    }

    #[test]
    fn respects_explicit_dns_address_and_single_string_fields() {
        let cfg = json!({
            "dns": { "servers": [{ "type": "https", "server": "1.1.1.1" }] },
            "inbounds": [
                {
                    "type": "tun",
                    "address": "172.19.0.1/30",
                    "dns_address": "172.19.0.2",
                    "auto_route": true
                }
            ]
        });

        assert_eq!(
            parse_tun_dns_spec(&cfg),
            ParseOutcome::Enabled(TunDnsSpec {
                tun_addrs: vec!["172.19.0.1".parse().unwrap()],
                dns_servers: vec!["172.19.0.2".parse().unwrap()],
            })
        );
    }

    #[test]
    fn disables_when_tun_absent_or_auto_route_false_or_dns_mode_disabled() {
        let no_tun = json!({
            "dns": { "servers": [{ "type": "tls", "server": "8.8.8.8" }] },
            "inbounds": [{ "type": "mixed", "listen": "127.0.0.1", "listen_port": 2080 }]
        });
        assert_eq!(parse_tun_dns_spec(&no_tun), ParseOutcome::Disabled);

        let no_auto_route = json!({
            "dns": { "servers": [{ "type": "tls", "server": "8.8.8.8" }] },
            "inbounds": [{ "type": "tun", "address": ["172.18.0.1/30"], "auto_route": false }]
        });
        assert_eq!(parse_tun_dns_spec(&no_auto_route), ParseOutcome::Disabled);

        let dns_disabled = json!({
            "dns": { "servers": [{ "type": "tls", "server": "8.8.8.8" }] },
            "inbounds": [{
                "type": "tun",
                "address": ["172.18.0.1/30"],
                "auto_route": true,
                "dns_mode": "disabled"
            }]
        });
        assert_eq!(parse_tun_dns_spec(&dns_disabled), ParseOutcome::Disabled);
    }

    #[test]
    fn skips_when_no_upstream_dns_servers_configured() {
        let no_dns = json!({
            "inbounds": [{ "type": "tun", "address": ["172.18.0.1/30"], "auto_route": true }]
        });
        assert_eq!(
            parse_tun_dns_spec(&no_dns),
            ParseOutcome::MissingUpstreamDns
        );

        let virtual_only = json!({
            "dns": {
                "servers": [
                    { "type": "local", "tag": "sys" },
                    { "type": "fakeip", "tag": "fake" },
                    { "type": "hosts", "tag": "hosts" },
                    { "type": "predefined", "tag": "predef" },
                    { "address": "block", "tag": "blk" },
                    { "address": "rcode://refused", "tag": "refused" }
                ]
            },
            "inbounds": [{ "type": "tun", "address": ["172.18.0.1/30"], "auto_route": true }]
        });
        assert_eq!(
            parse_tun_dns_spec(&virtual_only),
            ParseOutcome::MissingUpstreamDns
        );
    }

    #[test]
    fn rejects_host_only_prefix_with_no_next_address() {
        let host_only = json!({
            "dns": { "servers": [{ "type": "tls", "server": "8.8.8.8" }] },
            "inbounds": [{ "type": "tun", "address": ["172.18.0.1/32"], "auto_route": true }]
        });
        assert_eq!(parse_tun_dns_spec(&host_only), ParseOutcome::Disabled);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_loopback_via_getifaddrs() {
        assert!(runtime::has_interface_addr(&["127.0.0.1".parse().unwrap()]));
        assert!(!runtime::has_interface_addr(&["192.0.2.254"
            .parse()
            .unwrap()]));
    }

    #[test]
    fn repo_singbox_template_and_no_tun_override_behave_as_expected() {
        let tpl: Value = serde_json::from_str(include_str!(
            "../contrib/templates/sing-box/v1.12-tun_common_tpl.json"
        ))
        .unwrap();
        assert_eq!(
            parse_tun_dns_spec(&tpl),
            ParseOutcome::Enabled(TunDnsSpec {
                tun_addrs: vec!["172.18.0.1".parse().unwrap()],
                dns_servers: vec!["172.18.0.2".parse().unwrap()],
            })
        );

        let no_tun: Value = serde_json::from_str(include_str!(
            "../contrib/default_configs/sing-box/core_override_config_no_tun.json"
        ))
        .unwrap();
        assert_eq!(parse_tun_dns_spec(&no_tun), ParseOutcome::Disabled);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn run_passes_through_child_exit_code_without_tun() {
        let dir =
            std::env::temp_dir().join(format!("clashtui-singbox-dns-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let cfg_path = dir.join("config.json");
        std::fs::write(&cfg_path, r#"{"inbounds":[{"type":"mixed"}]}"#).unwrap();

        let code = runtime::run_loop(&cfg_path, "/bin/sh", &["-c".into(), "exit 7".into()]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(code, 7);
    }
}
