//! Restore one record at a time, in a single transaction. A backup may be much
//! larger than the memory limit of a phone, even with small individual clips.
use super::*;
use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::fmt;

struct Backup<'a>(&'a mut dyn FnMut(Change) -> Result<()>);
struct Records<'a>(&'a mut dyn FnMut(Change) -> Result<()>);

impl<'de> Visitor<'de> for Backup<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Tap2V backup")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<(), M::Error> {
        let (mut schema, mut records) = (false, false);
        while let Some(key) = fields.next_key::<String>()? {
            match key.as_str() {
                "schema" => {
                    if schema {
                        return Err(M::Error::duplicate_field("schema"));
                    }
                    if fields.next_value::<i64>()? != SCHEMA {
                        return Err(M::Error::custom("unsupported backup"));
                    }
                    schema = true;
                }
                "records" => {
                    if records {
                        return Err(M::Error::duplicate_field("records"));
                    }
                    fields.next_value_seed(Records(self.0))?;
                    records = true;
                }
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        if !schema {
            return Err(M::Error::missing_field("schema"));
        }
        if !records {
            return Err(M::Error::missing_field("records"));
        }
        Ok(())
    }
}
impl<'de> DeserializeSeed<'de> for Records<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Records<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of history records")
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut entries: S) -> Result<(), S::Error> {
        while let Some(change) = entries.next_element::<Change>()? {
            (self.0)(change).map_err(|_| S::Error::custom("invalid history record"))?;
        }
        Ok(())
    }
}

impl Library {
    pub fn import(&mut self, path: &Path) -> Result<usize> {
        let file = fs::File::open(path)?;
        ensure!(file.metadata()?.is_file(), "choose a regular file");
        let mut decoder =
            serde_json::Deserializer::from_reader(BufReader::with_capacity(65536, file));
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let guard = setting::<Privacy>(&tx, "privacy")?
            .unwrap_or_default()
            .compile()?;
        let base = clock(&tx)?;
        let mut count = 0;
        let mut seen = HashSet::new();
        let mut insert = |change: Change| -> Result<()> {
            if matches!(change.content, Content::Deleted)
                || !valid_content(&change.id, &change.content, &guard)?
            {
                return Ok(());
            }
            ensure!(seen.insert(change.id.clone()), "duplicate id in backup");
            let version = Version {
                clock: base + count as i64,
                device: self.device.clone(),
            };
            put(&tx, &self.root, &change.id, &version, &change.content)?;
            count += 1;
            Ok(())
        };
        let result = decoder
            .deserialize_map(Backup(&mut insert))
            .and_then(|_| decoder.end());
        if result.is_err() {
            tx.rollback()?;
            // A rolled-back SQLite transaction may have created external blobs.
            // Cleanup runs with the writer lock and preserves all referenced files.
            let _ = self.collect_blobs();
            anyhow::bail!("invalid Tap2V backup");
        }
        tx.commit()?;
        self.checkpoints.written(count);
        if self.indexed && count > 0 {
            self.reload()?;
        }
        Ok(count)
    }
}
