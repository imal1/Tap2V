use crate::{Capture, Header, Kind, is_image};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use time::{OffsetDateTime, UtcOffset};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    App,
    Text,
    Title,
    Kind,
    FileName,
    Extension,
    Path,
    Directory,
    Type,
    Date,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Contains,
    Equals,
    Prefix,
    Regex,
    Glob,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Clause {
    pub field: Field,
    pub op: Match,
    pub value: String,
    #[serde(default)]
    pub sensitive: bool,
}
impl Clause {
    pub fn new(field: Field, op: Match, value: impl Into<String>) -> Self {
        Self {
            field,
            op,
            value: value.into(),
            sensitive: false,
        }
    }
    pub fn compile(&self) -> Result<Compiled> {
        ensure!(
            !self.value.trim().is_empty() && self.value.len() <= 4096,
            "empty or oversized condition"
        );
        let mut value = self.value.trim().to_owned();
        if self.field == Field::Extension {
            value = value.trim_start_matches('.').to_owned();
        }
        if self.field == Field::Directory {
            if let Some(rel) = value.strip_prefix("~/")
                && let Some(home) = std::env::var_os("HOME")
            {
                value = Path::new(&home).join(rel).to_string_lossy().to_string();
            }
            while value.len() > 1 && value.ends_with(['/', '\\']) {
                value.pop();
            }
        }
        ensure!(!value.is_empty(), "empty condition");
        let regex = if matches!(self.op, Match::Regex | Match::Glob) {
            let pattern = if self.op == Match::Glob {
                ensure!(
                    self.field == Field::FileName,
                    "wildcard requires a file name"
                );
                let mut s = String::from("(?s)^");
                if value.starts_with('.') && !value.contains(['*', '?']) {
                    s.push_str(".*");
                }
                for ch in value.chars() {
                    match ch {
                        '*' => s.push_str(".*"),
                        '?' => s.push('.'),
                        _ => s.push_str(&regex_lite::escape(&ch.to_string())),
                    }
                }
                s.push('$');
                s
            } else {
                value.clone()
            };
            Some(
                regex_lite::RegexBuilder::new(&pattern)
                    .case_insensitive(!self.sensitive)
                    .size_limit(256 * 1024)
                    .build()
                    .map_err(|_| anyhow::anyhow!("invalid regular expression"))?,
            )
        } else {
            None
        };
        if !self.sensitive && regex.is_none() {
            value = value.to_lowercase();
        }
        if self.field == Field::Date {
            ensure!(
                matches!(
                    value.as_str(),
                    "today" | "yesterday" | "week" | "month" | "year"
                ),
                "unknown time range"
            );
        }
        Ok(Compiled {
            rule: self.clone(),
            value,
            regex,
        })
    }
}

#[derive(Clone)]
pub struct Compiled {
    rule: Clause,
    value: String,
    regex: Option<regex_lite::Regex>,
}
impl Compiled {
    fn test(&self, s: &str) -> bool {
        if let Some(r) = &self.regex {
            return r.is_match(s);
        }
        let lower;
        let s = if self.rule.sensitive {
            s
        } else {
            lower = s.to_lowercase();
            &lower
        };
        let needle = &self.value;
        if self.rule.field == Field::Directory {
            return s == needle
                || s.strip_prefix(needle)
                    .is_some_and(|r| r.starts_with(['/', '\\']) || needle == "/");
        }
        if self.rule.field == Field::Type && needle == "public.image" && is_image(s) {
            return true;
        }
        match self.rule.op {
            Match::Contains => s.contains(needle),
            Match::Equals => s == needle,
            Match::Prefix => s.starts_with(needle),
            Match::Regex | Match::Glob => false,
        }
    }
    fn header_matches(&self, h: &Header) -> bool {
        match self.rule.field {
            Field::Type => h.types.iter().any(|s| self.test(s)),
            Field::App => self.test(&h.source) || self.test(&h.app),
            _ => false,
        }
    }
    pub fn matches(&self, data: &Facts<'_>, when: &Calendar) -> bool {
        match self.rule.field {
            Field::App => self.test(data.app) || self.test(data.source),
            Field::Type => data.types.iter().any(|s| self.test(s)),
            Field::Text => self.test(data.text),
            Field::Title => self.test(data.title),
            Field::Kind => {
                self.test(data.kind.key()) || (data.kind == Kind::Rich && self.value == "text")
            }
            Field::FileName => data
                .files
                .iter()
                .any(|p| self.test(p.rsplit(['/', '\\']).next().unwrap_or(p))),
            Field::Extension => data.files.iter().any(|p| {
                Path::new(p)
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| self.test(s))
            }),
            Field::Path | Field::Directory => {
                data.files.iter().any(|p| self.test(p)) || self.test(data.text)
            }
            Field::Date => when.matches(&self.value, data.copied_ms),
        }
    }
}

pub struct Facts<'a> {
    pub kind: Kind,
    pub app: &'a str,
    pub source: &'a str,
    pub text: &'a str,
    pub title: &'a str,
    pub files: &'a [String],
    pub types: &'a [String],
    pub copied_ms: i64,
}

#[derive(Default, PartialEq, Eq)]
pub struct Calendar {
    yesterday: i64,
    today: i64,
    tomorrow: i64,
    week: i64,
    month: i64,
    year: i64,
}
impl Calendar {
    pub fn local(ms: i64) -> Self {
        let t = OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
            .unwrap_or(OffsetDateTime::UNIX_EPOCH);
        Self::for_zone(t, |at| {
            UtcOffset::local_offset_at(at).unwrap_or(UtcOffset::UTC)
        })
    }
    fn for_zone(t: OffsetDateTime, offset_at: impl Fn(OffsetDateTime) -> UtcOffset) -> Self {
        let offset = offset_at(t);
        let date = t.to_offset(offset).date();
        // Resolve each local midnight separately. An offset change can make
        // one civil day 23 or 25 hours long, and can fall earlier in the year.
        let start = |days: i64| {
            let local = date.saturating_add(time::Duration::days(days)).midnight();
            let guess = local.assume_offset(offset);
            let actual = offset_at(guess);
            let candidate = local.assume_offset(actual);
            let boundary = if actual != offset && offset_at(candidate) != actual {
                // The clock skipped midnight. Use the first representable time.
                guess.max(candidate)
            } else {
                candidate
            };
            boundary.unix_timestamp() * 1000
        };
        Self {
            yesterday: start(-1),
            today: start(0),
            tomorrow: start(1),
            week: start(-i64::from(date.weekday().number_days_from_monday())),
            month: start(1 - i64::from(date.day())),
            year: start(1 - i64::from(date.ordinal())),
        }
    }
    fn matches(&self, range: &str, at: i64) -> bool {
        match range {
            "today" => (self.today..self.tomorrow).contains(&at),
            "yesterday" => (self.yesterday..self.today).contains(&at),
            "week" => (self.week..self.tomorrow).contains(&at),
            "month" => (self.month..self.tomorrow).contains(&at),
            "year" => (self.year..self.tomorrow).contains(&at),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Filter {
    pub any: bool,
    pub conditions: Vec<Clause>,
}
impl Filter {
    pub fn compile(&self) -> Result<Matcher> {
        ensure!(self.conditions.len() <= 64, "too many conditions");
        Ok(Matcher {
            any: self.any,
            conditions: self
                .conditions
                .iter()
                .map(Clause::compile)
                .collect::<Result<_>>()?,
        })
    }
}
#[derive(Clone)]
pub struct Matcher {
    any: bool,
    conditions: Vec<Compiled>,
}
impl Matcher {
    pub fn matches(&self, data: &Facts<'_>, when: &Calendar) -> bool {
        if self.any {
            self.conditions.iter().any(|c| c.matches(data, when))
        } else {
            self.conditions.iter().all(|c| c.matches(data, when))
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Exclusion {
    pub enabled: bool,
    pub name: String,
    pub rule: Clause,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Privacy {
    pub skip_blank: bool,
    pub skip_generated: bool,
    pub skip_remote: bool,
    pub plain_excel: bool,
    pub max_bytes: usize,
    pub exclusions: Vec<Exclusion>,
}
impl Default for Privacy {
    fn default() -> Self {
        Self {
            skip_blank: true,
            skip_generated: true,
            skip_remote: false,
            plain_excel: false,
            max_bytes: 32 * 1024 * 1024,
            exclusions: vec![
                Exclusion {
                    enabled: true,
                    name: "Private key".into(),
                    rule: Clause::new(
                        Field::Text,
                        Match::Regex,
                        r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                    ),
                },
                Exclusion {
                    enabled: true,
                    name: "Password managers".into(),
                    rule: Clause::new(
                        Field::App,
                        Match::Regex,
                        r"^(1Password|Bitwarden|KeePassXC|com\.agilebits\..*|com\.1password\..*|com\.bitwarden\..*)$",
                    ),
                },
            ],
        }
    }
}
pub struct Guard {
    prefs: Privacy,
    active: Vec<(String, Compiled)>,
    dated: bool,
}
impl Privacy {
    /// Only a complete rule document may replace the current policy. In
    /// particular a history backup must not silently reset it to defaults.
    pub fn read_rules(path: &Path) -> Result<Self> {
        use std::io::Read;
        const LIMIT: u64 = 8 * 1024 * 1024;
        let file = std::fs::File::open(path)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file() && meta.len() <= LIMIT, "invalid rule file");
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT as usize, "invalid rule file");
        #[derive(Deserialize)]
        struct Document {
            exclusions: Vec<Exclusion>,
            #[serde(flatten)]
            options: Privacy,
        }
        let Document {
            exclusions,
            mut options,
        } = serde_json::from_slice(&bytes)?;
        options.exclusions = exclusions;
        options.check_rule_values()?;
        options.compile()?;
        Ok(options)
    }
    pub(crate) fn check_rule_values(&self) -> Result<()> {
        ensure!(
            !self
                .exclusions
                .iter()
                .any(|e| contains_recovery_key(&e.name) || contains_recovery_key(&e.rule.value)),
            "blocked by privacy rules"
        );
        Ok(())
    }
    pub fn rule_document(&self) -> Result<Vec<u8>> {
        self.check_rule_values()?;
        Ok(serde_json::to_vec_pretty(self)?)
    }
    pub fn compile(&self) -> Result<Guard> {
        ensure!(self.exclusions.len() <= 256, "too many rules");
        ensure!(self.max_bytes <= crate::MAX_CAPTURE, "invalid size limit");
        let mut active = Vec::new();
        for e in &self.exclusions {
            ensure!(e.name.len() <= 256, "rule name too long");
            let c = e.rule.compile()?;
            if e.enabled {
                active.push((e.name.clone(), c))
            }
        }
        Ok(Guard {
            prefs: self.clone(),
            dated: active.iter().any(|(_, c)| c.rule.field == Field::Date),
            active,
        })
    }
}
// A second app can strip private markers and keep the original bytes in
// another format. Check all advertised and stored representations, including
// non-UTF-8 data, without decoding or copying an attachment.
fn recovery_bytes(bytes: &[u8]) -> bool {
    const PREFIX: &[u8] = b"tap2v-cloud:";
    const WIDE: [u8; 2 * PREFIX.len()] = {
        let mut wide = [0; 2 * PREFIX.len()];
        let mut i = 0;
        while i < PREFIX.len() {
            wide[i * 2] = PREFIX[i];
            i += 1;
        }
        wide
    };
    const LEN: usize = 43;
    let symbol = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    if bytes.len() < PREFIX.len() + LEN {
        return false;
    }
    if memchr::memmem::find_iter(bytes, PREFIX).any(|pos| {
        let start = pos + PREFIX.len();
        bytes
            .get(start..start + LEN)
            .is_some_and(|s| s.iter().copied().all(symbol))
    }) {
        return true;
    }
    // For either byte order the low bytes of this ASCII token are separated
    // by a single zero. The last symbol can be the very last byte (UTF-16BE).
    let span = 2 * LEN - 1;
    bytes.len() >= WIDE.len() + span
        && memchr::memmem::find_iter(bytes, &WIDE).any(|pos| {
            let start = pos + WIDE.len();
            bytes.get(start..start + span).is_some_and(|s| {
                s.iter()
                    .enumerate()
                    .all(|(i, &b)| if i % 2 == 0 { symbol(b) } else { b == 0 })
            })
        })
}

pub(crate) fn contains_recovery_key(value: &str) -> bool {
    recovery_bytes(value.as_bytes())
}

impl Capture {
    pub(crate) fn has_recovery_key(&self, title: &str) -> bool {
        contains_recovery_key(title)
            || contains_recovery_key(&self.source)
            || contains_recovery_key(&self.app)
            || self.items.iter().any(|item| {
                contains_recovery_key(&item.text)
                    || item.files.iter().any(|p| contains_recovery_key(p))
                    || item
                        .formats
                        .iter()
                        .any(|f| contains_recovery_key(&f.uti) || recovery_bytes(&f.data))
            })
    }
}

impl crate::List {
    pub(crate) fn has_recovery_key(&self) -> bool {
        contains_recovery_key(&self.name)
            || self.filter.as_ref().is_some_and(|f| {
                f.conditions
                    .iter()
                    .any(|clause| contains_recovery_key(&clause.value))
            })
    }
}
impl Guard {
    /// A data_version bump can mean a new clip or a cursor write. Compare
    /// the entire policy read in this transaction before reusing matchers.
    pub(crate) fn update_policy(&mut self, current: Privacy) -> Result<()> {
        if self.prefs != current {
            *self = current.compile()?;
        }
        Ok(())
    }

    pub(crate) fn reduce_excel(&self, c: &Capture) -> bool {
        self.prefs.plain_excel
            && (c.source.eq_ignore_ascii_case("com.microsoft.Excel")
                || c.source
                    .rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("excel.exe"))
                || c.app.eq_ignore_ascii_case("Microsoft Excel"))
            && c.size() > 100 * 1024
            && c.items
                .iter()
                .all(|item| !item.text.is_empty() && item.files.is_empty())
    }
    /// Check the advertised types before asking the provider to read any bytes.
    pub fn header_reason(&self, h: &Header) -> Option<&str> {
        if contains_recovery_key(&h.app) || contains_recovery_key(&h.source) {
            return Some("private");
        }
        for t in &h.types {
            if contains_recovery_key(t) {
                return Some("private");
            }
            // Some providers canonicalize UTI casing. Keep policy markers
            // effective across representation changes and platform bridges.
            if [
                "org.nspasteboard.ConcealedType",
                "org.nspasteboard.TransientType",
                "de.petermaurer.TransientPasteboardType",
                "com.agilebits.onepassword",
                "android.content.extra.IS_SENSITIVE",
                "app.tap2v.private",
            ]
            .iter()
            .any(|marker| t.eq_ignore_ascii_case(marker))
            {
                return Some("private");
            }
            if self.prefs.skip_generated
                && t.eq_ignore_ascii_case("org.nspasteboard.AutoGeneratedType")
            {
                return Some("generated");
            }
            if self.prefs.skip_remote && t.eq_ignore_ascii_case("com.apple.is-remote-clipboard") {
                return Some("remote");
            }
        }
        self.active
            .iter()
            .find(|(_, c)| c.header_matches(h))
            .map(|(n, _)| n.as_str())
    }
    pub fn reason(&self, clip: &Capture) -> Option<&str> {
        self.record_reason(clip, "", crate::now_ms())
    }
    pub fn record_reason(&self, clip: &Capture, title: &str, copied_ms: i64) -> Option<&str> {
        if let Some(r) = self.header_reason(&clip.header()) {
            return Some(r);
        }
        if self.prefs.max_bytes != 0 && clip.size() > self.prefs.max_bytes {
            return Some("size");
        }
        if self.prefs.skip_blank
            && clip.items.iter().all(|i| {
                i.text.trim().is_empty()
                    && i.files.is_empty()
                    && !i.formats.iter().any(|f| {
                        is_image(&f.uti) || f.uti == "com.adobe.pdf" || i.kind() == Kind::Data
                    })
            })
        {
            return Some("blank");
        }
        if clip.has_recovery_key(title) {
            return Some("private");
        }
        let calendar = if self.dated {
            Calendar::local(crate::now_ms())
        } else {
            Calendar::default()
        };
        for item in &clip.items {
            let types: Vec<_> = item.formats.iter().map(|r| r.uti.clone()).collect();
            let facts = Facts {
                app: &clip.app,
                source: &clip.source,
                kind: item.kind(),
                text: &item.text,
                title,
                files: &item.files,
                types: &types,
                copied_ms,
            };
            if let Some((name, _)) = self
                .active
                .iter()
                .find(|(_, c)| c.matches(&facts, &calendar))
            {
                return Some(name);
            }
        }
        None
    }
}

#[cfg(test)]
#[test]
fn unchanged_policy_reuses_patterns_and_invalid_update_keeps_protections() -> Result<()> {
    let mut prefs = Privacy::default();
    let mut guard = prefs.compile()?;
    assert!(!guard.active.is_empty());
    let patterns = guard.active.as_ptr();
    guard.update_policy(prefs.clone())?;
    assert_eq!(patterns, guard.active.as_ptr());
    prefs.exclusions.push(Exclusion {
        name: "temporary".into(),
        enabled: true,
        rule: Clause::new(Field::Text, Match::Regex, "^hold-[0-9]+$"),
    });
    guard.update_policy(prefs.clone())?;
    let event = Capture::text("hold-42");
    assert_eq!(guard.reason(&event), Some("temporary"));
    prefs.exclusions.last_mut().unwrap().rule.value = "(".into();
    assert!(guard.update_policy(prefs).is_err());
    assert_eq!(guard.reason(&event), Some("temporary"));
    guard.update_policy(Privacy::default())?;
    assert_eq!(guard.reason(&event), None);
    Ok(())
}

#[cfg(test)]
mod dates {
    use super::*;
    #[test]
    fn calendar_uses_local_midnights_across_offset_changes() {
        let day = time::Date::from_calendar_date(2026, time::Month::March, 15)
            .unwrap()
            .midnight()
            .assume_utc();
        let hour = time::Duration::hours(1);
        let later = UtcOffset::from_hms(1, 0, 0).unwrap();
        for (before, after, hours) in [(UtcOffset::UTC, later, 23), (later, UtcOffset::UTC, 25)] {
            let zone = |at| if at < day + 2 * hour { before } else { after };
            let today = Calendar::for_zone(day + 10 * hour, zone);
            assert_eq!(today.tomorrow - today.today, hours * 3_600_000);
            assert!(today.matches("today", today.tomorrow - 1));
            assert!(!today.matches("today", today.tomorrow));
            let next = Calendar::for_zone(day + 32 * hour, zone);
            assert!(next.matches("yesterday", today.today));
            assert!(!next.matches("yesterday", today.today - 1));
            assert!(!next.matches("yesterday", today.tomorrow));
            assert_eq!(today.year, next.year);
            assert_eq!(today.month, next.month);
        }
    }
}
