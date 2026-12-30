//! `tsp.lock` reading/writing, content-addressed cache paths, and directory
//! integrity hashes.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::manifest::validate_package_name;
use super::semver::Version;

/// Error returned when a lockfile cannot be parsed or is invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockfileError {
    message: String,
}

impl LockfileError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for LockfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LockfileError {}

impl From<LockfileError> for io::Error {
    fn from(error: LockfileError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, error.message)
    }
}

/// Where a locked package was resolved from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LockedSource {
    Registry,
    Path { path: String },
    Workspace { path: String },
    Git { git: String, rev: String },
}

/// One exact package resolution recorded in `tsp.lock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    pub source: LockedSource,
    pub integrity: String,
    pub dependencies: BTreeMap<String, String>,
}

/// `tsp.lock` content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lockfile {
    pub lockfile_version: u32,
    pub packages: BTreeMap<String, LockedPackage>,
}

impl Default for Lockfile {
    fn default() -> Self {
        Self {
            lockfile_version: 1,
            packages: BTreeMap::new(),
        }
    }
}

impl LockedPackage {
    /// Returns the `name@version` key used in `Lockfile::packages`.
    pub fn key(&self) -> String {
        package_key(&self.name, &self.version)
    }
}

/// Returns the deterministic lockfile key for a package name and version.
pub fn package_key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

/// Splits a `@scope/name@version` key into `(name, version)`.
pub fn split_package_key(key: &str) -> Option<(&str, &str)> {
    let separator = key.rfind('@')?;
    if separator == 0 {
        return None;
    }
    let name = &key[..separator];
    let version = &key[separator + 1..];
    if name.is_empty() || version.is_empty() {
        return None;
    }
    Some((name, version))
}

impl Lockfile {
    /// Parses a `tsp.lock` JSON document.
    pub fn parse_json(text: &str) -> Result<Self, LockfileError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|error| LockfileError::new(format!("invalid lockfile JSON: {error}")))?;
        let Some(object) = value.as_object() else {
            return Err(LockfileError::new("lockfile must be a JSON object"));
        };

        let version = object
            .get("lockfileVersion")
            .and_then(Value::as_u64)
            .ok_or_else(|| LockfileError::new("missing or invalid `lockfileVersion`"))?;
        if version != 1 {
            return Err(LockfileError::new(format!(
                "unsupported `lockfileVersion` {version}; expected 1"
            )));
        }

        let Some(packages_value) = object.get("packages") else {
            return Err(LockfileError::new("missing `packages` object"));
        };
        let Some(packages_object) = packages_value.as_object() else {
            return Err(LockfileError::new("`packages` must be an object"));
        };

        let mut packages = BTreeMap::new();
        for (key, value) in packages_object {
            let package = parse_locked_package(key, value)?;
            packages.insert(key.clone(), package);
        }

        Ok(Self {
            lockfile_version: version as u32,
            packages,
        })
    }

    /// Reads and parses a lockfile from disk.
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        Ok(Self::parse_json(&text)?)
    }

    /// Serializes the lockfile as deterministic pretty-printed JSON.
    pub fn to_json_pretty(&self) -> String {
        let mut root = Map::new();
        root.insert(
            "lockfileVersion".to_string(),
            Value::Number(serde_json::Number::from(self.lockfile_version)),
        );
        let mut packages = Map::new();
        for (key, package) in &self.packages {
            packages.insert(key.clone(), locked_package_to_value(package));
        }
        root.insert("packages".to_string(), Value::Object(packages));
        serde_json::to_string_pretty(&Value::Object(root))
            .expect("serializing a lockfile object cannot fail")
    }

    /// Writes the lockfile to disk, adding a trailing newline.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = self.to_json_pretty();
        text.push('\n');
        fs::write(path, text)
    }

    /// Looks up a locked package by exact name and version.
    pub fn package(&self, name: &str, version: &str) -> Option<&LockedPackage> {
        self.packages.get(&package_key(name, version))
    }

    /// Inserts a package using its `name@version` key.
    pub fn insert(&mut self, package: LockedPackage) {
        self.packages.insert(package.key(), package);
    }
}

fn parse_locked_package(key: &str, value: &Value) -> Result<LockedPackage, LockfileError> {
    let Some((key_name, key_version)) = split_package_key(key) else {
        return Err(LockfileError::new(format!(
            "invalid package key `{key}`; expected `@scope/name@version`"
        )));
    };
    if let Err(message) = validate_package_name(key_name) {
        return Err(LockfileError::new(format!(
            "invalid package key `{key}`: {message}"
        )));
    }
    if let Err(error) = Version::parse(key_version) {
        return Err(LockfileError::new(format!(
            "invalid version in package key `{key}`: {error}"
        )));
    }
    let Some(object) = value.as_object() else {
        return Err(LockfileError::new(format!(
            "package `{key}` must be an object"
        )));
    };
    let name = required_string(object, "name", key)?;
    let version = required_string(object, "version", key)?;
    if name != key_name || version != key_version {
        return Err(LockfileError::new(format!(
            "package `{key}` does not match its `name`/`version` fields"
        )));
    }
    if let Err(error) = Version::parse(&version) {
        return Err(LockfileError::new(format!(
            "package `{key}` has invalid version `{version}`: {error}"
        )));
    }
    let source_value = object
        .get("source")
        .ok_or_else(|| LockfileError::new(format!("package `{key}` is missing `source`")))?;
    let source = parse_locked_source(source_value, key)?;
    let integrity = required_string(object, "integrity", key)?;
    if !is_valid_integrity(&integrity) {
        return Err(LockfileError::new(format!(
            "package `{key}` has invalid integrity `{integrity}`; expected `sha256-<64 hex digits>`"
        )));
    }
    let mut dependencies = BTreeMap::new();
    if let Some(value) = object.get("dependencies") {
        let Some(object) = value.as_object() else {
            return Err(LockfileError::new(format!(
                "package `{key}` field `dependencies` must be an object"
            )));
        };
        for (dependency_name, dependency_version) in object {
            if let Err(message) = validate_package_name(dependency_name) {
                return Err(LockfileError::new(format!(
                    "package `{key}` dependency `{dependency_name}` is invalid: {message}"
                )));
            }
            let Some(dependency_version) = dependency_version.as_str() else {
                return Err(LockfileError::new(format!(
                    "package `{key}` dependency `{dependency_name}` must map to a version string"
                )));
            };
            if let Err(error) = Version::parse(dependency_version) {
                return Err(LockfileError::new(format!(
                    "package `{key}` dependency `{dependency_name}` has invalid version: {error}"
                )));
            }
            dependencies.insert(dependency_name.clone(), dependency_version.to_string());
        }
    }
    Ok(LockedPackage {
        name,
        version,
        source,
        integrity,
        dependencies,
    })
}

fn required_string(
    object: &Map<String, Value>,
    field: &str,
    key: &str,
) -> Result<String, LockfileError> {
    object
        .get(field)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| {
            LockfileError::new(format!("package `{key}` is missing string field `{field}`"))
        })
}

fn parse_locked_source(value: &Value, key: &str) -> Result<LockedSource, LockfileError> {
    if let Some(text) = value.as_str() {
        if text == "registry" {
            return Ok(LockedSource::Registry);
        }
        return Err(LockfileError::new(format!(
            "package `{key}` has unknown string source `{text}`"
        )));
    }
    let Some(object) = value.as_object() else {
        return Err(LockfileError::new(format!(
            "package `{key}` source must be `\"registry\"` or an object"
        )));
    };
    if let Some(path) = object.get("path").and_then(Value::as_str) {
        if object.get("workspace").and_then(Value::as_bool) == Some(true) {
            return Ok(LockedSource::Workspace {
                path: path.to_string(),
            });
        }
        return Ok(LockedSource::Path {
            path: path.to_string(),
        });
    }
    if let Some(git) = object.get("git").and_then(Value::as_str) {
        let Some(rev) = object.get("rev").and_then(Value::as_str) else {
            return Err(LockfileError::new(format!(
                "package `{key}` git source is missing `rev`"
            )));
        };
        return Ok(LockedSource::Git {
            git: git.to_string(),
            rev: rev.to_string(),
        });
    }
    Err(LockfileError::new(format!(
        "package `{key}` source must contain `path`, `workspace` + `path`, or `git` + `rev`"
    )))
}

fn is_valid_integrity(integrity: &str) -> bool {
    let Some(hex) = integrity.strip_prefix("sha256-") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn locked_package_to_value(package: &LockedPackage) -> Value {
    let mut object = Map::new();
    object.insert("name".to_string(), Value::String(package.name.clone()));
    object.insert(
        "version".to_string(),
        Value::String(package.version.clone()),
    );
    let source = match &package.source {
        LockedSource::Registry => Value::String("registry".to_string()),
        LockedSource::Path { path } => {
            let mut object = Map::new();
            object.insert("path".to_string(), Value::String(path.clone()));
            Value::Object(object)
        }
        LockedSource::Workspace { path } => {
            let mut object = Map::new();
            object.insert("workspace".to_string(), Value::Bool(true));
            object.insert("path".to_string(), Value::String(path.clone()));
            Value::Object(object)
        }
        LockedSource::Git { git, rev } => {
            let mut object = Map::new();
            object.insert("git".to_string(), Value::String(git.clone()));
            object.insert("rev".to_string(), Value::String(rev.clone()));
            Value::Object(object)
        }
    };
    object.insert("source".to_string(), source);
    object.insert(
        "integrity".to_string(),
        Value::String(package.integrity.clone()),
    );
    let dependencies = package
        .dependencies
        .iter()
        .map(|(name, version)| (name.clone(), Value::String(version.clone())))
        .collect();
    object.insert("dependencies".to_string(), Value::Object(dependencies));
    Value::Object(object)
}

/// Resolves the global content-addressed package cache directory.
///
/// Precedence:
/// 1. `TSP_CACHE_DIR`
/// 2. macOS: `~/Library/Caches/tsp/packages`
/// 3. Windows: `%LOCALAPPDATA%/tsp/packages`
/// 4. Unix: `$XDG_CACHE_HOME/tsp/packages`, or `~/.cache/tsp/packages`
pub fn global_cache_dir() -> PathBuf {
    let tsp_cache = std::env::var_os("TSP_CACHE_DIR");
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let xdg = std::env::var_os("XDG_CACHE_HOME");
    let local_app_data = std::env::var_os("LOCALAPPDATA");

    let platform = if cfg!(target_os = "macos") {
        CachePlatform::MacOs
    } else if cfg!(windows) {
        CachePlatform::Windows
    } else {
        CachePlatform::Unix
    };
    cache_dir_for(
        platform,
        tsp_cache.as_deref(),
        home.as_deref(),
        xdg.as_deref(),
        local_app_data.as_deref(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachePlatform {
    MacOs,
    Windows,
    Unix,
}

fn cache_dir_for(
    platform: CachePlatform,
    tsp_cache: Option<&OsStr>,
    home: Option<&OsStr>,
    xdg: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
) -> PathBuf {
    if let Some(dir) = tsp_cache.filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = home.filter(|dir| !dir.is_empty()).map(PathBuf::from);
    match platform {
        CachePlatform::MacOs => {
            if let Some(home) = home {
                return home.join("Library/Caches/tsp/packages");
            }
        }
        CachePlatform::Windows => {
            if let Some(local) = local_app_data.filter(|dir| !dir.is_empty()) {
                return PathBuf::from(local).join("tsp/packages");
            }
            if let Some(home) = home {
                return home.join("AppData/Local/tsp/packages");
            }
        }
        CachePlatform::Unix => {
            if let Some(xdg) = xdg.filter(|dir| !dir.is_empty()) {
                return PathBuf::from(xdg).join("tsp/packages");
            }
            if let Some(home) = home {
                return home.join(".cache/tsp/packages");
            }
        }
    }
    PathBuf::from(".tsp-cache/packages")
}

/// Returns the content-addressed directory for a package integrity string.
pub fn cached_package_path(integrity: &str) -> PathBuf {
    let key = integrity.strip_prefix("sha256-").unwrap_or(integrity);
    global_cache_dir().join(key)
}

/// Returns the content-addressed checkout path for a local Git revision.
pub fn git_cache_path(git: &str, revision: &str) -> PathBuf {
    let key = format!("{git}\0{revision}");
    global_cache_dir()
        .join("git")
        .join(sha256_hex(key.as_bytes()))
}

/// Computes a deterministic content integrity hash for a directory tree.
///
/// Files are visited in sorted relative-path order. Each file contributes its
/// `/`-normalized relative path, a NUL separator, its big-endian `u64` byte
/// length, and its exact contents to the SHA-256 input.
pub fn compute_dir_integrity(dir: &Path) -> io::Result<String> {
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut input = Vec::new();
    for (relative, path) in files {
        let bytes = fs::read(&path)?;
        input.extend_from_slice(relative.as_bytes());
        input.push(0);
        input.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        input.extend_from_slice(&bytes);
    }
    Ok(format!("sha256-{}", sha256_hex(&input)))
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        let metadata = fs::symlink_metadata(&path)?;
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            collect_files(root, &path, files)?;
        } else if file_type.is_file() || (file_type.is_symlink() && path.is_file()) {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
    Ok(())
}

/// Returns the lowercase hexadecimal SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    sha256(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Pure-Rust SHA-256 implementation.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const INITIAL: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut state = INITIAL;
    let bit_length = (data.len() as u64).wrapping_mul(8);
    let mut message = Vec::with_capacity(data.len() + 72);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_length.to_be_bytes());

    for chunk in message.as_chunks::<64>().0 {
        let mut schedule = [0u32; 64];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            schedule[index] = u32::from_be_bytes(*word);
        }
        for index in 16..64 {
            let s0 = schedule[index - 15].rotate_right(7)
                ^ schedule[index - 15].rotate_right(18)
                ^ (schedule[index - 15] >> 3);
            let s1 = schedule[index - 2].rotate_right(17)
                ^ schedule[index - 2].rotate_right(19)
                ^ (schedule[index - 2] >> 10);
            schedule[index] = schedule[index - 16]
                .wrapping_add(s0)
                .wrapping_add(schedule[index - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(schedule[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("tsp-sema-{name}-{}-{unique}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    fn sample_package() -> LockedPackage {
        LockedPackage {
            name: "@acme/http".to_string(),
            version: "1.2.0".to_string(),
            source: LockedSource::Registry,
            integrity: format!("sha256-{}", "ab".repeat(32)),
            dependencies: BTreeMap::from([("@acme/core".to_string(), "1.0.0".to_string())]),
        }
    }

    #[test]
    fn lockfile_roundtrip_is_deterministic() {
        let mut lockfile = Lockfile::default();
        lockfile.insert(sample_package());
        lockfile.insert(LockedPackage {
            name: "@acme/local".to_string(),
            version: "0.3.0".to_string(),
            source: LockedSource::Path {
                path: "../local".to_string(),
            },
            integrity: format!("sha256-{}", "cd".repeat(32)),
            dependencies: BTreeMap::new(),
        });
        lockfile.insert(LockedPackage {
            name: "@acme/shared".to_string(),
            version: "2.0.0-alpha.1+git.5".to_string(),
            source: LockedSource::Git {
                git: "https://git.example.com/acme/shared.git".to_string(),
                rev: "abc123".to_string(),
            },
            integrity: format!("sha256-{}", "ef".repeat(32)),
            dependencies: BTreeMap::new(),
        });
        lockfile.insert(LockedPackage {
            name: "@acme/ws".to_string(),
            version: "1.0.0".to_string(),
            source: LockedSource::Workspace {
                path: "packages/ws".to_string(),
            },
            integrity: format!("sha256-{}", "01".repeat(32)),
            dependencies: BTreeMap::new(),
        });

        let json = lockfile.to_json_pretty();
        let reparsed = Lockfile::parse_json(&json).expect("reparse lockfile");
        assert_eq!(lockfile, reparsed);
        assert_eq!(reparsed.to_json_pretty(), json);
        assert_eq!(reparsed.lockfile_version, 1);
        assert!(json.contains("\"lockfileVersion\": 1"));
        assert!(json.contains("\"@acme/http@1.2.0\""));
        assert_eq!(
            reparsed.package("@acme/http", "1.2.0"),
            Some(&sample_package())
        );
    }

    #[test]
    fn lockfile_validation_rejects_bad_documents() {
        assert!(Lockfile::parse_json("[]").is_err());
        assert!(Lockfile::parse_json(r#"{ "lockfileVersion": 2, "packages": {} }"#).is_err());
        assert!(Lockfile::parse_json(r#"{ "lockfileVersion": 1 }"#).is_err());
        assert!(Lockfile::parse_json(
            r#"{
              "lockfileVersion": 1,
              "packages": {
                "@acme/http@1.2.0": {
                  "name": "@acme/http",
                  "version": "1.2.0",
                  "source": "registry",
                  "integrity": "sha256-not-hex"
                }
              }
            }"#
        )
        .is_err());
        assert!(split_package_key("@acme/http@1.2.0") == Some(("@acme/http", "1.2.0")));
        assert!(split_package_key("bad").is_none());
    }

    #[test]
    fn directory_integrity_is_order_independent_and_content_sensitive() {
        let first = temp_dir("integrity-first");
        let second = temp_dir("integrity-second");
        fs::create_dir_all(first.join("src/nested")).unwrap();
        fs::write(first.join("tsp.json"), "{}\n").unwrap();
        fs::write(first.join("src/a.tsp"), "export let a = 1;\n").unwrap();
        fs::write(first.join("src/nested/b.tsp"), "export let b = 2;\n").unwrap();

        // Create the same tree in a different order.
        fs::create_dir_all(second.join("src/nested")).unwrap();
        fs::write(second.join("src/nested/b.tsp"), "export let b = 2;\n").unwrap();
        fs::write(second.join("src/a.tsp"), "export let a = 1;\n").unwrap();
        fs::write(second.join("tsp.json"), "{}\n").unwrap();

        let first_hash = compute_dir_integrity(&first).expect("hash first");
        let second_hash = compute_dir_integrity(&second).expect("hash second");
        assert_eq!(first_hash, second_hash);
        assert!(first_hash.starts_with("sha256-"));
        assert_eq!(first_hash.len(), "sha256-".len() + 64);

        fs::write(second.join("src/a.tsp"), "export let a = 3;\n").unwrap();
        let changed = compute_dir_integrity(&second).expect("hash changed");
        assert_ne!(first_hash, changed);

        // Path/content boundaries are length-prefixed and NUL-separated.
        let third = temp_dir("integrity-rename");
        fs::create_dir_all(third.join("src")).unwrap();
        fs::write(third.join("src/a.tsp"), "export let a = 1;\n").unwrap();
        fs::write(third.join("tsp.json"), "{}\n").unwrap();
        assert_ne!(
            first_hash,
            compute_dir_integrity(&third).expect("hash renamed")
        );

        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
        let _ = fs::remove_dir_all(&third);
    }

    #[test]
    fn cache_dir_precedence_and_platform_defaults() {
        let home = OsStr::new("/home/tester");
        let xdg = OsStr::new("/xdg/cache");
        let local = OsStr::new("C:\\LocalAppData");
        assert_eq!(
            cache_dir_for(
                CachePlatform::Unix,
                Some(OsStr::new("/custom/cache")),
                Some(home),
                Some(xdg),
                Some(local),
            ),
            PathBuf::from("/custom/cache")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::Unix, None, Some(home), Some(xdg), None,),
            PathBuf::from("/xdg/cache/tsp/packages")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::Unix, None, Some(home), None, None),
            PathBuf::from("/home/tester/.cache/tsp/packages")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::MacOs, None, Some(home), None, None),
            PathBuf::from("/home/tester/Library/Caches/tsp/packages")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::Windows, None, Some(home), None, Some(local)),
            PathBuf::from("C:\\LocalAppData").join("tsp/packages")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::Windows, None, Some(home), None, None),
            PathBuf::from("/home/tester/AppData/Local/tsp/packages")
        );
        assert_eq!(
            cache_dir_for(CachePlatform::Unix, None, None, None, None),
            PathBuf::from(".tsp-cache/packages")
        );
    }
}
