//! Pure-Rust SemVer parsing, precedence comparison, and version-range matching.
//!
//! The implementation covers the subset used by TSP manifests and `tsp.lock`:
//! exact versions, `^`, `~`, `>=`, `<=`, `>`, `<`, `=`, and whitespace-separated
//! AND ranges such as `">=0.1.66 <0.2.0"`.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// A SemVer version (`major.minor.patch[-prerelease][+build]`).
///
/// Ordering follows SemVer precedence and then uses build metadata as a stable
/// tiebreaker so that `Ord` and `Eq` remain consistent. Range matching compares
/// precedence only, as required by the SemVer specification.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    prerelease: Vec<Prerelease>,
    build: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Prerelease {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for Prerelease {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(left), Self::Numeric(right)) => left.cmp(right),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(left), Self::AlphaNumeric(right)) => left.cmp(right),
        }
    }
}

impl PartialOrd for Prerelease {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Error returned when parsing a version or version range fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVerError {
    message: String,
}

impl SemVerError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for SemVerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SemVerError {}

impl Version {
    /// Creates a release version with no prerelease or build metadata.
    pub fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
            prerelease: Vec::new(),
            build: Vec::new(),
        }
    }

    /// Parses a strict SemVer version.
    pub fn parse(text: &str) -> Result<Self, SemVerError> {
        let (without_build, build) = match text.split_once('+') {
            Some((core, build)) => (core, Some(build)),
            None => (text, None),
        };
        let (core, prerelease) = match without_build.split_once('-') {
            Some((core, prerelease)) => (core, Some(prerelease)),
            None => (without_build, None),
        };

        let mut parts = core.split('.');
        let major = parse_numeric_identifier(parts.next(), "major")?;
        let minor = parse_numeric_identifier(parts.next(), "minor")?;
        let patch = parse_numeric_identifier(parts.next(), "patch")?;
        if parts.next().is_some() {
            return Err(SemVerError::new(format!(
                "version `{text}` must have exactly `major.minor.patch`"
            )));
        }

        let prerelease = match prerelease {
            Some(text) => parse_prerelease_identifiers(text, "prerelease")?,
            None => Vec::new(),
        };
        let build = match build {
            Some(text) => parse_build_identifiers(text)?,
            None => Vec::new(),
        };

        Ok(Self {
            major,
            minor,
            patch,
            prerelease,
            build,
        })
    }

    /// Returns whether this version carries prerelease identifiers.
    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    /// Returns the prerelease portion without the leading `-`.
    pub fn prerelease(&self) -> String {
        self.prerelease
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }

    /// Returns the build metadata without the leading `+`.
    pub fn build_metadata(&self) -> String {
        self.build.join(".")
    }

    /// Compares two versions using SemVer precedence.
    ///
    /// Build metadata is ignored.
    pub fn precedence_cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }

    /// Returns the SemVer compatibility class of this version.
    ///
    /// Versions in the same class can be substituted for one another without
    /// changing the compatible dependency line:
    /// - major versions `>= 1` are identified by `major`;
    /// - `0.x.y` versions are identified by `(0, minor)`;
    /// - `0.0.z` versions are identified by `(0, 0, patch)`.
    pub fn compatibility_class(&self) -> (u64, u64, u64) {
        if self.major > 0 {
            (self.major, 0, 0)
        } else if self.minor > 0 {
            (0, self.minor, 0)
        } else {
            (0, 0, self.patch)
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            formatter.write_str("-")?;
            for (index, identifier) in self.prerelease.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(".")?;
                }
                write!(formatter, "{identifier}")?;
            }
        }
        if !self.build.is_empty() {
            write!(formatter, "+{}", self.build.join("."))?;
        }
        Ok(())
    }
}

impl fmt::Display for Prerelease {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numeric(value) => write!(formatter, "{value}"),
            Self::AlphaNumeric(value) => formatter.write_str(value),
        }
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.precedence_cmp(other)
            .then_with(|| self.build.cmp(&other.build))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl FromStr for Version {
    type Err = SemVerError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl TryFrom<&str> for Version {
    type Error = SemVerError;

    fn try_from(text: &str) -> Result<Self, Self::Error> {
        Self::parse(text)
    }
}

fn parse_numeric_identifier(part: Option<&str>, name: &str) -> Result<u64, SemVerError> {
    let Some(part) = part else {
        return Err(SemVerError::new(format!(
            "missing {name} identifier in version"
        )));
    };
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(SemVerError::new(format!(
            "invalid {name} identifier `{part}` in version"
        )));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(SemVerError::new(format!(
            "invalid leading zero in version {name} identifier `{part}`"
        )));
    }
    part.parse::<u64>()
        .map_err(|_| SemVerError::new(format!("version {name} `{part}` overflows u64")))
}

fn parse_prerelease_identifiers(
    text: &str,
    description: &str,
) -> Result<Vec<Prerelease>, SemVerError> {
    if text.is_empty() {
        return Err(SemVerError::new(format!("empty {description}")));
    }
    let mut identifiers = Vec::new();
    for identifier in text.split('.') {
        if identifier.is_empty() {
            return Err(SemVerError::new(format!(
                "empty identifier in {description} `{text}`"
            )));
        }
        if !identifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(SemVerError::new(format!(
                "invalid identifier `{identifier}` in {description}"
            )));
        }
        if identifier.bytes().all(|byte| byte.is_ascii_digit()) {
            if identifier.len() > 1 && identifier.starts_with('0') {
                return Err(SemVerError::new(format!(
                    "invalid leading zero in {description} identifier `{identifier}`"
                )));
            }
            let value = identifier.parse::<u64>().map_err(|_| {
                SemVerError::new(format!(
                    "{description} identifier `{identifier}` overflows u64"
                ))
            })?;
            identifiers.push(Prerelease::Numeric(value));
        } else {
            identifiers.push(Prerelease::AlphaNumeric(identifier.to_string()));
        }
    }
    Ok(identifiers)
}

fn parse_build_identifiers(text: &str) -> Result<Vec<String>, SemVerError> {
    if text.is_empty() {
        return Err(SemVerError::new("empty build metadata"));
    }
    let mut identifiers = Vec::new();
    for identifier in text.split('.') {
        if identifier.is_empty() {
            return Err(SemVerError::new(format!(
                "empty identifier in build metadata `{text}`"
            )));
        }
        if !identifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(SemVerError::new(format!(
                "invalid identifier `{identifier}` in build metadata"
            )));
        }
        identifiers.push(identifier.to_string());
    }
    Ok(identifiers)
}

fn compare_prerelease(left: &[Prerelease], right: &[Prerelease]) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => Ordering::Equal,
        // A release has higher precedence than any prerelease of the same core.
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (left, right) in left.iter().zip(right) {
                let ordering = left.cmp(right);
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            left.len().cmp(&right.len())
        }
    }
}

/// Returns whether two versions belong to the same SemVer compatibility class.
///
/// This is the version-level check used to decide whether dependency
/// constraints may converge onto a single resolved version: `1.x.y` versions
/// are compatible, `0.x.y` versions are compatible only within the same minor,
/// and `0.0.z` versions only when they are identical.
pub fn is_same_major_compatible(left: &Version, right: &Version) -> bool {
    left.compatibility_class() == right.compatibility_class()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operator {
    Any,
    Exact,
    Caret,
    Tilde,
    Greater,
    GreaterEq,
    Less,
    LessEq,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Comparator {
    operator: Operator,
    version: PartialVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PartialVersion {
    major: u64,
    minor: Option<u64>,
    patch: Option<u64>,
    prerelease: Vec<Prerelease>,
    build: Vec<String>,
}

impl PartialVersion {
    fn lower_bound(&self) -> Version {
        Version {
            major: self.major,
            minor: self.minor.unwrap_or(0),
            patch: self.patch.unwrap_or(0),
            prerelease: self.prerelease.clone(),
            build: Vec::new(),
        }
    }

    fn full(&self) -> Option<Version> {
        Some(Version {
            major: self.major,
            minor: self.minor?,
            patch: self.patch?,
            prerelease: self.prerelease.clone(),
            build: self.build.clone(),
        })
    }

    fn same_core(&self, version: &Version) -> bool {
        self.major == version.major
            && self.minor.unwrap_or(0) == version.minor
            && self.patch.unwrap_or(0) == version.patch
    }
}

/// A parsed SemVer requirement (one or more comparators combined with AND).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionReq {
    comparators: Vec<Comparator>,
}

impl VersionReq {
    /// Parses a version requirement such as `"^1.2.3"`, `"~0.1.0"`, or
    /// `">=0.1.66 <0.2.0"`.
    pub fn parse(text: &str) -> Result<Self, SemVerError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(SemVerError::new("version range must not be empty"));
        }
        if text == "*" {
            return Ok(Self {
                comparators: Vec::new(),
            });
        }
        if text.contains("||") {
            return Err(SemVerError::new(
                "`||` alternatives are not supported in version ranges",
            ));
        }

        let tokens: Vec<&str> = text.split_whitespace().collect();
        let mut comparators = Vec::new();
        let mut index = 0;
        while index < tokens.len() {
            let token = tokens[index];
            if token == "*" {
                comparators.push(Comparator {
                    operator: Operator::Any,
                    version: PartialVersion {
                        major: 0,
                        minor: None,
                        patch: None,
                        prerelease: Vec::new(),
                        build: Vec::new(),
                    },
                });
                index += 1;
                continue;
            }
            let mut text = token.to_string();
            if is_operator_token(token) {
                let Some(operand) = tokens.get(index + 1) else {
                    return Err(SemVerError::new(format!(
                        "missing version after operator `{token}`"
                    )));
                };
                text.push_str(operand);
                index += 2;
            } else {
                index += 1;
            }
            comparators.push(parse_comparator(&text)?);
        }

        Ok(Self { comparators })
    }

    /// Returns whether `version` satisfies every comparator in this requirement.
    pub fn matches(&self, version: &Version) -> bool {
        if !self
            .comparators
            .iter()
            .all(|comparator| comparator_matches(comparator, version))
        {
            return false;
        }

        // SemVer range matching excludes prereleases unless a comparator
        // explicitly opts into prereleases of the same `major.minor.patch`.
        if !version.is_prerelease() {
            return true;
        }
        self.comparators.iter().any(|comparator| {
            comparator.operator != Operator::Any
                && !comparator.version.prerelease.is_empty()
                && comparator.version.same_core(version)
        })
    }

    /// Returns whether this requirement is the wildcard range `*`.
    pub fn is_any(&self) -> bool {
        self.comparators.is_empty()
    }

    /// Returns the lowest version this requirement can be grouped around.
    ///
    /// This is used by package resolution to group compatible constraints
    /// (for example `^1.0.0` and `^1.2.0`) into a single convergence class.
    pub fn minimum_version(&self) -> Option<Version> {
        let mut minimum: Option<Version> = None;
        for comparator in &self.comparators {
            let candidate = match comparator.operator {
                Operator::Any | Operator::Less | Operator::LessEq => None,
                Operator::Greater => Some(comparator.version.lower_bound()),
                Operator::Exact | Operator::Caret | Operator::Tilde | Operator::GreaterEq => {
                    Some(comparator.version.lower_bound())
                }
            };
            let Some(candidate) = candidate else {
                continue;
            };
            minimum = Some(match minimum {
                Some(current) if current.precedence_cmp(&candidate) == Ordering::Greater => current,
                Some(_) | None => candidate,
            });
        }
        minimum
    }
}

impl fmt::Display for VersionReq {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.comparators.is_empty() {
            return formatter.write_str("*");
        }
        for (index, comparator) in self.comparators.iter().enumerate() {
            if index > 0 {
                formatter.write_str(" ")?;
            }
            let operator = match comparator.operator {
                Operator::Any => "*",
                Operator::Exact => "",
                Operator::Caret => "^",
                Operator::Tilde => "~",
                Operator::Greater => ">",
                Operator::GreaterEq => ">=",
                Operator::Less => "<",
                Operator::LessEq => "<=",
            };
            formatter.write_str(operator)?;
            if comparator.operator != Operator::Any {
                write!(formatter, "{}", comparator.version.lower_bound())?;
            }
        }
        Ok(())
    }
}

impl FromStr for VersionReq {
    type Err = SemVerError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl TryFrom<&str> for VersionReq {
    type Error = SemVerError;

    fn try_from(text: &str) -> Result<Self, Self::Error> {
        Self::parse(text)
    }
}

fn is_operator_token(token: &str) -> bool {
    matches!(token, ">=" | "<=" | ">" | "<" | "=" | "^" | "~")
}

fn parse_comparator(text: &str) -> Result<Comparator, SemVerError> {
    let (operator, rest) = if let Some(rest) = text.strip_prefix(">=") {
        (Operator::GreaterEq, rest)
    } else if let Some(rest) = text.strip_prefix("<=") {
        (Operator::LessEq, rest)
    } else if let Some(rest) = text.strip_prefix('>') {
        (Operator::Greater, rest)
    } else if let Some(rest) = text.strip_prefix('<') {
        (Operator::Less, rest)
    } else if let Some(rest) = text.strip_prefix('^') {
        (Operator::Caret, rest)
    } else if let Some(rest) = text.strip_prefix('~') {
        (Operator::Tilde, rest)
    } else if let Some(rest) = text.strip_prefix('=') {
        (Operator::Exact, rest)
    } else {
        (Operator::Exact, text)
    };
    if rest.is_empty() {
        return Err(SemVerError::new(format!(
            "missing version in comparator `{text}`"
        )));
    }
    let version = parse_partial_version(rest)?;
    Ok(Comparator { operator, version })
}

fn parse_partial_version(text: &str) -> Result<PartialVersion, SemVerError> {
    let (without_build, build) = match text.split_once('+') {
        Some((core, build)) => (core, Some(build)),
        None => (text, None),
    };
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (without_build, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(SemVerError::new(format!(
            "invalid version `{text}` in comparator"
        )));
    }
    let major = parse_range_numeric(parts[0], text)?;
    let minor = match parts.get(1) {
        Some(part) => Some(parse_range_numeric(part, text)?),
        None => None,
    };
    let patch = match parts.get(2) {
        Some(part) => Some(parse_range_numeric(part, text)?),
        None => None,
    };
    let prerelease = match prerelease {
        Some(prerelease) => {
            if patch.is_none() {
                return Err(SemVerError::new(format!(
                    "prerelease `{prerelease}` requires a full `major.minor.patch` version"
                )));
            }
            parse_prerelease_identifiers(prerelease, "prerelease")?
        }
        None => Vec::new(),
    };
    let build = match build {
        Some(build) => parse_build_identifiers(build)?,
        None => Vec::new(),
    };
    Ok(PartialVersion {
        major,
        minor,
        patch,
        prerelease,
        build,
    })
}

fn parse_range_numeric(part: &str, whole: &str) -> Result<u64, SemVerError> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(SemVerError::new(format!(
            "invalid numeric component `{part}` in version range `{whole}`"
        )));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(SemVerError::new(format!(
            "invalid leading zero in version range component `{part}`"
        )));
    }
    part.parse::<u64>()
        .map_err(|_| SemVerError::new(format!("version component `{part}` overflows u64")))
}

fn comparator_matches(comparator: &Comparator, version: &Version) -> bool {
    let partial = &comparator.version;
    match comparator.operator {
        Operator::Any => true,
        Operator::Exact => {
            if let Some(full) = partial.full() {
                version.precedence_cmp(&full) == Ordering::Equal
            } else if let Some(minor) = partial.minor {
                version.major == partial.major && version.minor == minor
            } else {
                version.major == partial.major
            }
        }
        Operator::GreaterEq => version.precedence_cmp(&partial.lower_bound()) != Ordering::Less,
        Operator::Greater => match partial.full() {
            Some(full) => version.precedence_cmp(&full) == Ordering::Greater,
            None => match partial.minor {
                Some(minor) => {
                    version.precedence_cmp(&Version::new(partial.major, minor.saturating_add(1), 0))
                        != Ordering::Less
                }
                None => {
                    version.precedence_cmp(&Version::new(partial.major.saturating_add(1), 0, 0))
                        != Ordering::Less
                }
            },
        },
        Operator::Less => version.precedence_cmp(&partial.lower_bound()) == Ordering::Less,
        Operator::LessEq => match partial.full() {
            Some(full) => version.precedence_cmp(&full) != Ordering::Greater,
            None => match partial.minor {
                Some(minor) => {
                    version.precedence_cmp(&Version::new(partial.major, minor.saturating_add(1), 0))
                        == Ordering::Less
                }
                None => {
                    version.precedence_cmp(&Version::new(partial.major.saturating_add(1), 0, 0))
                        == Ordering::Less
                }
            },
        },
        Operator::Caret => {
            let lower = partial.lower_bound();
            if version.precedence_cmp(&lower) == Ordering::Less {
                return false;
            }
            match caret_upper_bound(partial) {
                Some(upper) => version.precedence_cmp(&upper) == Ordering::Less,
                None => true,
            }
        }
        Operator::Tilde => {
            let lower = partial.lower_bound();
            if version.precedence_cmp(&lower) == Ordering::Less {
                return false;
            }
            let upper = match partial.minor {
                Some(minor) => Version::new(partial.major, minor.saturating_add(1), 0),
                None => Version::new(partial.major.saturating_add(1), 0, 0),
            };
            version.precedence_cmp(&upper) == Ordering::Less
        }
    }
}

fn caret_upper_bound(partial: &PartialVersion) -> Option<Version> {
    if partial.major > 0 {
        partial
            .major
            .checked_add(1)
            .map(|major| Version::new(major, 0, 0))
    } else if let Some(minor) = partial.minor {
        if minor > 0 {
            Some(Version::new(0, minor.saturating_add(1), 0))
        } else if let Some(patch) = partial.patch {
            Some(Version::new(0, 0, patch.saturating_add(1)))
        } else {
            Some(Version::new(0, 1, 0))
        }
    } else {
        Some(Version::new(1, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn req(text: &str) -> VersionReq {
        VersionReq::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    #[test]
    fn parses_and_displays_versions() {
        let parsed = version("1.2.3-alpha.1+build.5");
        assert_eq!(parsed.major, 1);
        assert_eq!(parsed.minor, 2);
        assert_eq!(parsed.patch, 3);
        assert_eq!(parsed.prerelease(), "alpha.1");
        assert_eq!(parsed.build_metadata(), "build.5");
        assert_eq!(parsed.to_string(), "1.2.3-alpha.1+build.5");
        assert!(parsed.is_prerelease());
        assert!(!version("1.2.3").is_prerelease());
    }

    #[test]
    fn rejects_invalid_versions() {
        for invalid in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-",
            "1.2.3-01",
            "1.2.3+",
            "1.2.3+a..b",
            "1.2.x",
            "v1.2.3",
            " 1.2.3",
        ] {
            assert!(
                Version::parse(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
    }

    #[test]
    fn compares_semver_precedence() {
        let precedence_ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for pair in precedence_ordered.windows(2) {
            let left = version(pair[0]);
            let right = version(pair[1]);
            assert!(
                left.precedence_cmp(&right) == Ordering::Less,
                "expected {} < {}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(
            version("1.0.0+build.1").precedence_cmp(&version("1.0.0+build.2")),
            Ordering::Equal
        );
    }

    #[test]
    fn matches_exact_and_comparator_ranges() {
        assert!(req("=1.2.3").matches(&version("1.2.3")));
        assert!(req("1.2.3").matches(&version("1.2.3")));
        assert!(!req("1.2.3").matches(&version("1.2.4")));
        assert!(req(">=0.1.66 <0.2.0").matches(&version("0.1.66")));
        assert!(req(">=0.1.66 <0.2.0").matches(&version("0.1.99")));
        assert!(!req(">=0.1.66 <0.2.0").matches(&version("0.2.0")));
        assert!(!req(">=0.1.66 <0.2.0").matches(&version("0.1.65")));
        assert!(req(">1.2.3").matches(&version("1.2.4")));
        assert!(!req(">1.2.3").matches(&version("1.2.3")));
        assert!(req("<=1.2.3").matches(&version("1.2.3")));
        assert!(!req("<=1.2.3").matches(&version("1.2.4")));
        assert!(req("<2.0.0").matches(&version("1.9.9")));
        assert!(!req("<2.0.0").matches(&version("2.0.0")));
        assert!(req(">= 1.0.0 < 2.0.0").matches(&version("1.5.0")));
    }

    #[test]
    fn matches_caret_ranges() {
        assert!(req("^1.2.3").matches(&version("1.2.3")));
        assert!(req("^1.2.3").matches(&version("1.9.9")));
        assert!(!req("^1.2.3").matches(&version("1.2.2")));
        assert!(!req("^1.2.3").matches(&version("2.0.0")));
        assert!(req("^0.2.3").matches(&version("0.2.9")));
        assert!(!req("^0.2.3").matches(&version("0.3.0")));
        assert!(req("^0.0.3").matches(&version("0.0.3")));
        assert!(!req("^0.0.3").matches(&version("0.0.4")));
        assert!(req("^1").matches(&version("1.9.0")));
        assert!(!req("^1").matches(&version("2.0.0")));
        assert!(req("^0").matches(&version("0.9.0")));
        assert!(!req("^0").matches(&version("1.0.0")));
        assert!(req("^0.0").matches(&version("0.0.9")));
        assert!(!req("^0.0").matches(&version("0.1.0")));
    }

    #[test]
    fn matches_tilde_ranges() {
        assert!(req("~1.2.3").matches(&version("1.2.9")));
        assert!(!req("~1.2.3").matches(&version("1.3.0")));
        assert!(!req("~1.2.3").matches(&version("1.2.2")));
        assert!(req("~1.2").matches(&version("1.2.9")));
        assert!(!req("~1.2").matches(&version("1.3.0")));
        assert!(req("~1").matches(&version("1.9.0")));
        assert!(!req("~1").matches(&version("2.0.0")));
    }

    #[test]
    fn excludes_prereleases_unless_opted_in() {
        assert!(!req("^1.0.0").matches(&version("1.2.0-beta.1")));
        assert!(req("^1.0.0-alpha").matches(&version("1.0.0-beta")));
        assert!(!req("^1.0.0-alpha").matches(&version("1.2.0-beta")));
        assert!(req("=1.0.0-alpha").matches(&version("1.0.0-alpha")));
        assert!(!req("=1.0.0").matches(&version("1.0.0-alpha")));
    }

    #[test]
    fn wildcard_and_invalid_ranges() {
        assert!(req("*").is_any());
        assert!(req("*").matches(&version("2.0.0")));
        assert!(!req("*").matches(&version("2.0.0-alpha")));
        for invalid in ["", "^", ">=", "1.2.3 || 2.0.0", "^1.2.3.4", "~1.02.0"] {
            assert!(
                VersionReq::parse(invalid).is_err(),
                "expected `{invalid}` to be rejected"
            );
        }
    }

    #[test]
    fn compatibility_class_groups_convergent_versions() {
        assert!(is_same_major_compatible(
            &version("1.0.0"),
            &version("1.9.9")
        ));
        assert!(!is_same_major_compatible(
            &version("1.0.0"),
            &version("2.0.0")
        ));
        assert!(is_same_major_compatible(
            &version("0.1.0"),
            &version("0.1.9")
        ));
        assert!(!is_same_major_compatible(
            &version("0.1.0"),
            &version("0.2.0")
        ));
        assert!(is_same_major_compatible(
            &version("0.0.3"),
            &version("0.0.3")
        ));
        assert!(!is_same_major_compatible(
            &version("0.0.3"),
            &version("0.0.4")
        ));
    }

    #[test]
    fn reports_minimum_version_for_range_grouping() {
        assert_eq!(
            req(">=0.1.66 <0.2.0").minimum_version(),
            Some(version("0.1.66"))
        );
        assert_eq!(req("^1.2.0").minimum_version(), Some(version("1.2.0")));
        assert_eq!(req("~1.2.3").minimum_version(), Some(version("1.2.3")));
        assert_eq!(req("*").minimum_version(), None);
    }
}
