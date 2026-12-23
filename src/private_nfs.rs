//! Direct userspace NFS through libnfs, no kernel or GVfs mount.
use crate::network_shares::Entry;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

type Callback = extern "C" fn(*mut c_void, *const c_char, c_uint) -> c_int;
unsafe extern "C" {
    fn pic_nfs_set_scan_cancel(
        callback: Option<extern "C" fn(*mut c_void) -> c_int>,
        context: *mut c_void,
    );
    fn pic_nfs_scan(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        cb: extern "C" fn(*mut c_void, *const c_char, c_uint, u64, i64, c_int) -> c_int,
        ctx: *mut c_void,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_scan_close();
    fn pic_nfs_delete(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_exports(
        host: *const c_char,
        cb: Callback,
        ctx: *mut c_void,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_list(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        cb: Callback,
        ctx: *mut c_void,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_read(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        out: *mut *mut u8,
        length: *mut usize,
        max_bytes: usize,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_read_range(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        offset: u64,
        requested: usize,
        out: *mut *mut u8,
        length: *mut usize,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_nfs_stat(
        host: *const c_char,
        export_path: *const c_char,
        relative: *const c_char,
        size: *mut u64,
        mtime: *mut i64,
        is_dir: *mut c_int,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_smb_free(data: *mut c_void);
}

/// The borrowed control stays alive on this thread until its scope is dropped.
/// The Rc marker prevents transferring this thread-local registration.
pub struct ScanReadCancellation<'a> {
    _control: &'a crate::scanner::ScanControl,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
extern "C" fn scan_read_cancelled(context: *mut c_void) -> c_int {
    unsafe { (&*(context as *const crate::scanner::ScanControl)).is_cancelled() as c_int }
}
pub fn cancel_scan_reads(control: &crate::scanner::ScanControl) -> ScanReadCancellation<'_> {
    unsafe {
        pic_nfs_set_scan_cancel(
            Some(scan_read_cancelled),
            control as *const _ as *mut c_void,
        );
    }
    ScanReadCancellation {
        _control: control,
        _thread: std::marker::PhantomData,
    }
}
impl Drop for ScanReadCancellation<'_> {
    fn drop(&mut self) {
        unsafe {
            pic_nfs_set_scan_cancel(None, std::ptr::null_mut());
        }
    }
}
pub fn close_scan_session() {
    unsafe {
        pic_nfs_scan_close();
    }
}

pub fn visit_scan(
    uri: &str,
    visitor: &mut dyn FnMut(crate::network_shares::ScanEntry) -> bool,
) -> anyhow::Result<()> {
    let (host, path) = parsed(uri)?;
    if path == "/" || path == "/mnt" || path == "/exports" {
        for entry in list(uri)? {
            if !visitor(crate::network_shares::ScanEntry {
                entry,
                metadata: None,
            }) {
                break;
            }
        }
        return Ok(());
    }
    let (export, relative) = resolve(&host, &path)?;
    let (host, export, relative) = (
        CString::new(host)?,
        CString::new(export)?,
        CString::new(relative)?,
    );
    let mut context = crate::network_shares::ScanVisitor {
        parent: uri,
        visitor,
        panicked: false,
    };
    let mut error = [0 as c_char; 512];
    let result = unsafe {
        pic_nfs_scan(
            host.as_ptr(),
            export.as_ptr(),
            relative.as_ptr(),
            crate::network_shares::receive_scan_entry,
            &mut context as *mut _ as *mut c_void,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    anyhow::ensure!(!context.panicked, "network scan callback panicked");
    anyhow::ensure!(result >= 0, "{}", err(&error));
    Ok(())
}
fn err(buffer: &[c_char]) -> String {
    let message = unsafe { CStr::from_ptr(buffer.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    match session_failure_hint(&message) {
        Some(hint) => format!("{message}; {hint}"),
        None => message,
    }
}

/// What to tell the user when `open_session` (native/private_nfs.c) fails,
/// chosen from the per-version libnfs statuses it reports. Measured against
/// a Linux NAS (nfs-kernel-server, 2026-11-28):
/// - an export without `insecure` refuses the unprivileged source port:
///   v3 `status=-13`, v4 `status=-1`;
/// - a missing export path: v3 `status=-13`, v4 `status=-2`;
/// - nfsd accepting the connection and then closing it at once, whatever the
///   export options (cleared by restarting the NFS service): every attempt
///   reports "Remote side closed connection".
fn session_failure_hint(message: &str) -> Option<&'static str> {
    if !message.starts_with("NFS session failed") {
        return None;
    }
    let has = |status: &str| message.contains(&format!("status={status} "));
    if message.contains("Remote side closed connection") {
        return Some(
            "the NAS accepted the connection and then closed it; if the export already has the \
             'insecure' option, restart the NFS service on the NAS \
             (for example 'sudo systemctl restart nfs-server')",
        );
    }
    if (has("-1") || has("-13")) && !has("-2") {
        return Some(
            "the NAS refused this client; if it requires reserved client source ports, add the \
             server-side 'insecure' export option for this read-only export",
        );
    }
    None
}
fn encode(segment: &str) -> String {
    let mut out = String::new();
    for &b in segment.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~()".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
fn decode(segment: &str) -> anyhow::Result<String> {
    let b = segment.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < b.len() {
        if b[pos] == b'%' {
            anyhow::ensure!(pos + 2 < b.len(), "Invalid NFS URL percent escape");
            let hex = |c: u8| -> anyhow::Result<u8> {
                match c {
                    b'0'..=b'9' => Ok(c - b'0'),
                    b'a'..=b'f' => Ok(c - b'a' + 10),
                    b'A'..=b'F' => Ok(c - b'A' + 10),
                    _ => anyhow::bail!("Invalid URL escape"),
                }
            };
            let n = hex(b[pos + 1])? * 16 + hex(b[pos + 2])?;
            anyhow::ensure!(n != b'/' && n != 0, "Invalid escaped NFS path separator");
            out.push(n);
            pos += 3;
        } else {
            out.push(b[pos]);
            pos += 1;
        }
    }
    Ok(String::from_utf8(out)?)
}
fn parsed(uri: &str) -> anyhow::Result<(String, String)> {
    let rest = uri
        .strip_prefix("nfs://")
        .ok_or_else(|| anyhow::anyhow!("Not NFS URL"))?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    anyhow::ensure!(!authority.is_empty(), "Missing NFS server address");
    // URI comes from GNOME Zeroconf; libnfs takes hostname separately, port from standard NFS settings.
    let host = authority
        .rsplit_once(':')
        .map(|(h, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                h
            } else {
                authority
            }
        })
        .unwrap_or(authority);
    anyhow::ensure!(
        !host.is_empty() && !host.contains('@') && !host.contains('['),
        "Unsupported NFS host"
    );
    let segments = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode)
        .collect::<anyhow::Result<Vec<_>>>()?;
    anyhow::ensure!(
        segments.iter().all(|s| s != "." && s != ".."),
        "Unsafe NFS path"
    );
    Ok((host.to_owned(), format!("/{}", segments.join("/"))))
}
extern "C" fn names(context: *mut c_void, name: *const c_char, kind: c_uint) -> c_int {
    if context.is_null() || name.is_null() {
        return -1;
    }
    let results = unsafe { &mut *(context as *mut Vec<(String, u32)>) };
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    results.push((name, kind));
    0
}
static EXPORTS: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
fn exports(host: &str) -> anyhow::Result<Vec<String>> {
    let cache = EXPORTS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(previous) = cache.lock().unwrap().get(host).cloned() {
        crate::network_shares::trace(
            "PRIVATE_NFS",
            format!("export_cache_hit host={host} count={}", previous.len()),
        );
        return Ok(previous);
    }
    let started = std::time::Instant::now();
    crate::network_shares::trace("PRIVATE_NFS", format!("export_discovery_start host={host}"));
    let mut results: Vec<(String, u32)> = Vec::new();
    let mut buffer = [0 as c_char; 512];
    let chost = CString::new(host)?;
    let returned = unsafe {
        pic_nfs_exports(
            chost.as_ptr(),
            names,
            &mut results as *mut _ as *mut c_void,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    if returned < 0 {
        anyhow::bail!("{}", err(&buffer))
    }
    let mut paths = results
        .into_iter()
        .map(|(path, _)| path.trim_end_matches('/').to_owned())
        .collect::<Vec<_>>();
    paths.sort();
    paths.dedup();
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!(
            "export_discovery_done host={host} count={} elapsed_ms={} paths={paths:?}",
            paths.len(),
            started.elapsed().as_millis()
        ),
    );
    cache.lock().unwrap().insert(host.to_owned(), paths.clone());
    Ok(paths)
}
fn resolve(host: &str, path: &str) -> anyhow::Result<(String, String)> {
    let all = exports(host)?;
    let chosen = all
        .into_iter()
        .filter(|export| {
            path == export
                || path
                    .strip_prefix(export.as_str())
                    .is_some_and(|tail| tail.starts_with('/'))
        })
        .max_by_key(|export| export.len());
    let export = chosen
        .ok_or_else(|| anyhow::anyhow!("NFS path {path} is not an exported directory on {host}"))?;
    let relative = path.strip_prefix(&export).unwrap_or("");
    Ok((
        export,
        if relative.is_empty() {
            "/".into()
        } else {
            relative.into()
        },
    ))
}
fn children(uri: &str, results: Vec<(String, u32)>) -> Vec<Entry> {
    let mut entries = results
        .into_iter()
        .filter_map(|(name, kind)| {
            let is_dir = kind == 7;
            if !is_dir
                && !(kind == 8 && crate::image_format::supported(std::path::Path::new(&name)))
            {
                return None;
            }
            let uri = format!("{}/{}", uri.trim_end_matches('/'), encode(&name));
            Some(Entry {
                name,
                uri,
                is_dir,
                server: String::new(),
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}
pub fn list(uri: &str) -> anyhow::Result<Vec<Entry>> {
    let (host, path) = parsed(uri)?;
    let all = exports(&host)?;
    // Zeroconf advertises /mnt as a service root even though /mnt is NOT itself an export.
    if path == "/" || path == "/mnt" || path == "/exports" {
        let result = all
            .into_iter()
            .map(|path| Entry {
                name: path.rsplit('/').next().unwrap_or(&path).to_owned(),
                uri: format!("nfs://{host}{path}"),
                is_dir: true,
                server: String::new(),
            })
            .collect::<Vec<_>>();
        crate::network_shares::trace(
            "PRIVATE_NFS",
            format!(
                "exports_display host={host} advertised_path={path} count={}",
                result.len()
            ),
        );
        return Ok(result);
    }
    let (export, relative) = resolve(&host, &path)?;
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!("list_start host={host} export={export} relative={relative}"),
    );
    let mut results: Vec<(String, u32)> = Vec::new();
    let mut error = [0 as c_char; 512];
    let h = CString::new(host)?;
    let e = CString::new(export)?;
    let r = CString::new(relative)?;
    let count = unsafe {
        pic_nfs_list(
            h.as_ptr(),
            e.as_ptr(),
            r.as_ptr(),
            names,
            &mut results as *mut _ as *mut c_void,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if count < 0 {
        anyhow::bail!("{}", err(&error))
    }
    let entries = children(uri, results);
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!("list_done raw={count} displayed={}", entries.len()),
    );
    Ok(entries)
}
pub fn read(uri: &str) -> anyhow::Result<Vec<u8>> {
    const LIMIT: usize = 128 * 1024 * 1024;
    let (host, path) = parsed(uri)?;
    let (export, relative) = resolve(&host, &path)?;
    let (h, e, r) = (
        CString::new(host)?,
        CString::new(export)?,
        CString::new(relative)?,
    );
    let mut buffer = [0 as c_char; 512];
    let mut bytes: *mut u8 = std::ptr::null_mut();
    let mut len = 0usize;
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!("read_start uri={uri} max_bytes={LIMIT}"),
    );
    let start = std::time::Instant::now();
    let status = unsafe {
        pic_nfs_read(
            h.as_ptr(),
            e.as_ptr(),
            r.as_ptr(),
            &mut bytes,
            &mut len,
            LIMIT,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    if status < 0 {
        let detail = err(&buffer);
        crate::network_shares::trace(
            "PRIVATE_NFS",
            format!(
                "read_failed uri={uri} elapsed_ms={} error={detail}",
                start.elapsed().as_millis()
            ),
        );
        anyhow::bail!("{detail}")
    }
    let result = if len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytes, len).to_vec() }
    };
    unsafe { pic_smb_free(bytes as *mut c_void) };
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!(
            "read_done bytes={} elapsed_ms={} uri={uri}",
            result.len(),
            start.elapsed().as_millis()
        ),
    );
    Ok(result)
}
pub fn read_range(uri: &str, offset: u64, requested: usize) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        requested <= 100 * 1024 * 1024,
        "NFS range exceeds preview safety limit"
    );
    let (host, path) = parsed(uri)?;
    let (export, relative) = resolve(&host, &path)?;
    let (h, e, r) = (
        CString::new(host)?,
        CString::new(export)?,
        CString::new(relative)?,
    );
    let mut error = [0 as c_char; 512];
    let mut bytes = std::ptr::null_mut();
    let mut len = 0usize;
    if unsafe {
        pic_nfs_read_range(
            h.as_ptr(),
            e.as_ptr(),
            r.as_ptr(),
            offset,
            requested,
            &mut bytes,
            &mut len,
            error.as_mut_ptr(),
            error.len(),
        )
    } < 0
    {
        anyhow::bail!("{}", err(&error));
    }
    let result = if len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytes, len).to_vec() }
    };
    unsafe { pic_smb_free(bytes as *mut c_void) };
    crate::network_shares::trace(
        "PRIVATE_NFS",
        format!(
            "range offset={offset} requested={requested} received={}",
            result.len()
        ),
    );
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uri_encoding() {
        assert_eq!(
            parsed("nfs://DietPi.local:2049/mnt/4TBP/Some%20Photos").unwrap(),
            ("DietPi.local".into(), "/mnt/4TBP/Some Photos".into())
        );
    }
    #[test]
    fn reject_parent() {
        assert!(parsed("nfs://dietpi.local/mnt/4TBP/../etc").is_err());
    }
    #[test]
    fn session_failure_hint_matches_the_cause() {
        let session = "NFS session failed host=10.0.0.1 export=/mnt/x; ";
        let refused = "the NAS refused this client";
        let closed = "the NAS accepted the connection and then closed it";
        let cases: [(&str, Option<&str>); 6] = [
            // Export without `insecure`: unprivileged source port refused.
            (
                "v3 status=-13 (Permission denied); v4 status=-1 (Operation not permitted)",
                Some(refused),
            ),
            // NAS with NFSv4 disabled, same refusal.
            (
                "v3 status=-13 (Permission denied); v4 status=-5 (Input/output error): Socket failed with POLLHUP",
                Some(refused),
            ),
            // Missing export path: not a port problem.
            (
                "v3 status=-13 (Permission denied); v4 status=-2 (No such file or directory)",
                None,
            ),
            // nfsd closes every new connection (2026-11-28; fixed by a restart).
            (
                "v3 status=-5 (Input/output error): Remote side closed connection for socket fd 13; \
                 v4 status=-5 (Input/output error): Remote side closed connection for socket fd 13",
                Some(closed),
            ),
            // NAS unreachable.
            (
                "v3 status=-5 (Input/output error): Socket failed with POLLHUP; \
                 v4 status=-5 (Input/output error): Socket failed with POLLHUP",
                None,
            ),
            // Status -10 and -130 must not read as -1 or -13.
            ("v3 status=-10 (No child processes); v4 status=-130 (x)", None),
        ];
        for (attempts, expected) in cases {
            let hint = session_failure_hint(&format!("{session}{attempts}"));
            match expected {
                Some(start) => assert!(
                    hint.is_some_and(|hint| hint.starts_with(start)),
                    "{attempts}: {hint:?}"
                ),
                None => assert_eq!(hint, None, "{attempts}"),
            }
        }
        // Errors after the session opened never get a session hint.
        assert_eq!(
            session_failure_hint("nfs_opendir: Remote side closed connection"),
            None
        );
    }
}

/// Erase one regular file.
pub fn delete(uri: &str) -> anyhow::Result<()> {
    let (host, path) = parsed(uri)?;
    let (export, relative) = resolve(&host, &path)?;
    let (host, export, relative) = (
        CString::new(host)?,
        CString::new(export)?,
        CString::new(relative)?,
    );
    let mut error = [0 as c_char; 512];
    let status = unsafe {
        pic_nfs_delete(
            host.as_ptr(),
            export.as_ptr(),
            relative.as_ptr(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    anyhow::ensure!(status == 0, "{}", err(&error));
    Ok(())
}

pub fn stat(uri: &str) -> anyhow::Result<crate::network_shares::Metadata> {
    let (host, path) = parsed(uri)?;
    // The discovery pseudo-root is a virtual directory, not a mountable export.
    if path == "/" || path == "/mnt" || path == "/exports" {
        return Ok(crate::network_shares::Metadata {
            size: 0,
            mtime: None,
            is_dir: true,
        });
    }
    let (export, relative) = resolve(&host, &path)?;
    let (h, e, r) = (
        CString::new(host)?,
        CString::new(export)?,
        CString::new(relative)?,
    );
    let mut size = 0u64;
    let mut mtime = 0i64;
    let mut dir = 0i32;
    let mut buffer = [0 as c_char; 512];
    let status = unsafe {
        pic_nfs_stat(
            h.as_ptr(),
            e.as_ptr(),
            r.as_ptr(),
            &mut size,
            &mut mtime,
            &mut dir,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    if status < 0 {
        anyhow::bail!("{}", err(&buffer));
    }
    Ok(crate::network_shares::Metadata {
        size,
        mtime: Some(mtime),
        is_dir: dir != 0,
    })
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[test]
    fn canceled_scan_read_exits_before_connecting_to_a_server() {
        let parent = crate::scanner::ScanControl::default();
        let worker = parent.child();
        let _scope = cancel_scan_reads(&worker);
        parent.cancel();
        let host = CString::new("invalid.example").unwrap();
        let export = CString::new("/").unwrap();
        let relative = CString::new("/a.jpg").unwrap();
        let mut bytes = std::ptr::null_mut();
        let mut length = 0;
        let mut error = [0 as c_char; 512];
        let started = std::time::Instant::now();
        let status = unsafe {
            pic_nfs_read(
                host.as_ptr(),
                export.as_ptr(),
                relative.as_ptr(),
                &mut bytes,
                &mut length,
                1024,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        assert!(status < 0);
        assert!(err(&error).contains("cancelled"));
        assert!(bytes.is_null());
        assert_eq!(length, 0);
        assert!(started.elapsed() < std::time::Duration::from_millis(200));
    }
}
