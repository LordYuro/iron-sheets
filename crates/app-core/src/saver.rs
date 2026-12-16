use crate::platform::Waker;
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use iron_sheets_core::textio::{self, LineEnding};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

pub(crate) struct SaveJob {
    pub path: PathBuf,
    pub text: String,
    pub ending: LineEnding,
    pub bom: bool,
    pub version: u64,
    pub mkdir: bool,
    pub remove: bool,
    pub hist: Option<Box<crate::undo_store::HistJob>>,
}

pub(crate) struct SaveDone {
    pub path: PathBuf,
    pub version: u64,
    pub len: usize,
    pub hash: u64,
    pub result: io::Result<Option<SystemTime>>,
    pub hist_error: Option<String>,
}

pub(crate) fn hash_text(s: &str) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    h.write(s.as_bytes());
    h.finish()
}

pub(crate) fn run(job: SaveJob) -> SaveDone {
    let result = if job.remove {
        match std::fs::remove_file(&job.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(None),
        }
    } else {
        let dir = job.path.parent().filter(|_| job.mkdir);
        dir.map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| textio::save_text(&job.path, &job.text, job.ending, job.bom))
    };
    let hist_error = match (&job.hist, &result) {
        (Some(h), Ok(mtime)) => crate::undo_store::write(h, &job.path, &job.text, *mtime)
            .err()
            .map(|e| e.to_string()),
        _ => None,
    };
    SaveDone {
        hist_error,
        len: job.text.len(),
        hash: hash_text(&job.text),
        path: job.path,
        version: job.version,
        result,
    }
}

pub(crate) enum Job {
    Save(SaveJob),
    Check(PathBuf),
}

pub(crate) enum Done {
    Saved(SaveDone),
    Checked(PathBuf, Option<SystemTime>),
}

#[derive(Default)]
pub(crate) struct Saver {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Done>>,
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(test)]
    pub fail_spawn: bool,
}

impl Saver {
    pub fn send(&mut self, job: SaveJob, waker: &Arc<dyn Waker>) -> Result<(), SaveJob> {
        match self.push(Job::Save(job), waker) {
            Err(Job::Save(j)) => Err(j),
            _ => Ok(()),
        }
    }

    pub fn check(&mut self, path: PathBuf, waker: &Arc<dyn Waker>) -> bool {
        self.push(Job::Check(path), waker).is_ok()
    }

    fn push(&mut self, job: Job, waker: &Arc<dyn Waker>) -> Result<(), Job> {
        #[cfg(test)]
        if self.fail_spawn && self.tx.is_none() {
            return Err(job);
        }
        if self.tx.is_none() {
            let (tx, jobs) = unbounded::<Job>();
            let (done_tx, rx) = unbounded();
            let w = waker.clone();
            let spawned = std::thread::Builder::new()
                .name("iron-sheets-save".into())
                .spawn(move || {
                    for job in jobs {
                        let done = match job {
                            Job::Save(j) => Done::Saved(run(j)),
                            Job::Check(p) => {
                                let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                                Done::Checked(p, m)
                            }
                        };
                        if done_tx.send(done).is_err() {
                            return;
                        }
                        w.wake();
                    }
                });
            match spawned {
                Ok(h) => (self.tx, self.rx, self.thread) = (Some(tx), Some(rx), Some(h)),
                Err(_) => return Err(job),
            }
        }
        let Some(tx) = &self.tx else { return Err(job) };
        tx.send(job).map_err(|e| e.0)
    }

    pub fn recv(&self) -> Option<Done> {
        self.rx.as_ref()?.recv().ok()
    }

    pub fn try_recv(&self) -> Result<Done, TryRecvError> {
        self.rx.as_ref().map_or(
            Err(TryRecvError::Empty),
            crossbeam_channel::Receiver::try_recv,
        )
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}
