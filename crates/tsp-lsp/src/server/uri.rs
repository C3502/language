use std::path::{Component, Path, PathBuf};

const VIRTUAL_PATH_ROOT: &str = "/__tsp_virtual__";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PathUriStyle {
    Posix,
    Windows,
}

impl PathUriStyle {
    pub(super) fn native() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Posix
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileUriPath {
    Local(String),
    WindowsDrive {
        drive: char,
        path: String,
    },
    Unc {
        server: String,
        share: String,
        path: String,
    },
}

impl FileUriPath {
    fn to_path_string(&self, style: PathUriStyle) -> String {
        match (self, style) {
            (Self::Local(path), PathUriStyle::Posix) => path.clone(),
            (Self::Local(path), PathUriStyle::Windows) => path.replace('/', "\\"),
            (Self::WindowsDrive { drive, path }, PathUriStyle::Posix) => {
                format!("{drive}:{path}")
            }
            (Self::WindowsDrive { drive, path }, PathUriStyle::Windows) => {
                let path = if path.is_empty() {
                    "\\".to_owned()
                } else {
                    path.replace('/', "\\")
                };
                format!("{drive}:{path}")
            }
            (
                Self::Unc {
                    server,
                    share,
                    path,
                },
                PathUriStyle::Posix,
            ) => format!("//{server}/{share}{path}"),
            (
                Self::Unc {
                    server,
                    share,
                    path,
                },
                PathUriStyle::Windows,
            ) => format!(r"\\{server}\{share}{}", path.replace('/', "\\")),
        }
    }
}

pub(super) fn file_uri_path(uri: &str) -> Option<PathBuf> {
    file_uri_path_for_style(uri, PathUriStyle::native())
}

pub(super) fn file_uri_path_for_style(uri: &str, style: PathUriStyle) -> Option<PathBuf> {
    if uri
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("tsp"))
    {
        return parse_virtual_uri(uri);
    }
    Some(PathBuf::from(parse_file_uri(uri)?.to_path_string(style)))
}

pub(super) fn is_virtual_path(path: &Path) -> bool {
    path.to_string_lossy() == VIRTUAL_PATH_ROOT
        || path
            .to_string_lossy()
            .starts_with(&format!("{VIRTUAL_PATH_ROOT}/"))
}

fn parse_virtual_uri(uri: &str) -> Option<PathBuf> {
    let (_, rest) = uri.split_once(':')?;
    let rest = rest.strip_prefix("//")?;
    let rest = rest.split(['?', '#']).next()?;
    let (authority, path) = if let Some(path) = rest.strip_prefix('/') {
        ("", path)
    } else if let Some((authority, path)) = rest.split_once('/') {
        (authority, path)
    } else {
        (rest, "")
    };
    let authority = percent_decode(authority)?;
    let path = percent_decode(path)?;
    if authority.is_empty() && path.is_empty() {
        return None;
    }

    let mut result = PathBuf::from(VIRTUAL_PATH_ROOT);
    if !authority.is_empty() {
        result.push(authority);
    }
    for component in path.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            continue;
        }
        result.push(component);
    }
    (result != Path::new(VIRTUAL_PATH_ROOT)).then_some(result)
}

fn parse_file_uri(uri: &str) -> Option<FileUriPath> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let rest = rest.split(['?', '#']).next()?;
    let (authority, path) = if let Some(path) = rest.strip_prefix('/') {
        ("", format!("/{path}"))
    } else if let Some((authority, path)) = rest.split_once('/') {
        (authority, format!("/{path}"))
    } else {
        (rest, String::new())
    };
    if path.is_empty() {
        return None;
    }

    let authority = percent_decode(authority)?;
    let path = percent_decode(&path)?;
    if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
        let candidate = path.strip_prefix('/').unwrap_or(&path);
        let drive_path = if windows_drive(candidate).is_some() {
            candidate.replace('\\', "/")
        } else {
            path.clone()
        };
        if let Some((drive, path)) = windows_drive(&drive_path) {
            return Some(FileUriPath::WindowsDrive {
                drive,
                path: path.to_owned(),
            });
        }
        if !path.starts_with('/') {
            return None;
        }
        return Some(FileUriPath::Local(path));
    }

    let path = path.replace('\\', "/");
    let share_path = path.strip_prefix('/')?;
    let (share, path) = share_path
        .split_once('/')
        .map_or((share_path, ""), |(share, path)| (share, path));
    if share.is_empty() {
        return None;
    }
    Some(FileUriPath::Unc {
        server: authority,
        share: share.to_owned(),
        path: if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        },
    })
}

fn windows_drive(path: &str) -> Option<(char, &str)> {
    let bytes = path.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let rest = &path[2..];
    if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') {
        Some((bytes[0] as char, rest))
    } else {
        None
    }
}

pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_digit(*bytes.get(index + 1)?)?;
            let low = hex_digit(*bytes.get(index + 2)?)?;
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn path_to_file_uri(path: &Path) -> String {
    if let Some(uri) = virtual_path_to_uri(path) {
        return uri;
    }
    path_to_file_uri_with_style(path, PathUriStyle::native())
}

fn virtual_path_to_uri(path: &Path) -> Option<String> {
    let path = path.to_string_lossy();
    let relative = path.strip_prefix(&format!("{VIRTUAL_PATH_ROOT}/"))?;
    let (authority, rest) = relative.split_once('/').unwrap_or((relative, ""));
    if authority.is_empty() {
        return None;
    }
    let mut uri = format!("tsp://{}", percent_encode_authority(authority));
    if !rest.is_empty() {
        uri.push('/');
        uri.push_str(&percent_encode_path(rest));
    }
    Some(uri)
}

pub(super) fn path_to_file_uri_with_style(path: &Path, style: PathUriStyle) -> String {
    match style {
        PathUriStyle::Posix => posix_path_to_file_uri(&path.to_string_lossy()),
        PathUriStyle::Windows => windows_path_to_file_uri(&path.to_string_lossy()),
    }
}

fn posix_path_to_file_uri(path: &str) -> String {
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    format!("file://{}", percent_encode_path(&path))
}

fn windows_path_to_file_uri(path: &str) -> String {
    let mut path = path.replace('\\', "/");
    if let Some(unc) = path.strip_prefix("//") {
        if let Some((server, rest)) = unc.split_once('/') {
            let (share, tail) = rest.split_once('/').unwrap_or((rest, ""));
            if !server.is_empty() && !share.is_empty() {
                let mut uri = format!("file://{}", percent_encode_authority(server));
                uri.push('/');
                uri.push_str(&percent_encode_path(share));
                if !tail.is_empty() {
                    uri.push('/');
                    uri.push_str(&percent_encode_path(tail));
                }
                return uri;
            }
        }
    }

    if path.starts_with('/') && windows_drive(&path[1..]).is_some() {
        path.remove(0);
    }
    if let Some((drive, rest)) = windows_drive(&path) {
        let path = if rest.is_empty() {
            format!("/{drive}:/")
        } else {
            format!("/{drive}:{rest}")
        };
        return format!("file://{}", percent_encode_path(&path));
    }

    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    format!("file://{}", percent_encode_path(&path))
}

fn percent_encode_path(value: &str) -> String {
    percent_encode(value, |byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
    })
}

fn percent_encode_authority(value: &str) -> String {
    percent_encode(value, |byte| {
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'[' | b']' | b':')
    })
}

fn percent_encode(value: &str, allowed: impl Fn(u8) -> bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if allowed(byte) {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
}
