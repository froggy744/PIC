//! Direct SMB access using Samba libsmbclient; does not mount GVfs.
use crate::network_shares::Entry;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};

unsafe extern "C" {
    fn pic_smb_scan(
        uri: *const c_char,
        cb: extern "C" fn(*mut c_void, *const c_char, c_uint, u64, i64, c_int) -> c_int,
        ctx: *mut c_void,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_smb_scan_close();
    fn pic_smb_delete(uri: *const c_char, error: *mut c_char, cap: usize) -> c_int;
    fn pic_smb_list(
        uri: *const c_char,
        cb: extern "C" fn(*mut c_void, *const c_char, c_uint) -> c_int,
        ctx: *mut c_void,
        error: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn pic_smb_read(
        uri: *const c_char,
        out: *mut *mut u8,
        length: *mut usize,
        max_bytes: usize,
        error: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn pic_smb_read_range(
        uri: *const c_char,
        offset: u64,
        requested: usize,
        out: *mut *mut u8,
        length: *mut usize,
        error: *mut c_char,
        capacity: usize,
    ) -> c_int;
    fn pic_smb_stat(
        uri: *const c_char,
        size: *mut u64,
        mtime: *mut i64,
        is_dir: *mut c_int,
        error: *mut c_char,
        cap: usize,
    ) -> c_int;
    fn pic_smb_free(bytes: *mut c_void);
    fn pic_smb_open(uri: *const c_char, size: *mut u64, error: *mut c_char, cap: usize) -> c_int;
    fn pic_smb_read_at(
        fd: c_int,
        offset: u64,
        bytes: *mut u8,
        requested: usize,
        error: *mut c_char,
        cap: usize,
    ) -> i64;
    fn pic_smb_close(fd: c_int);
    fn pic_smb_scan_hosts(
        prefix: *const c_char,
        cb: extern "C" fn(*mut c_void, *const c_char, c_uint, *const c_char) -> c_int,
        ctx: *mut c_void,
        error: *mut c_char,
        capacity: usize,
    ) -> c_int;
}
pub fn close_scan_session() {
    unsafe {
        pic_smb_scan_close();
    }
}
pub fn visit_scan(
    uri: &str,
    visitor: &mut dyn FnMut(crate::network_shares::ScanEntry) -> bool,
) -> anyhow::Result<()> {
    let mut context = crate::network_shares::ScanVisitor {
        parent: uri,
        visitor,
        panicked: false,
    };
    let uri = CString::new(uri)?;
    let mut error = [0 as c_char; 512];
    let result = unsafe {
        pic_smb_scan(
            uri.as_ptr(),
            crate::network_shares::receive_scan_entry,
            &mut context as *mut _ as *mut c_void,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    anyhow::ensure!(!context.panicked, "network scan callback panicked");
    anyhow::ensure!(result >= 0, "{}", c_error(&error));
    Ok(())
}
fn c_error(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}
fn encoded_segment(name: &str) -> String {
    let mut result = String::new();
    for &byte in name.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~()".contains(&byte) {
            result.push(byte as char);
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}
extern "C" fn receive_entry(context: *mut c_void, name: *const c_char, kind: c_uint) -> c_int {
    if context.is_null() || name.is_null() {
        return -1;
    }
    let (parent, entries) = unsafe { &mut *(context as *mut (String, Vec<Entry>)) };
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    // Samba: 3=share, 7=directory, 8=file; 9=symlink.
    let is_dir = matches!(kind, 3 | 7);
    if !(is_dir || kind == 8 && crate::image_format::supported(std::path::Path::new(&name))) {
        return 0;
    }
    let uri = format!(
        "{}/{}",
        parent.trim_end_matches('/'),
        encoded_segment(&name)
    );
    entries.push(Entry {
        name,
        uri,
        is_dir,
        server: String::new(),
    });
    0
}
pub fn list(uri: &str) -> anyhow::Result<Vec<Entry>> {
    let uri = CString::new(uri)?;
    let mut context = (uri.to_string_lossy().into_owned(), Vec::<Entry>::new());
    let mut error = [0 as c_char; 512];
    crate::network_shares::trace("PRIVATE_SMB", format!("list_start uri={}", context.0));
    let count = unsafe {
        pic_smb_list(
            uri.as_ptr(),
            receive_entry,
            &mut context as *mut _ as *mut c_void,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if count < 0 {
        anyhow::bail!("{}", c_error(&error));
    }
    context.1.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    crate::network_shares::trace(
        "PRIVATE_SMB",
        format!("list_done count={count} displayed={}", context.1.len()),
    );
    Ok(context.1)
}
pub fn read(uri: &str) -> anyhow::Result<Vec<u8>> {
    const LIMIT: usize = 128 * 1024 * 1024;
    let uri = CString::new(uri)?;
    let mut data: *mut u8 = std::ptr::null_mut();
    let mut length = 0usize;
    let mut error = [0 as c_char; 512];
    let result = unsafe {
        pic_smb_read(
            uri.as_ptr(),
            &mut data,
            &mut length,
            LIMIT,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if result < 0 {
        anyhow::bail!("{}", c_error(&error));
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, length).to_vec() };
    unsafe { pic_smb_free(data as *mut c_void) };
    Ok(bytes)
}
pub fn read_range(uri: &str, offset: u64, requested: usize) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        requested <= 100 * 1024 * 1024,
        "SMB range exceeds preview safety limit"
    );
    let uri = CString::new(uri)?;
    let mut data = std::ptr::null_mut();
    let mut length = 0usize;
    let mut error = [0 as c_char; 512];
    if unsafe {
        pic_smb_read_range(
            uri.as_ptr(),
            offset,
            requested,
            &mut data,
            &mut length,
            error.as_mut_ptr(),
            error.len(),
        )
    } < 0
    {
        anyhow::bail!("{}", c_error(&error));
    }
    let bytes = if length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data, length).to_vec() }
    };
    unsafe { pic_smb_free(data as *mut c_void) };
    crate::network_shares::trace(
        "PRIVATE_SMB",
        format!(
            "range offset={offset} requested={requested} received={}",
            bytes.len()
        ),
    );
    Ok(bytes)
}
/// A file kept open for many reads: see `clip::reader`.
pub struct OpenFile {
    fd: c_int,
    size: u64,
}

impl OpenFile {
    pub fn open(uri: &str) -> anyhow::Result<Self> {
        let uri = CString::new(uri)?;
        let mut error = [0 as c_char; 512];
        let mut size = 0;
        let fd = unsafe { pic_smb_open(uri.as_ptr(), &mut size, error.as_mut_ptr(), error.len()) };
        anyhow::ensure!(fd >= 0, "{}", c_error(&error));
        Ok(Self { fd, size })
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn read_at(&self, offset: u64, length: usize) -> anyhow::Result<Vec<u8>> {
        let mut bytes = vec![0; length];
        let mut error = [0 as c_char; 512];
        let read = unsafe {
            pic_smb_read_at(
                self.fd,
                offset,
                bytes.as_mut_ptr(),
                length,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        anyhow::ensure!(read >= 0, "{}", c_error(&error));
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        unsafe { pic_smb_close(self.fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_segment() {
        assert_eq!(encoded_segment("Home Movies"), "Home%20Movies");
        assert_eq!(encoded_segment("a#b"), "a%23b");
    }
}

/// Erase one regular file.
pub fn delete(uri: &str) -> anyhow::Result<()> {
    let uri = CString::new(uri)?;
    let mut error = [0 as c_char; 512];
    let status = unsafe { pic_smb_delete(uri.as_ptr(), error.as_mut_ptr(), error.len()) };
    anyhow::ensure!(status == 0, "{}", c_error(&error));
    Ok(())
}

pub fn stat(uri: &str) -> anyhow::Result<crate::network_shares::Metadata> {
    let uri = CString::new(uri)?;
    let mut size = 0u64;
    let mut mtime = 0i64;
    let mut dir = 0i32;
    let mut buffer = [0 as c_char; 512];
    let status = unsafe {
        pic_smb_stat(
            uri.as_ptr(),
            &mut size,
            &mut mtime,
            &mut dir,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    if status < 0 {
        anyhow::bail!("{}", c_error(&buffer))
    }
    Ok(crate::network_shares::Metadata {
        size,
        mtime: Some(mtime),
        is_dir: dir != 0,
    })
}
extern "C" fn receive_scan_host(
    context: *mut c_void,
    name: *const c_char,
    kind: c_uint,
    hostname: *const c_char,
) -> c_int {
    if context.is_null() || name.is_null() || hostname.is_null() {
        return -1;
    }
    let results = unsafe { &mut *(context as *mut Vec<(String, String, u32)>) };
    let name = unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned();
    let hostname = unsafe { CStr::from_ptr(hostname) }
        .to_string_lossy()
        .into_owned();
    crate::network_shares::trace(
        "PRIVATE_SMB",
        format!("scan_host ip={name} hostname={hostname} kind={kind}"),
    );
    results.push((name, hostname, kind));
    0
}
/// Discover SMB/NFS servers on `prefix` (e.g. "10.0.0") or, when `None`, the
/// local subnet. Returns `(ip, pc_name, kind)` triples where kind 3 means SMB
/// reachable and 7 means NFS only. Pure port probe, no authentication.
pub fn scan_hosts(prefix: Option<&str>) -> anyhow::Result<Vec<(String, String, u32)>> {
    let c_prefix = prefix.and_then(|p| CString::new(p).ok());
    let mut results: Vec<(String, String, u32)> = Vec::new();
    let mut error = [0 as c_char; 512];
    let prefix_ptr = c_prefix.as_deref().map_or(std::ptr::null(), |p| p.as_ptr());
    let count = unsafe {
        pic_smb_scan_hosts(
            prefix_ptr,
            receive_scan_host,
            &mut results as *mut _ as *mut c_void,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if count < 0 {
        anyhow::bail!("{}", c_error(&error));
    }
    Ok(results)
}

#[cfg(test)]
mod scan_prefix_tests {
    #[test]
    fn invalid_subnet_prefix_is_rejected() {
        let error = super::scan_hosts(Some("not.an.ip")).unwrap_err();
        assert!(error.to_string().contains("Invalid subnet prefix"));
    }

    #[test]
    fn overlong_subnet_prefix_is_rejected() {
        let error = super::scan_hosts(Some("123456789012345678901234567890")).unwrap_err();
        assert!(error.to_string().contains("Invalid subnet prefix"));
    }
}
