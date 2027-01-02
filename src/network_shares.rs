//! Direct userspace SMB + NFS. No GIO mount or kernel mounts. Read-only but
//! for [`delete`], which the user must first allow in Settings.
use anyhow::{Context, Result};
use gio::prelude::*;
use glib::variant::ToVariant;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub uri: String,
    pub is_dir: bool,
    /// Best-effort PC/server name, empty when unknown.
    pub server: String,
}
#[derive(Clone, Debug)]
pub struct Metadata {
    pub size: u64,
    pub mtime: Option<i64>,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct ScanEntry {
    pub entry: Entry,
    pub metadata: Option<Metadata>,
}

pub(crate) struct ScanVisitor<'a> {
    pub parent: &'a str,
    pub visitor: &'a mut dyn FnMut(ScanEntry) -> bool,
    pub panicked: bool,
}

/// A callback must never unwind across the native ABI. False asks the native
/// iterator to stop; callers also use it for cancellation/backpressure.
pub(crate) extern "C" fn receive_scan_entry(
    context: *mut std::ffi::c_void,
    name: *const std::ffi::c_char,
    kind: u32,
    size: u64,
    mtime: i64,
    attributes: i32,
) -> i32 {
    if context.is_null() || name.is_null() {
        return -1;
    }
    let context = unsafe { &mut *(context as *mut ScanVisitor<'_>) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        if name == "." || name == ".." {
            return true;
        }
        let is_dir = kind == 7;
        if !is_dir && !(kind == 8 && crate::image_format::supported(std::path::Path::new(&name))) {
            return true;
        }
        let mut encoded = String::new();
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~()".contains(&byte) {
                encoded.push(byte as char);
            } else {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
        let uri = format!("{}/{}", context.parent.trim_end_matches('/'), encoded);
        (context.visitor)(ScanEntry {
            entry: Entry {
                name,
                uri,
                is_dir,
                server: String::new(),
            },
            metadata: (attributes != 0).then_some(Metadata {
                size,
                mtime: Some(mtime),
                is_dir,
            }),
        })
    }));
    match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(_) => {
            context.panicked = true;
            -1
        }
    }
}

/// Import-specific streaming enumeration. The picker keeps its sorted list API.
pub fn visit_scan(uri: &str, visitor: &mut dyn FnMut(ScanEntry) -> bool) -> Result<()> {
    let routed = resolved_uri(uri);
    let mut preserve_host = |mut record: ScanEntry| {
        if routed != uri {
            if let (Some((host, _)), Some((_, range))) =
                (uri_host(uri), uri_host(&record.entry.uri))
            {
                record.entry.uri = replace_host(&record.entry.uri, range, host.to_owned());
            }
        }
        visitor(record)
    };
    if uri.starts_with("nfs://") {
        crate::private_nfs::visit_scan(&routed, &mut preserve_host)
    } else if uri.starts_with("smb://") {
        crate::private_smb::visit_scan(&routed, &mut preserve_host)
    } else {
        anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
    }
}

#[cfg(test)]
mod scan_callback_tests {
    use super::*;
    #[test]
    fn a_refused_delete_is_told_in_plain_words() {
        let told = |error| delete_refused(error).unwrap_or("as it is");
        assert!(told("smbc_unlink: Permission denied (errno=13)").contains("does not let PIC"));
        assert!(
            told("nfs_unlink: NFS: REMOVE failed with NFS3ERR_ROFS(-30)").contains("read-only")
        );
        assert!(told("nfs_lstat64: NFS4ERR_NOENT").contains("no longer"));
        assert_eq!(
            told("smbc_unlink: Connection timed out (errno=110)"),
            "as it is"
        );
    }
    #[test]
    fn streaming_callback_preserves_attributes_and_honors_stop() {
        let mut records = Vec::new();
        let mut visitor = |record| {
            records.push(record);
            false
        };
        let mut context = ScanVisitor {
            parent: "nfs://nas/photos",
            visitor: &mut visitor,
            panicked: false,
        };
        let name = std::ffi::CString::new("A #1.jpg").unwrap();
        assert_eq!(
            receive_scan_entry(
                &mut context as *mut _ as *mut _,
                name.as_ptr(),
                8,
                1234,
                1700000000,
                1
            ),
            1
        );
        assert_eq!(records[0].entry.uri, "nfs://nas/photos/A%20%231.jpg");
        assert_eq!(records[0].metadata.as_ref().unwrap().size, 1234);
        assert_eq!(
            records[0].metadata.as_ref().unwrap().mtime,
            Some(1700000000)
        );
    }
    #[test]
    fn callback_panic_does_not_cross_native_boundary() {
        let mut visitor = |_| -> bool { panic!("callback failure") };
        let mut context = ScanVisitor {
            parent: "nfs://nas/photos",
            visitor: &mut visitor,
            panicked: false,
        };
        let name = std::ffi::CString::new("a.jpg").unwrap();
        assert_eq!(
            receive_scan_entry(&mut context as *mut _ as *mut _, name.as_ptr(), 8, 0, 0, 0),
            -1
        );
        assert!(context.panicked);
    }
}

pub fn private(uri: &str) -> bool {
    uri.starts_with("nfs://") || uri.starts_with("smb://")
}
/// Accept the kinds of address a user might type into the picker and turn them
/// into a canonical `smb://` or `nfs://` URI. Bare hostnames, IPs and UNC-style
/// `\\server\share` paths default to SMB; explicit `smb://`/`nfs://` pass
/// through unchanged. Returns `None` for emptiness or anything that is not a
/// network share address (local paths, http, etc.).
pub fn normalize_input(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "network:///" || trimmed.starts_with("smb://") || trimmed.starts_with("nfs://") {
        return Some(trimmed.to_owned());
    }
    let forward = trimmed.replace('\\', "/");
    let forward = forward.trim_end_matches('/');
    let forward = forward.strip_prefix("//").unwrap_or(&forward);
    if forward.contains("://") {
        return None;
    }
    let (host, path) = forward.split_once('/').unwrap_or((forward, ""));
    if host.is_empty() || host.contains('/') || host.contains('@') {
        return None;
    }
    let uri = if path.is_empty() {
        format!("smb://{host}/")
    } else {
        format!("smb://{host}/{path}")
    };
    Some(uri)
}
pub fn trace(area: &str, message: impl std::fmt::Display) {
    if std::env::var_os("PICASA_TRACE").is_some() {
        eprintln!(
            "PIC_NETWORK tid={:?} {area} {message}",
            std::thread::current().id()
        );
    }
}

/// Whether a share answered that the file or folder does not exist, unlike a
/// share that did not answer.
pub fn not_found(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}");
    ["ERR_NOENT", "No such file"]
        .iter()
        .any(|reason| text.contains(reason))
}

pub fn list(uri: &str) -> Result<Vec<Entry>> {
    let routed = resolved_uri(uri);
    let mut entries = if uri.starts_with("nfs://") {
        crate::private_nfs::list(&routed)?
    } else if uri.starts_with("smb://") {
        crate::private_smb::list(&routed)?
    } else {
        anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
    };
    // Use the numeric address only for the connection. Keep the discovered or
    // stored hostname in child URIs so library records remain stable.
    if routed != uri {
        let original_host = uri_host(uri).map(|(host, _)| host.to_owned());
        for entry in &mut entries {
            if let (Some(host), Some((_, range))) = (original_host.as_ref(), uri_host(&entry.uri)) {
                entry.uri = replace_host(&entry.uri, range, host.clone());
            }
        }
    }
    Ok(entries)
}
/// Say that a request to the share failed, as an I/O error: whoever reads the
/// file can tell it from a file that is damaged. A file over the size limit
/// stays as it is, since reading it again would not help.
fn request_failed(error: anyhow::Error) -> anyhow::Error {
    let text = format!("{error:#}");
    if text.contains("exceeds") {
        error
    } else {
        std::io::Error::other(text).into()
    }
}

pub fn read(uri: &str) -> Result<Vec<u8>> {
    let routed = resolved_uri(uri);
    if uri.starts_with("nfs://") {
        return crate::private_nfs::read(&routed).map_err(request_failed);
    }
    if uri.starts_with("smb://") {
        return crate::private_smb::read(&routed).map_err(request_failed);
    }
    anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
}
/// Bounded offset read for embedded remote RAW previews.
pub fn read_range(uri: &str, offset: u64, length: usize) -> Result<Vec<u8>> {
    let routed = resolved_uri(uri);
    if uri.starts_with("nfs://") {
        return crate::private_nfs::read_range(&routed, offset, length).map_err(request_failed);
    }
    if uri.starts_with("smb://") {
        return crate::private_smb::read_range(&routed, offset, length).map_err(request_failed);
    }
    anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
}
pub fn stat(uri: &str) -> Result<Metadata> {
    let routed = resolved_uri(uri);
    if uri.starts_with("nfs://") {
        return crate::private_nfs::stat(&routed).map_err(request_failed);
    }
    if uri.starts_with("smb://") {
        return crate::private_smb::stat(&routed).map_err(request_failed);
    }
    anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
}

/// Erase one photo from its share for good. Blocks on the network.
pub fn delete(uri: &str) -> Result<()> {
    let routed = resolved_uri(uri);
    anyhow::ensure!(
        crate::image_format::supported(std::path::Path::new(&crate::source::filename(uri))),
        "Not a photo"
    );
    let result = if uri.starts_with("nfs://") {
        crate::private_nfs::delete(&routed)
    } else if uri.starts_with("smb://") {
        crate::private_smb::delete(&routed)
    } else {
        anyhow::bail!("Not a direct SMB/NFS URI: {uri}")
    };
    result.map_err(|error| match delete_refused(&format!("{error:#}")) {
        Some(reason) => anyhow::anyhow!(reason),
        None => error,
    })
}

/// Plain words for the client errors a delete commonly ends in.
fn delete_refused(error: &str) -> Option<&'static str> {
    let has = |texts: &[&str]| texts.iter().any(|text| error.contains(text));
    if error.starts_with("NFS session failed") {
        return None;
    }
    if has(&["ERR_ROFS", "Read-only file system"]) {
        Some("the network drive is read-only")
    } else if has(&["ERR_ACCES", "ERR_PERM", "ermission denied", "not permitted"]) {
        Some("the network drive does not let PIC delete here (read-only, or no permission)")
    } else if has(&["ERR_NOENT", "No such file"]) {
        Some("the file is no longer on the network drive")
    } else {
        None
    }
}

static LOCAL_ADDRESSES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn uri_host(uri: &str) -> Option<(&str, std::ops::Range<usize>)> {
    let authority_start = uri.find("://")? + 3;
    let authority_end = uri[authority_start..]
        .find('/')
        .map_or(uri.len(), |n| authority_start + n);
    let authority = &uri[authority_start..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.starts_with('[') {
        return None;
    }
    let host = authority
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        .map_or(authority, |(host, _)| host);
    Some((host, authority_start..authority_start + host.len()))
}

pub(crate) fn resolved_uri(uri: &str) -> String {
    let Some((host, range)) = uri_host(uri) else {
        return uri.to_owned();
    };
    if !host.to_ascii_lowercase().ends_with(".local") {
        return uri.to_owned();
    }
    let cache = LOCAL_ADDRESSES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(address) = cache.lock().ok().and_then(|map| map.get(host).cloned()) {
        return replace_host(uri, range, address);
    }
    match resolve_local_host(host) {
        Ok(address) => {
            trace("MDNS", format!("resolved host={host} address={address}"));
            if let Ok(mut map) = cache.lock() {
                map.insert(host.to_owned(), address.clone());
            }
            replace_host(uri, range, address)
        }
        Err(error) => {
            trace("MDNS", format!("resolve_failed host={host} error={error}"));
            // Avoid a five-second D-Bus retry for every file on hosts without
            // Avahi. Native hostname resolution still gets its normal chance.
            if let Ok(mut map) = cache.lock() {
                map.insert(host.to_owned(), host.to_owned());
            }
            uri.to_owned()
        }
    }
}

fn replace_host(uri: &str, range: std::ops::Range<usize>, address: String) -> String {
    let mut routed = uri.to_owned();
    routed.replace_range(range, &address);
    routed
}

/// Flatpak runtimes do not necessarily include the host's nss-mdns module.
/// Resolve discovered `.local` names through the host Avahi daemon instead.
fn resolve_local_host(host: &str) -> Result<String> {
    let connection = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE)
        .context("Cannot connect to the system bus for mDNS resolution")?;
    let parameters = (-1i32, -1i32, host, 0i32, 0u32).to_variant();
    let reply = connection
        .call_sync(
            Some("org.freedesktop.Avahi"),
            "/",
            "org.freedesktop.Avahi.Server",
            "ResolveHostName",
            Some(&parameters),
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .context("Avahi could not resolve the network server")?;
    let (_, _, _, _, address, _) = reply
        .get::<(i32, i32, String, i32, String, u32)>()
        .context("Avahi returned an unexpected response")?;
    anyhow::ensure!(!address.is_empty(), "Avahi returned an empty address");
    Ok(address)
}
/// Uses GNOME's network:/// only to discover advertised services. Never opens
/// smb:// or nfs:// through GIO: the private libraries handle those paths.
pub fn discover() -> Result<Vec<Entry>> {
    let root = gio::File::for_uri("network:///");
    let iterator = root
        .enumerate_children(
            "standard::display-name,standard::target-uri,standard::type",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .context("Cannot discover local network services")?;
    let mut entries = Vec::new();
    while let Some(info) = iterator.next_file(gio::Cancellable::NONE)? {
        let uri = info
            .attribute_string("standard::target-uri")
            .map(|v| v.to_string())
            .unwrap_or_else(|| iterator.child(&info).uri().to_string());
        if private(&uri) {
            entries.push(Entry {
                name: info.display_name().to_string(),
                uri,
                is_dir: true,
                server: String::new(),
            });
        }
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    entries.dedup_by(|a, b| a.uri == b.uri);
    Ok(entries)
}

/// Automatic subnet scan: probe the local /24 for SMB/NFS servers, then list
/// each reachable SMB server's shares and each NFS-only server's exports.
/// Independent of the network:/// (mDNS/WSD) discovery so a server that is not
/// advertised still appears. Runs the same native transport as everything else.
pub fn scan_subnet() -> Result<Vec<Entry>> {
    let hosts = crate::private_smb::scan_hosts(None)?;
    trace("SCAN", format!("start hosts={}", hosts.len()));
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (host, server, kind) in hosts {
        let listed = if kind == 7 {
            let uri = format!("nfs://{host}/");
            crate::private_nfs::list(&uri)
        } else {
            let uri = format!("smb://{host}/");
            crate::private_smb::list(&uri)
        };
        match listed {
            Ok(children) => {
                for mut entry in children {
                    if entry.server.is_empty() {
                        entry.server = server.clone();
                    }
                    trace(
                        "SCAN",
                        format!(
                            "host={host} server={server} share={} uri={}",
                            entry.name, entry.uri
                        ),
                    );
                    if seen.insert(entry.uri.clone()) {
                        entries.push(entry);
                    }
                }
            }
            Err(error) => trace("SCAN", format!("host={host} list_failed {error}")),
        }
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_that_is_too_large_is_no_failed_request() {
        for (text, io) in [
            ("NFS scan cancelled", true),
            ("nfs_read: Connection reset", true),
            ("NFS image exceeds 128 MiB safety limit", false),
            ("File exceeds maximum thumbnail input size", false),
        ] {
            let error = request_failed(anyhow::anyhow!(text));
            assert_eq!(error.is::<std::io::Error>(), io, "{text}");
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    #[ignore = "live network scan"]
    fn live_scan_subnet_finds_shares() {
        let entries = scan_subnet().expect("subnet scan should run");
        assert!(
            !entries.is_empty(),
            "expected at least one share on the local subnet"
        );
        assert!(entries
            .iter()
            .any(|entry| entry.uri.starts_with("smb://") || entry.uri.starts_with("nfs://")));
    }

    #[test]
    fn finds_uri_hostname_without_consuming_port_or_path() {
        let (host, range) = uri_host("smb://DietPi.local:445/Photos").unwrap();
        assert_eq!(host, "DietPi.local");
        assert_eq!(
            replace_host("smb://DietPi.local:445/Photos", range, "10.0.0.1".into()),
            "smb://10.0.0.1:445/Photos"
        );
    }

    #[test]
    fn ignores_non_network_and_credentialed_uris() {
        assert!(uri_host("/media/photos").is_none());
        assert!(uri_host("smb://user@server.local/photos").is_none());
    }

    #[test]
    fn restores_hostname_when_nfs_listing_changes_the_path() {
        let original = "nfs://DietPi.local:2049/mnt";
        let routed = "nfs://10.0.0.1:2049/4TBP";
        let host = uri_host(original).unwrap().0.to_owned();
        let (_, range) = uri_host(routed).unwrap();
        assert_eq!(
            replace_host(routed, range, host),
            "nfs://DietPi.local:2049/4TBP"
        );
    }

    #[test]
    fn nfs_uris_use_the_private_direct_transport() {
        assert!(private("nfs://10.0.0.1/mnt/4TBP"));
        assert_eq!(
            normalize_input("nfs://10.0.0.1/mnt/4TBP"),
            Some("nfs://10.0.0.1/mnt/4TBP".into())
        );
    }

    #[test]
    fn normalizes_typed_addresses_to_canonical_smb_uris() {
        assert_eq!(
            normalize_input("Ella.local"),
            Some("smb://Ella.local/".into())
        );
        assert_eq!(
            normalize_input("Ella.local/Documents/2025"),
            Some("smb://Ella.local/Documents/2025".into())
        );
        assert_eq!(
            normalize_input(r"\\Ella.local\Documents\2025"),
            Some("smb://Ella.local/Documents/2025".into())
        );
        assert_eq!(
            normalize_input("10.0.0.119"),
            Some("smb://10.0.0.119/".into())
        );
        assert_eq!(
            normalize_input("smb://DietPi.local:445/Photos"),
            Some("smb://DietPi.local:445/Photos".into())
        );
        assert_eq!(
            normalize_input("nfs://10.0.0.2/export"),
            Some("nfs://10.0.0.2/export".into())
        );
        assert_eq!(normalize_input(""), None);
        assert_eq!(normalize_input("/home/peet/photos"), None);
        assert_eq!(normalize_input("https://example.com/share"), None);
    }
}
