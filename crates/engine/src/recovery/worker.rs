// Modified from upstream by Bluetwinklez (renamed for Lantern); see NOTICE.
use crate::i18n::{Message, tr, tr_format};
use super::{Snapshot, checkpoint_result, discard_entries, load, prepare_dir, write_snapshot};
use crate::{DocState, EngineError, Result, Session};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

enum Work {
    Open(HashSet<u64>, Sender<Vec<DocState>>),
    Save { dirty: Vec<Snapshot>, clean: Vec<u64>, newer_only: bool, result: Sender<Result<usize>> },
    Discard(Option<u64>),
}

pub(crate) struct Worker {
    tx: Sender<(PathBuf, Work)>,
    pending: Arc<AtomicUsize>,
    thread: std::thread::JoinHandle<()>,
}

pub(super) fn worker_error(error: impl std::fmt::Display) -> EngineError {
    EngineError::Other(tr_format(Message::AutoRecoverWorkerStoppedValue, &[&error]))
}

impl Worker {
    fn start() -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<(PathBuf, Work)>();
        let pending = Arc::new(AtomicUsize::new(0));
        let count = pending.clone();
        let thread = std::thread::Builder::new().name("lantern-deck-recovery".into()).spawn(move || {
            let mut revisions: HashMap<PathBuf, HashMap<u64, u64>> = HashMap::new();
            for (dir, work) in rx {
                let known = revisions.entry(dir.clone()).or_default();
                match work {
                    Work::Open(existing, result) => {
                        let _ = result.send(load(&dir, &existing));
                    }
                    Work::Save { dirty, clean, newer_only, result } => {
                        let _ = result.send(checkpoint(&dir, known, &dirty, &clean, newer_only));
                    }
                    Work::Discard(uid) => {
                        discard_entries(&dir, uid);
                        if let Some(uid) = uid {
                            known.remove(&uid);
                        } else {
                            known.clear();
                        }
                    }
                }
                count.fetch_sub(1, Ordering::Release);
            }
        })?;
        Ok(Self { tx, pending, thread })
    }

    fn send(&self, dir: &Path, work: Work) -> Result<()> {
        self.pending.fetch_add(1, Ordering::Relaxed);
        self.tx.send((dir.to_path_buf(), work)).map_err(|error| {
            self.pending.fetch_sub(1, Ordering::Release);
            worker_error(error)
        })
    }

    pub(super) fn open(&self, dir: &Path, existing: HashSet<u64>) -> Result<Receiver<Vec<DocState>>> {
        let (tx, rx) = mpsc::channel();
        self.send(dir, Work::Open(existing, tx))?;
        Ok(rx)
    }

    pub(super) fn save(&self, s: &Session, dir: &Path, newer_only: bool) -> Result<Receiver<Result<usize>>> {
        let mut dirty = Vec::new();
        let mut clean = Vec::new();
        for d in s.documents() {
            if d.is_dirty() {
                dirty.push(Snapshot::from(d));
            } else {
                clean.push(d.uid);
            }
        }
        let (result, rx) = mpsc::channel();
        self.send(dir, Work::Save { dirty, clean, newer_only, result })?;
        Ok(rx)
    }

    pub(crate) fn discard(&self, dir: &Path, uid: Option<u64>) -> Result<()> {
        self.send(dir, Work::Discard(uid))
    }
}

fn checkpoint(dir: &Path, known: &mut HashMap<u64, u64>, dirty: &[Snapshot], clean: &[u64], newer_only: bool) -> Result<usize> {
    let pending: Vec<_> = dirty.iter().filter(|d| !newer_only || known.get(&d.uid).is_none_or(|&revision| revision < d.revision)).collect();
    let discard: Vec<_> = clean.iter().copied().filter(|uid| !newer_only || known.contains_key(uid)).collect();
    if pending.is_empty() && discard.is_empty() && newer_only {
        return Ok(0);
    }
    prepare_dir(dir)?;
    for uid in discard {
        discard_entries(dir, Some(uid));
        known.remove(&uid);
    }
    let mut written = 0;
    let mut errors = Vec::new();
    for d in pending {
        match write_snapshot(dir, d) {
            Ok(()) => {
                known.insert(d.uid, d.revision);
                written += 1;
            }
            Err(error) => errors.push(error.to_string()),
        }
    }
    checkpoint_result(written, errors)
}

impl Session {
    pub fn enable_background_recovery(&mut self) -> std::io::Result<()> {
        if self.recovery_worker.is_none() {
            self.recovery_worker = Some(Worker::start()?);
        }
        Ok(())
    }

    pub fn background_recovery_pending(&self) -> bool {
        self.recovery_worker.as_ref().is_some_and(|worker| !worker.thread.is_finished() && worker.pending.load(Ordering::Acquire) > 0)
    }

    pub fn queue_recovery_open(&self) -> Result<Receiver<Vec<DocState>>> {
        let (worker, dir) = self.background_recovery()?;
        worker.open(dir, self.documents().iter().map(|d| d.uid).collect())
    }

    pub fn queue_recovery_checkpoint(&self) -> Result<Receiver<Result<usize>>> {
        let (worker, dir) = self.background_recovery()?;
        worker.save(self, dir, true)
    }

    fn background_recovery(&self) -> Result<(&Worker, &Path)> {
        self.recovery_worker.as_ref().zip(self.recovery_dir.as_deref()).ok_or_else(|| EngineError::Other(tr(Message::AutoRecoverWorkerIsUnavailable).into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn checkpoint_continues_past_a_failed_document_and_retries_only_the_failure() {
        let bad = Session::with_new();
        let good = Session::with_new();
        let bad = Snapshot::from(bad.active().unwrap());
        let good = Snapshot::from(good.active().unwrap());
        let dir = std::env::temp_dir().join(format!("lantern-deck-checkpoint-failure-{}", bad.uid));
        let (bad_path, _) = super::super::files(&dir, bad.uid);
        let (_, good_meta) = super::super::files(&dir, good.uid);
        std::fs::create_dir_all(&bad_path).unwrap();
        let mut known = HashMap::new();
        let docs = [bad, good];
        let error = checkpoint(&dir, &mut known, &docs, &[], true).unwrap_err().to_string();
        assert!(error.contains(&format!("{}.deckcraft", docs[0].uid)));
        assert!(good_meta.is_file());
        assert_eq!(known.get(&docs[1].uid), Some(&docs[1].revision));
        assert!(!known.contains_key(&docs[0].uid));
        std::fs::remove_dir(bad_path).unwrap();
        assert_eq!(checkpoint(&dir, &mut known, &docs, &[], true).unwrap(), 1);
        assert_eq!(checkpoint(&dir, &mut known, &docs, &[], true).unwrap(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn checkpoints_skip_saved_revisions_and_discard_in_queue_order() {
        let mut session = Session::with_new();
        let dir = std::env::temp_dir().join(format!("lantern-deck-checkpoint-{}", session.active().unwrap().uid));
        session.recovery_dir = Some(dir.clone());
        session.enable_background_recovery().unwrap();
        session.execute("slide.new", &json!({})).unwrap();
        let queue = |s: &Session| s.queue_recovery_checkpoint().unwrap().recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(queue(&session), 1);
        assert_eq!(queue(&session), 0);
        session.execute("slide.new", &json!({})).unwrap();
        let last = session.queue_recovery_checkpoint().unwrap();
        session.close_document(0);
        assert_eq!(last.recv_timeout(Duration::from_secs(10)).unwrap().unwrap(), 1);
        assert!(session.queue_recovery_open().unwrap().recv_timeout(Duration::from_secs(10)).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
