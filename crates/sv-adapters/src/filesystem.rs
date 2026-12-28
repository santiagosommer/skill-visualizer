use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use sv_domain::{Fail, Outcome};

pub const MAX_TEXT: u64 = 2 * 1024 * 1024;

pub const IGNORED: [&str; 9] = [
    ".git",
    "node_modules",
    ".next",
    "dist",
    "build",
    ".venv",
    "venv",
    ".cache",
    "coverage",
];

pub fn ignored(name: &str) -> bool {
    IGNORED.contains(&name)
}

pub fn errno_code(error: &io::Error) -> &'static str {
    match error.raw_os_error() {
        Some(libc::ENOENT) => "ENOENT",
        Some(libc::EEXIST) => "EEXIST",
        Some(libc::ENOTDIR) => "ENOTDIR",
        Some(libc::EISDIR) => "EISDIR",
        Some(libc::EACCES) => "EACCES",
        Some(libc::EPERM) => "EPERM",
        Some(libc::ENOTEMPTY) => "ENOTEMPTY",
        Some(libc::EXDEV) => "EXDEV",
        Some(libc::ELOOP) => "ELOOP",
        Some(libc::EINVAL) => "EINVAL",
        Some(libc::EBUSY) => "EBUSY",
        Some(libc::ENAMETOOLONG) => "ENAMETOOLONG",
        Some(libc::ESRCH) => "ESRCH",
        _ => match error.kind() {
            io::ErrorKind::NotFound => "ENOENT",
            io::ErrorKind::AlreadyExists => "EEXIST",
            io::ErrorKind::PermissionDenied => "EACCES",
            _ => "EIO",
        },
    }
}

pub fn io_fail(error: io::Error) -> Fail {
    let code = errno_code(&error);
    Fail::system(code, format!("{code}: {error}"))
}

pub trait IoOutcome<T> {
    fn fail(self) -> Outcome<T>;
}

impl<T> IoOutcome<T> for io::Result<T> {
    fn fail(self) -> Outcome<T> {
        self.map_err(io_fail)
    }
}

pub fn is_missing(error: &Fail) -> bool {
    error.status.is_none() && error.is_code("ENOENT")
}

pub fn digest(value: impl AsRef<[u8]>) -> String {
    let hash = Sha256::digest(value.as_ref());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn identifier(value: impl AsRef<[u8]>) -> String {
    digest(value)[..24].to_string()
}

pub fn inside(base: &str, target: &str) -> bool {
    target == base
        || (target.len() > base.len()
            && target.starts_with(base)
            && target.as_bytes()[base.len()] == b'/')
}

pub fn utf8(path: &Path) -> Outcome<String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| Fail::new("The path does not use a supported encoding.", 409))
}

pub fn exists(file: &str) -> Outcome<bool> {
    match fs::symlink_metadata(file) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_fail(error)),
    }
}

pub fn realpath(file: &str) -> Outcome<String> {
    utf8(&fs::canonicalize(file).fail()?)
}

pub fn json_read(file: &str, fallback: Option<Value>) -> Outcome<Option<Value>> {
    match fs::read(file) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            serde_json::from_str(&text).map(Some).map_err(|_| {
                Fail::new(
                    format!("Could not read the data file: {}.", basename(file)),
                    500,
                )
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(fallback),
        Err(_) => Err(Fail::new(
            format!("Could not read the data file: {}.", basename(file)),
            500,
        )),
    }
}

pub fn decode_text(buffer: &[u8]) -> Outcome<String> {
    if buffer.contains(&0) {
        return Err(Fail::new("This binary file cannot be edited as text.", 415));
    }
    let bytes = buffer.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(buffer);
    String::from_utf8(bytes.to_vec())
        .map_err(|_| Fail::new("The file does not contain valid UTF-8 text.", 415))
}

pub fn read_text(file: &str) -> Outcome<String> {
    let stat = fs::metadata(file).fail()?;
    if !stat.is_file() || stat.len() > MAX_TEXT {
        return Err(Fail::new(
            "The file is not editable text or exceeds 2 MB.",
            413,
        ));
    }
    decode_text(&fs::read(file).fail()?)
}

pub fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("random source");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub fn temporary_name(file: &str) -> String {
    join(&[
        &dirname(file),
        &format!(".skill-visualizer-{}.tmp", random_uuid()),
    ])
}

pub fn write_exclusive(file: &str, content: &[u8], mode: u32) -> Outcome<()> {
    let mut handle = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(file)
        .fail()?;
    handle.write_all(content).fail()?;
    Ok(())
}

pub fn atomic_write(file: &str, content: &[u8], mode: u32) -> Outcome<()> {
    fs::create_dir_all(dirname(file)).fail()?;
    let temporary = temporary_name(file);
    let mut handle = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .fail()?;
    let result = (|| {
        handle.write_all(content).fail()?;
        handle
            .set_permissions(fs::Permissions::from_mode(mode))
            .fail()?;
        fs::rename(&temporary, file).fail()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn now_iso() -> String {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    iso_from_millis(duration.as_millis() as i64)
}

pub fn iso_from_millis(millis: i64) -> String {
    let days = millis.div_euclid(86_400_000);
    let rest = millis.rem_euclid(86_400_000);
    let (hour, minute, second, milli) = (
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000,
    );
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

pub fn normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

pub fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".into()
    } else {
        normalize(&joined)
    }
}

pub fn resolve(base: &str, target: &str) -> String {
    if target.starts_with('/') {
        normalize(target)
    } else {
        normalize(&format!("{base}/{target}"))
    }
}

pub fn dirname(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return if path.starts_with('/') {
            "/".into()
        } else {
            ".".into()
        };
    }
    match trimmed.rfind('/') {
        Some(0) => "/".into(),
        Some(index) => trimmed[..index]
            .trim_end_matches('/')
            .to_string()
            .max_root(),
        None => ".".into(),
    }
}

trait MaxRoot {
    fn max_root(self) -> String;
}

impl MaxRoot for String {
    fn max_root(self) -> String {
        if self.is_empty() {
            "/".into()
        } else {
            self
        }
    }
}

pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or("").to_string()
}

pub fn extname(path: &str) -> String {
    let base = basename(path);
    match base.rfind('.') {
        Some(0) | None => String::new(),
        Some(index) => base[index..].to_string(),
    }
}

pub fn relative(from: &str, to: &str) -> String {
    let from = normalize(from);
    let to = normalize(to);
    if from == to {
        return String::new();
    }
    let a: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    let b: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<&str> = vec![".."; a.len() - common];
    parts.extend(&b[common..]);
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_path_semantics() {
        assert_eq!(join(&["/a/b", "../c"]), "/a/c");
        assert_eq!(join(&["/a/", "b/"]), "/a/b");
        assert_eq!(dirname("/a/b/c"), "/a/b");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(extname("/a/b.md"), ".md");
        assert_eq!(extname("/a/.hidden"), "");
        assert_eq!(relative("/a/b", "/a/c/d"), "../c/d");
        assert_eq!(relative("/a", "/a"), "");
        assert_eq!(resolve("/a/b", "../c"), "/a/c");
        assert!(inside("/a", "/a/b"));
        assert!(!inside("/a", "/ab"));
        assert_eq!(identifier("x").len(), 24);
        assert_eq!(iso_from_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            iso_from_millis(1_709_251_200_123),
            "2024-03-01T00:00:00.123Z"
        );
        assert_eq!(random_uuid().len(), 36);
    }
}
