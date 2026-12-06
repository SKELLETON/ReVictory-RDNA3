//! The pipelines draws and dispatches asked for, kept across runs
//! (ReVictory): `used-pipelines.txt` beside the list of the title's
//! creations, one key (`make::key_of`) a line, with the run that last drew
//! with it (`<key>\t<run>`; a key alone, of earlier builds, is run 0).
//!
//! At a start after the first, every listed pipeline is made from its blob
//! and, nothing having asked for it yet, released (`make::Pending::make`):
//! the first draw with it makes it again on the drawing thread, which waits.
//! Entering the world asks for thousands at once (its materials are mesh
//! pipelines), and a run showed the title's recording thread in
//! `make::ready` behind them: hitches of 0.3 to 3.9 s through its first
//! minutes. The pipelines named here are made and kept instead, so their
//! first draw finds them made; the rest are released as before, which keeps
//! the memory larp's release saves for the pipelines no session draws with.
//!
//! A pipeline no run drew with for [`KEEP_RUNS`] runs leaves the list
//! (`LARP_USED_PIPELINES_KEEP_RUNS` sets how many; `0`: none leaves) (the
//! list only grew before: every place ever visited was made and kept at
//! every start, the start's time and memory growing with it). Its next draw
//! makes it once and lists it again.
//!
//! The asking thread only notes a key ([`note`]); the file is appended to
//! by whoever saves the list (`super::blobs::save_created`), and written
//! anew, without the pipelines left out, at the start ([`listed`]).

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Mutex;

const FILE: &str = "used-pipelines.txt";

/// Runs a listed pipeline stays listed without being drawn with.
const KEEP_RUNS: u64 = 10;

#[derive(Default)]
struct Used {
    /// This run's number (one past the newest in the file).
    run: u64,
    /// Drawn with this run.
    drawn: HashSet<String>,
    /// Drawn with since the last save.
    fresh: Vec<String>,
}

static USED: Mutex<Option<Used>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Used) -> T) -> T {
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    f(used.get_or_insert_with(Used::default))
}

/// A draw or dispatch asked for the pipeline of `key` for the first time.
pub(crate) fn note(key: &str) {
    if super::blobs::dir().is_none() {
        return;
    }
    with(|u| {
        if u.drawn.insert(key.to_owned()) {
            u.fresh.push(key.to_owned());
        }
    });
}

///// Held over every read and write of the file ([`listed`]'s rewrite,
/// [`save`]'s append): an append between the rewrite's read and its rename
/// would be lost. Apart from [`USED`], which draws take ([`note`]).
static FILE_LOCK: Mutex<()> = Mutex::new(());

/// The keys earlier runs drew with, within the last [`keep_runs`] (read
/// once, at the start's queueing); the file is written anew with them only.
pub(crate) fn listed() -> HashSet<String> {
    let Some(dir) = super::blobs::dir() else {
        return HashSet::new();
    };
    let path = dir.join(FILE);
    let _file = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
    let last = parse(&text);
    let runs = keep_runs();
    let (run, kept) = keep(&last, runs);
    with(|u| u.run = run);
    let dropped = last.len() - kept.len();
    // Also when it holds a key twice: each run appends the ones it drew.
    if lines > kept.len() {
        // Written beside it and renamed over it: a run stopped halfway
        // leaves the old list, not half of one.
        let text: String = kept.iter().map(|(k, r)| format!("{k}\t{r}\n")).collect();
        let fresh = path.with_extension("txt.new");
        match std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, &path)) {
            Ok(()) if dropped > 0 => tracing::info!(
                kept = kept.len(),
                dropped,
                runs,
                "pipelines drawn with: those no run drew with lately left the list (LARP_USED_PIPELINES_KEEP_RUNS)"
            ),
            Ok(()) => {}
            Err(e) => tracing::warn!(error = %e, "pipelines drawn with: the list was not shortened"),
        }
    }
    kept.into_keys().collect()
}

/// Runs a listed pipeline stays listed without being drawn with
/// (`LARP_USED_PIPELINES_KEEP_RUNS`, default [`KEEP_RUNS`]; `0`: all stay).
fn keep_runs() -> u64 {
    std::env::var("LARP_USED_PIPELINES_KEEP_RUNS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(KEEP_RUNS)
}

/// The keys in the file's text with the run that last drew with each: one
/// a line, blank lines skipped; a key alone is run 0.
fn parse(text: &str) -> HashMap<String, u64> {
    let mut keys = HashMap::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (key, run) = match line.split_once('\t') {
            Some((k, r)) => (k.trim(), r.trim().parse().unwrap_or(0)),
            None => (line, 0),
        };
        let at = keys.entry(key.to_owned()).or_insert(run);
        *at = (*at).max(run);
    }
    keys
}

/// This run's number, and the keys drawn with in the last `runs` (`0`:
/// all of them).
fn keep(last: &HashMap<String, u64>, runs: u64) -> (u64, HashMap<String, u64>) {
    let run = last.values().copied().max().unwrap_or(0) + 1;
    let kept = last
        .iter()
        .filter(|(_, r)| runs == 0 || run - **r <= runs)
        .map(|(k, r)| (k.clone(), *r))
        .collect();
    (run, kept)
}

/// Whether keys noted since the last save wait for one (and can have it:
/// not before [`listed`] numbered this run).
pub(crate) fn waiting() -> bool {
    with(|u| u.run != 0 && !u.fresh.is_empty())
}

/// Appends the keys noted since the last save, with this run's number;
/// none before [`listed`] numbered the run (they would be written as an
/// old run's, and left out of the list at once).
pub(crate) fn save() {
    let Some(dir) = super::blobs::dir() else {
        return;
    };
    let _file = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((fresh, run)) = with(|u| (u.run != 0).then(|| (std::mem::take(&mut u.fresh), u.run))) else {
        return;
    };
    if fresh.is_empty() {
        return;
    }
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(FILE))
        .and_then(|mut file| {
            file.write_all(
                fresh
                    .iter()
                    .map(|k| format!("{k}\t{run}\n"))
                    .collect::<String>()
                    .as_bytes(),
            )
        });
    match written {
        Ok(()) => tracing::debug!(new = fresh.len(), "pipelines drawn with: listed for the next start"),
        Err(e) => {
            tracing::warn!(error = %e, "pipelines drawn with: not saved");
            with(|u| u.fresh.extend(fresh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_a_key_a_line_with_its_run() {
        let keys = parse("abc\n\n  def\t4  \nabc\t2\nabc\t1\n");
        assert_eq!(keys.len(), 2);
        assert_eq!(keys["abc"], 2);
        assert_eq!(keys["def"], 4);
    }

    #[test]
    fn a_pipeline_not_drawn_for_keep_runs_leaves_the_list() {
        // Keys of earlier builds (run 0) stay until ten runs pass.
        let (run, kept) = keep(&parse("old\n"), KEEP_RUNS);
        assert_eq!((run, kept.len()), (1, 1));
        let last = parse(&format!("old\nlate\t{KEEP_RUNS}\nnew\t{}\n", KEEP_RUNS + 1));
        let (run, kept) = keep(&last, KEEP_RUNS);
        assert_eq!(run, KEEP_RUNS + 2);
        assert!(!kept.contains_key("old"));
        assert!(kept.contains_key("late") && kept.contains_key("new"));
        assert_eq!(keep(&HashMap::new(), KEEP_RUNS).0, 1);
        // 0: every key stays.
        assert_eq!(keep(&last, 0).1.len(), 3);
    }
}
