//! Background execution of git commands.
//!
//! Commands that change the repository (and the snapshot reloads that follow
//! them) run one at a time on a serial thread, in the order requested, so they
//! never race each other for `.git/index.lock`. Read-only loads (file contents
//! for the diff view, commit details) run on their own threads.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use crate::git::GitError;
use crate::git::repo::{CommitDetail, Snapshot};
use crate::text::TextDoc;

/// What to do after an operation succeeded.
#[derive(Clone, Debug, PartialEq)]
pub enum After {
    Refresh,
    StashApplied,
    OpenSubmodule { parent: PathBuf, path: String },
    /// Clear the commit message box, then refresh.
    Committed,
    /// Open this repository (after clone / init).
    Open(PathBuf),
    /// Forget this saved repository only after its folder reached Trash.
    RemoveRepository(String),
    /// Push this tag to this remote next.
    PushTag(String, String),
}

pub struct DiffData {
    pub old: TextDoc,
    pub new: TextDoc,
    pub old_label: String,
    pub new_label: String,
    pub path: String,
}

pub enum Done {
    Snapshot { root: PathBuf, result: Result<Box<Snapshot>, GitError> },
    Op { label: String, result: Result<String, GitError>, after: After },
    Diff { generation: u64, result: Result<DiffData, GitError> },
    Commit { hash: String, stash: bool, result: Result<CommitDetail, GitError> },
    /// An external tool finished. `resolve` names a conflicted file it resolved.
    Tool { result: Result<String, String>, resolve: Option<String> },
}

type Job = Box<dyn FnOnce() -> Done + Send>;

pub struct Worker {
    jobs: Sender<(String, Job)>,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    busy: Arc<Mutex<Option<String>>>,
    queued: Arc<AtomicUsize>,
    ctx: egui::Context,
}

impl Worker {
    pub fn new(ctx: egui::Context) -> Self {
        let (jobs, rx) = channel::<(String, Job)>();
        let (done_tx, done_rx) = channel();
        let busy: Arc<Mutex<Option<String>>> = Arc::default();
        let queued: Arc<AtomicUsize> = Arc::default();
        let (tx, b, q, c) = (done_tx.clone(), busy.clone(), queued.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("git-serial".into())
            .spawn(move || {
                for (label, job) in rx {
                    *b.lock().unwrap() = (!label.is_empty()).then_some(label);
                    c.request_repaint_of(egui::ViewportId::ROOT);
                    let done = job();
                    *b.lock().unwrap() = None;
                    q.fetch_sub(1, Ordering::Relaxed);
                    let _ = tx.send(done);
                    c.request_repaint_of(egui::ViewportId::ROOT);
                }
            })
            .expect("worker thread");
        Self { jobs, done_tx, done_rx, busy, queued, ctx }
    }

    /// Queue a repository change. A non-empty label is shown while it runs.
    pub fn serial(&self, label: impl Into<String>, job: impl FnOnce() -> Done + Send + 'static) {
        self.queued.fetch_add(1, Ordering::Relaxed);
        let _ = self.jobs.send((label.into(), Box::new(job)));
        self.ctx.request_repaint();
    }

    /// Run a read-only job concurrently.
    pub fn background(&self, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.done_tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    /// Results finished since the last call.
    pub fn poll(&self) -> Vec<Done> {
        self.done_rx.try_iter().collect()
    }

    /// Label of the visible operation currently running.
    pub fn busy(&self) -> Option<String> {
        self.busy.lock().unwrap().clone()
    }

    /// Serial jobs queued or running.
    pub fn pending(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_jobs_run_in_order() {
        let worker = Worker::new(egui::Context::default());
        let order = Arc::new(Mutex::new(Vec::new()));
        for i in 0..5 {
            let order = order.clone();
            worker.serial(format!("job {i}"), move || {
                order.lock().unwrap().push(i);
                Done::Op { label: String::new(), result: Ok(i.to_string()), after: After::Refresh }
            });
        }
        let mut done = Vec::new();
        while done.len() < 5 {
            done.extend(worker.poll());
            std::thread::yield_now();
        }
        assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3, 4]);
        assert_eq!(worker.pending(), 0);
    }
}
