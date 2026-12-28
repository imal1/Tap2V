//! Smart lists and interactive search with the mixed clipboard fixtures.
#[path = "../tests/fixtures/mixed.rs"]
mod mixed;
use anyhow::{Result, ensure};
use serde_json::json;
use std::time::Instant;
use tap2v_core::{Clause, Field, Filter, Library, List, Match, now_ms};
use tempfile::tempdir;
fn main() -> Result<()> {
    let mut out = Vec::new();
    for size in [10_000, 100_000] {
        let tmp = tempdir()?;
        let mut db = Library::open(tmp.path())?;
        let now = now_ms();
        for i in 0..size {
            db.capture(mixed::sample(i), now + i as i64)?;
        }
        ensure!(db.index.all().len() == size);
        let words = List::new(
            "Texts",
            0,
            Some(Filter {
                any: false,
                conditions: vec![Clause::new(Field::Kind, Match::Equals, "text")],
            }),
        )?;
        let smart = List::new(
            "Releases",
            1,
            Some(Filter {
                any: false,
                conditions: vec![
                    Clause::new(Field::App, Match::Prefix, "tap2v"),
                    Clause::new(Field::Text, Match::Regex, r"^项目 [0-9]+ · release #[0-9]+"),
                ],
            }),
        )?;
        db.save_list(words.clone())?;
        db.save_list(smart.clone())?;
        for (name, list, query) in [
            ("global-number", None, "RELEASE #"),
            ("global-broad", None, "项目 RELEASE"),
            ("global-one", None, "项"),
            ("smart-kind", Some(&words), ""),
            ("smart-regex", Some(&smart), ""),
            ("smart-number", Some(&smart), "RELEASE #"),
            ("smart-switch", Some(&smart), ""),
        ] {
            let mut samples = Vec::with_capacity(1000);
            let mut hits = 0;
            eprintln!("{size} {name}");
            for i in 0..1000 {
                let numbered = query.ends_with('#');
                // All numbers use the maximum digit width for the fixture.
                // A numeric prefix can therefore identify at most one entry.
                let index = size / 10 + (i * 97 + 5) % (size * 9 / 10);
                let q = if numbered {
                    format!("{query}{index}")
                } else {
                    query.to_owned()
                };
                // Deliberately replace the active filter before each measured
                // switch. The other list's own time is measured in smart-kind.
                if name == "smart-switch" {
                    let others = db.index.search(Some(&words.id), "", now)?;
                    ensure!(others.len() == size * 6 / 10);
                }
                let start = Instant::now();
                let rows = db.index.search(list.map(|l| l.id.as_str()), &q, now)?;
                samples.push(start.elapsed().as_secs_f64() * 1000.);
                hits += rows.len();
                if numbered {
                    let expected = usize::from(index % 10 >= 5);
                    ensure!(
                        rows.len() == expected,
                        "expected {expected} for {q}, got {}",
                        rows.len()
                    );
                } else {
                    ensure!(
                        rows.len() == size * if name == "smart-kind" { 6 } else { 5 } / 10,
                        "{name} had {}",
                        rows.len()
                    );
                }
            }
            out.push(json!({"size":size,"name":name,"hits":hits,"samples":samples}));
        }
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
