//! Benchmark live policy checks across separate writer and index connections.
#[path = "../tests/fixtures/mixed.rs"]
mod mixed;
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::time::Instant;
use tap2v_core::{Capture, Clause, Exclusion, Field, Library, Match, Privacy, now_ms};
use tempfile::tempdir;
fn main() -> Result<()> {
    let mut out = vec![];
    for size in [10_000, 100_000] {
        let dir = tempdir()?;
        let mut ui = Library::open(dir.path())?;
        let t = now_ms();
        for i in 0..size {
            ui.capture(mixed::sample(i), t + i as i64)?;
        }
        ensure!(ui.index.all().len() == size);
        let mut writer = Library::replica(dir.path())?;
        // Use one store per scale. Later groups include earlier groups' writes.
        for n in [2_usize, 32, 256] {
            let mut prefs = Privacy::default();
            for k in 2..n {
                let pattern = format!(
                    r"^(?:confidential|internal)[. ](?:draft|project|report)-{k}[-_][A-Za-z0-9]{{2,8}}$"
                );
                prefs.exclusions.push(Exclusion {
                    name: format!("Rule {k}"),
                    enabled: true,
                    rule: Clause::new(Field::Text, Match::Regex, pattern),
                });
            }
            ensure!(prefs.exclusions.len() == n);
            ui.set_privacy(&prefs)?;
            if n > 2 {
                ensure!(
                    writer
                        .capture(Capture::text("internal draft-2-memo"), t)?
                        .is_none()
                );
            }
            let mut read = vec![];
            let mut save = vec![];
            let mut total = vec![];
            for i in 0..1000 {
                let clip = Capture::text(format!("{n:03}-{i:04}{}", "x".repeat(1016)));
                ensure!(clip.size() == 1024);
                let start = Instant::now();
                let id = writer
                    .capture(clip, t + size as i64 + (n * 1000 + i) as i64)?
                    .context("permitted clip was blocked")?;
                let commit = Instant::now();
                ensure!(ui.reload_if_needed()?);
                let end = Instant::now();
                ensure!(ui.index.all().first().is_some_and(|row| row.id == id));
                total.push((end - start).as_secs_f64() * 1000.);
                save.push((commit - start).as_secs_f64() * 1000.);
                read.push((end - commit).as_secs_f64() * 1000.);
            }
            eprintln!("{size} {n} completed");
            out.push(json!({"size":size,"rules":n,"save":save,"index":read,"total":total}));
        }
    }
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}
