use crate::{Calendar, Capture, Facts, Field, Filter, Kind, Match, Matcher};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct List {
    pub id: String,
    pub name: String,
    pub rank: i64,
    pub filter: Option<Filter>,
    pub members: Vec<String>,
}
impl List {
    pub fn new(name: &str, rank: i64, filter: Option<Filter>) -> Result<Self> {
        let list = Self {
            id: crate::random_id()?,
            name: name.trim().into(),
            rank,
            filter,
            members: Vec::new(),
        };
        list.validate()?;
        Ok(list)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            crate::valid_id(&self.id) && !self.name.trim().is_empty() && self.name.len() <= 256,
            "invalid list"
        );
        ensure!(
            self.members.len() <= 1_000_000 && self.members.iter().all(|id| crate::valid_id(id)),
            "invalid member"
        );
        ensure!(
            self.members.iter().collect::<HashSet<_>>().len() == self.members.len(),
            "duplicate member"
        );
        if let Some(f) = &self.filter {
            ensure!(
                self.members.is_empty() && !f.conditions.is_empty(),
                "invalid smart list"
            );
            f.compile()?;
        }
        Ok(())
    }
    pub fn add(&mut self, ids: impl IntoIterator<Item = String>) -> Result<()> {
        ensure!(self.filter.is_none(), "smart list is read-only");
        let mut seen: HashSet<String> = self.members.iter().cloned().collect();
        self.members
            .extend(ids.into_iter().filter(|id| seen.insert(id.clone())));
        Ok(())
    }
    pub fn move_before(&mut self, id: &str, target: &str) -> bool {
        if id == target || !self.members.iter().any(|i| i == target) {
            return false;
        }
        let Some(start) = self.members.iter().position(|i| i == id) else {
            return false;
        };
        let value = self.members.remove(start);
        let end = self
            .members
            .iter()
            .position(|i| i == target)
            .unwrap_or(self.members.len());
        self.members.insert(end, value);
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub copied_ms: i64,
    pub app: String,
    pub source: String,
    pub text: String,
    pub files: Vec<String>,
    pub kind: Kind,
    pub types: Vec<String>,
    pub bytes: usize,
    pub count: usize,
    #[serde(skip)]
    normalized: String,
    #[serde(skip)]
    unrecognized_hex: bool,
    // Lamport order disambiguates multiple captures in one millisecond.
    #[serde(skip)]
    pub(crate) order: i64,
}
impl Summary {
    pub fn of(id: String, title: String, copied_ms: i64, clip: &Capture) -> Self {
        let mut value = Self {
            id,
            title,
            copied_ms,
            app: clip.app.clone(),
            source: clip.source.clone(),
            text: clip.label(),
            files: clip
                .items
                .iter()
                .flat_map(|x| x.files.iter().cloned())
                .collect(),
            kind: clip.kind(),
            types: clip.types(),
            bytes: clip.size(),
            count: clip.items.len(),
            normalized: String::new(),
            unrecognized_hex: false,
            order: 0,
        };
        value.prepare();
        value
    }
    pub(crate) fn prepare(&mut self) {
        self.normalized = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.text,
            self.title,
            self.app,
            self.source,
            self.files.join("\n")
        )
        .to_lowercase();
    }
    // Classification is a local viewing preference. Keep the stored summary,
    // synced payload, privacy checks and native color representations intact.
    pub(crate) fn display_hex(&mut self, enabled: bool) {
        if enabled && self.unrecognized_hex {
            self.kind = Kind::Color;
            self.unrecognized_hex = false;
        } else if !enabled
            && self.kind == Kind::Color
            && !self
                .types
                .iter()
                .any(|u| u == "com.apple.cocoa.pasteboard.color")
        {
            self.unrecognized_hex = true;
            self.kind = if self.types.iter().any(|u| crate::clip::is_rich(u)) {
                Kind::Rich
            } else {
                Kind::Text
            };
        }
    }
    pub fn facts(&self) -> Facts<'_> {
        Facts {
            app: &self.app,
            source: &self.source,
            kind: self.kind,
            title: &self.title,
            text: &self.text,
            files: &self.files,
            types: &self.types,
            copied_ms: self.copied_ms,
        }
    }
}

// Reject impossible rows with a cache-friendly bit mask. A collision only
// increases the number of full substring checks, never the set of results.
fn signature(s: &str) -> u64 {
    s.as_bytes().windows(3).fold(0, |bits, w| {
        let value = u32::from_le_bytes([w[0], w[1], w[2], 0]);
        bits | (1u64 << (value.wrapping_mul(0x9e3779b1) >> 26))
    })
}

// Cache membership for just the last smart list. Each flag follows the
// corresponding search signature. A row skipped by a text query stays
// undecided, so clearing the query can reveal it without stale exclusions.
struct SmartMatches {
    filter: Filter,
    calendar: Calendar,
    matcher: Matcher,
    rows: Vec<Option<bool>>,
    first_scan: bool,
}

impl SmartMatches {
    fn prepare_full_scan(&mut self, rows: &[Arc<Summary>]) {
        // Only a cold, broad match over a large set benefits from splitting
        // the scan. All workers borrow immutable rows. The caller keeps order.
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4);
        if workers < 2 {
            return;
        }
        let calendar = &self.calendar;
        let count = rows.len().div_ceil(workers);
        let fill = |matcher: &Matcher, slice: &[Arc<Summary>], bits: &mut [Option<bool>]| {
            for (row, hit) in slice.iter().zip(bits) {
                hit.get_or_insert_with(|| matcher.matches(&row.facts(), calendar));
            }
        };
        std::thread::scope(|scope| {
            let mut chunks = rows.chunks(count).zip(self.rows.chunks_mut(count));
            let Some((first, hits)) = chunks.next() else {
                return;
            };
            for (slice, bits) in chunks {
                // A per-worker regex clone gives each worker its own scratch space.
                let matcher = self.matcher.clone();
                // If thread resources are exhausted, the remaining unknown bits
                // will be evaluated normally by the caller.
                let _ = std::thread::Builder::new()
                    .spawn_scoped(scope, move || fill(&matcher, slice, bits));
            }
            fill(&self.matcher, first, hits);
        });
    }
}

#[derive(Default)]
pub struct Index {
    hex_as_text: bool,
    smart: Mutex<Option<SmartMatches>>,
    signatures: Vec<u64>,
    ordered: Vec<Arc<Summary>>,
    by_id: HashMap<String, Arc<Summary>>,
    pub lists: Vec<List>,
}
impl Index {
    fn smart_mut(&mut self) -> &mut Option<SmartMatches> {
        self.smart.get_mut().unwrap_or_else(|e| e.into_inner())
    }

    pub fn all(&self) -> &[Arc<Summary>] {
        &self.ordered
    }
    pub fn get(&self, id: &str) -> Option<&Arc<Summary>> {
        self.by_id.get(id)
    }
    pub fn list(&self, id: &str) -> Option<&List> {
        self.lists.iter().find(|x| x.id == id)
    }
    pub fn recognize_hex(&mut self, enabled: bool) {
        if self.hex_as_text != enabled {
            return;
        }
        self.hex_as_text = !enabled;
        *self.smart_mut() = None;
        for row in &mut self.ordered {
            if row.kind == Kind::Color || row.unrecognized_hex {
                let mut value = (**row).clone();
                value.display_hex(enabled);
                *row = Arc::new(value);
                self.by_id.insert(row.id.clone(), row.clone());
            }
        }
    }
    pub(crate) fn insert(&mut self, mut row: Summary) {
        row.display_hex(!self.hex_as_text);
        let row = Arc::new(row);
        if let Some(previous) = self.by_id.insert(row.id.clone(), row.clone()) {
            self.remove_ordered(&previous);
        }
        let at = self.ordered.partition_point(|prev| {
            (prev.copied_ms, prev.order, &prev.id) > (row.copied_ms, row.order, &row.id)
        });
        if let Some(saved) = self.smart_mut() {
            saved.rows.insert(at, None);
        }
        self.signatures.insert(at, signature(&row.normalized));
        self.ordered.insert(at, row);
    }
    fn remove_ordered(&mut self, row: &Summary) {
        let at = self.ordered.partition_point(|prev| {
            (prev.copied_ms, prev.order, &prev.id) > (row.copied_ms, row.order, &row.id)
        });
        if self.ordered.get(at).is_some_and(|r| r.id == row.id) {
            self.ordered.remove(at);
            self.signatures.remove(at);
            if let Some(saved) = self.smart_mut() {
                saved.rows.remove(at);
            }
        }
    }
    pub(crate) fn remove(&mut self, id: &str) {
        if let Some(prev) = self.by_id.remove(id) {
            self.remove_ordered(&prev);
        } else if self.list(id).is_some() {
            self.lists.retain(|l| l.id != id);
            *self.smart_mut() = None;
        }
    }
    pub(crate) fn upsert_list(&mut self, list: List) {
        *self.smart_mut() = None;
        self.lists.retain(|l| l.id != list.id);
        self.lists.push(list);
        self.lists
            .sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.id.cmp(&b.id)));
    }
    pub fn search(
        &self,
        list_id: Option<&str>,
        query: &str,
        now: i64,
    ) -> Result<Vec<Arc<Summary>>> {
        let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mask = terms.iter().fold(0, |m, t| m | signature(t));
        let matches = |row: &Summary| terms.iter().all(|word| row.normalized.contains(word));
        let mut rows = Vec::new();
        if let Some(id) = list_id {
            let Some(list) = self.list(id) else {
                return Ok(rows);
            };
            if let Some(filter) = &list.filter {
                let calendar = if filter.conditions.iter().any(|c| c.field == Field::Date) {
                    Calendar::local(now)
                } else {
                    Calendar::default()
                };
                let mut cache = self.smart.lock().unwrap_or_else(|e| e.into_inner());
                let saved = match cache.as_mut() {
                    Some(saved) if saved.filter == *filter && saved.calendar == calendar => saved,
                    _ => cache.insert(SmartMatches {
                        filter: filter.clone(),
                        matcher: filter.compile()?,
                        calendar,
                        rows: vec![None; self.ordered.len()],
                        first_scan: true,
                    }),
                };
                debug_assert_eq!(saved.rows.len(), self.ordered.len());
                if terms.is_empty() && saved.first_scan {
                    saved.first_scan = false;
                    if self.ordered.len() >= 16_384
                        && filter
                            .conditions
                            .iter()
                            .any(|c| matches!(c.op, Match::Regex | Match::Glob))
                    {
                        saved.prepare_full_scan(&self.ordered);
                    }
                }
                for ((row, sig), hit) in self
                    .ordered
                    .iter()
                    .zip(&self.signatures)
                    .zip(&mut saved.rows)
                {
                    if sig & mask == mask
                        && *hit != Some(false)
                        && matches(row)
                        && *hit.get_or_insert_with(|| {
                            saved.matcher.matches(&row.facts(), &saved.calendar)
                        })
                    {
                        rows.push(row.clone());
                    }
                }
            } else {
                rows.extend(
                    list.members
                        .iter()
                        .filter_map(|id| self.get(id))
                        .filter(|row| matches(row))
                        .cloned(),
                );
            }
        } else if terms.is_empty() {
            rows.clone_from(&self.ordered);
        } else {
            for (row, sig) in self.ordered.iter().zip(&self.signatures) {
                if sig & mask == mask && matches(row) {
                    rows.push(row.clone());
                }
            }
        }
        Ok(rows)
    }
    pub fn expired(&self, before_ms: i64) -> Vec<String> {
        let keep: HashSet<&str> = self
            .lists
            .iter()
            .filter(|l| l.filter.is_none())
            .flat_map(|l| l.members.iter().map(String::as_str))
            .collect();
        self.ordered
            .iter()
            .filter(|r| r.copied_ms < before_ms && !keep.contains(r.id.as_str()))
            .map(|r| r.id.clone())
            .collect()
    }
}

#[cfg(test)]
#[test]
fn broad_regex_scan_preserves_order_and_rechecks_replaced_rows() -> Result<()> {
    use crate::Clause;

    let mut index = Index::default();
    let list = List::new(
        "Tags",
        0,
        Some(Filter {
            any: false,
            conditions: vec![Clause::new(Field::Text, Match::Regex, r"^编号 [0-9]+[57]$")],
        }),
    )?;
    index.upsert_list(list.clone());
    // Uneven chunks, ordered by decreasing timestamp. A narrower search has
    // already filled a few flags when the full list is first requested.
    for i in (10_000..26_391).rev() {
        index.insert(Summary::of(
            i.to_string(),
            String::new(),
            i,
            &Capture::text(format!("编号 {i}")),
        ));
    }
    let selected = Some(list.id.as_str());
    assert_eq!(index.search(selected, "编号 14567", 0)?.len(), 1);
    let expected = (10_000..26_391)
        .rev()
        .filter(|i| matches!(i % 10, 5 | 7))
        .collect::<Vec<_>>();
    for _ in 0..2 {
        let all = index.search(selected, "", 0)?;
        assert!(all.iter().map(|r| r.copied_ms).eq(expected.iter().copied()));
    }
    index.insert(Summary::of(
        "14567".into(),
        String::new(),
        30_000,
        &Capture::text("已更改"),
    ));
    index.remove("10005");
    let left = index.search(selected, "", 0)?;
    assert!(
        left.iter()
            .map(|r| r.copied_ms)
            .eq(expected.into_iter().filter(|i| !matches!(i, 14567 | 10005)))
    );
    Ok(())
}
