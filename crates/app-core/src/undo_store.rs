use crate::editor::history::{Limits, Saved, Snapshot};
use crate::platform::Waker;
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const MAGIC: [u8; 4] = *b"ISH1";
const VERSION: u16 = 3;
pub const MAX_GROUPS: usize = 1000;
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_DIR_BYTES: u64 = 200 * 1024 * 1024;
pub const MAX_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
const EXT: &str = "hist";

#[derive(Serialize, Deserialize)]
struct Header {
    magic: [u8; 4],
    version: u16,
    path: String,
    text_len: u64,
    mtime_ns: u128,
    sha256: [u8; 32],
    saved_at_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct File {
    header: Header,
    history: Saved,
}

#[derive(Deserialize)]
struct GroupV1 {
    edits: Vec<(u32, u32, String)>,
    origin: u8,
    at_ms: u64,
}

#[derive(Deserialize)]
struct SavedV1 {
    undo: Vec<GroupV1>,
    redo: Vec<GroupV1>,
}

impl From<GroupV1> for crate::editor::history::SavedGroup {
    fn from(g: GroupV1) -> Self {
        GroupV2 {
            edits: g.edits,
            origin: g.origin,
            at_ms: g.at_ms,
            restore: None,
            other: None,
        }
        .into()
    }
}

#[derive(Deserialize)]
struct GroupV2 {
    edits: Vec<(u32, u32, String)>,
    origin: u8,
    at_ms: u64,
    restore: Option<crate::editor::history::SavedSel>,
    other: Option<crate::editor::history::SavedSel>,
}

#[derive(Deserialize)]
struct SavedV2 {
    undo: Vec<GroupV2>,
    redo: Vec<GroupV2>,
}

impl From<GroupV2> for crate::editor::history::SavedGroup {
    fn from(g: GroupV2) -> Self {
        crate::editor::history::SavedGroup {
            edits: g.edits,
            origin: g.origin,
            at_ms: g.at_ms,
            restore: g.restore,
            other: g.other,
            peer: 0,
            undid: Vec::new(),
        }
    }
}

fn decode(bytes: &[u8]) -> Option<File> {
    let (mut header, rest) = postcard::take_from_bytes::<Header>(bytes).ok()?;
    if header.magic != MAGIC {
        return None;
    }
    let history = match header.version {
        VERSION => postcard::from_bytes::<Saved>(rest).ok()?,
        2 => {
            let v2 = postcard::from_bytes::<SavedV2>(rest).ok()?;
            Saved {
                undo: v2.undo.into_iter().map(Into::into).collect(),
                redo: v2.redo.into_iter().map(Into::into).collect(),
                peers: Vec::new(),
            }
        }
        1 => {
            let v1 = postcard::from_bytes::<SavedV1>(rest).ok()?;
            Saved {
                undo: v1.undo.into_iter().map(Into::into).collect(),
                redo: v1.redo.into_iter().map(Into::into).collect(),
                peers: Vec::new(),
            }
        }
        _ => return None,
    };
    header.version = VERSION;
    Some(File { header, history })
}

#[derive(Clone, Default)]
pub struct Gate {
    epoch: Arc<std::sync::atomic::AtomicU64>,
    lock: Arc<parking_lot::Mutex<ClearState>>,
}

#[derive(Default)]
struct ClearState {
    pending: bool,
    removed: usize,
}

impl Gate {
    pub fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn bump(&self) -> u64 {
        let mut g = self.lock.lock();
        g.pending = true;
        self.epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    pub fn run_if<T>(&self, epoch: u64, dir: &Path, f: impl FnOnce() -> T) -> Option<T> {
        let mut g = self.lock.lock();
        if self.epoch() != epoch {
            return None;
        }
        if std::mem::take(&mut g.pending) {
            g.removed = clear(dir);
        }
        Some(f())
    }

    pub fn clear(&self, dir: &Path) -> usize {
        let mut g = self.lock.lock();
        if std::mem::take(&mut g.pending) {
            g.removed = clear(dir);
        }
        g.removed
    }
}

pub(crate) struct HistJob {
    pub file: PathBuf,
    pub saved: Snapshot,
    pub gate: Gate,
    pub epoch: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Fresh(Saved),
    Stale(u64),
    Missing,
}

pub(crate) struct Loaded {
    pub path: PathBuf,
    pub version: u64,
    pub lost: u64,
    pub outcome: Outcome,
}

pub fn limits() -> Limits {
    let since = SystemTime::now()
        .checked_sub(MAX_AGE)
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    Limits {
        groups: MAX_GROUPS,
        bytes: MAX_FILE_BYTES,
        since_ms: since,
    }
}

pub fn sidecar(dir: &Path, path: &Path) -> PathBuf {
    let h = sha2::Sha256::digest(path.as_os_str().as_encoded_bytes());
    let hex: String = h[..8].iter().map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{hex}.{EXT}"))
}

fn mtime_ns(t: Option<SystemTime>) -> u128 {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn sha(text: &str) -> [u8; 32] {
    sha2::Sha256::digest(text.as_bytes()).into()
}

pub(crate) fn write(
    job: &HistJob,
    path: &Path,
    text: &str,
    mtime: Option<SystemTime>,
) -> std::io::Result<()> {
    let dir = job.file.parent().unwrap_or(Path::new(""));
    job.gate
        .run_if(job.epoch, dir, || write_now(job, path, text, mtime))
        .unwrap_or(Ok(()))
}

fn write_now(
    job: &HistJob,
    path: &Path,
    text: &str,
    mtime: Option<SystemTime>,
) -> std::io::Result<()> {
    if job.saved.is_empty() {
        return match std::fs::remove_file(&job.file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let file = File {
        header: Header {
            magic: MAGIC,
            version: VERSION,
            path: path.to_string_lossy().into_owned(),
            text_len: text.len() as u64,
            mtime_ns: mtime_ns(mtime),
            sha256: sha(text),
            saved_at_ms: crate::editor::history::wall_ms(),
        },
        history: job.saved.to_saved(),
    };
    let bytes = postcard::to_stdvec(&file).map_err(std::io::Error::other)?;
    if let Some(dir) = job.file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    iron_sheets_core::textio::atomic_write(&job.file, &bytes)
}

pub(crate) fn load(file: &Path, path: &Path, text: &str) -> Outcome {
    let Some(f) = read(file) else {
        return Outcome::Missing;
    };
    let h = &f.header;
    if h.path != path.to_string_lossy() {
        return Outcome::Missing;
    }
    if h.text_len != text.len() as u64 || sha(text) != h.sha256 {
        return Outcome::Stale(h.saved_at_ms);
    }
    Outcome::Fresh(f.history)
}

fn read(file: &Path) -> Option<File> {
    decode(&std::fs::read(file).ok()?)
}

pub(crate) fn move_sidecar(dir: &Path, from: &Path, to: &Path) {
    let (a, b) = (sidecar(dir, from), sidecar(dir, to));
    let Some(mut f) = read(&a) else {
        return;
    };
    if f.header.path != from.to_string_lossy() {
        return;
    }
    if read(&b).is_some_and(|t| {
        t.header.path == to.to_string_lossy() && t.header.saved_at_ms >= f.header.saved_at_ms
    }) {
        let _ = std::fs::remove_file(a);
        return;
    }
    f.header.path = to.to_string_lossy().into_owned();
    let written = postcard::to_stdvec(&f)
        .map_err(std::io::Error::other)
        .and_then(|bytes| iron_sheets_core::textio::atomic_write(&b, &bytes));
    if written.is_ok() {
        let _ = std::fs::remove_file(a);
    }
}

fn read_path(file: &Path) -> Option<PathBuf> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(4096)
        .read_to_end(&mut head)
        .ok()?;
    let path = match postcard::take_from_bytes::<Header>(&head) {
        Ok((h, _)) => h.path,
        Err(_) => read(file)?.header.path,
    };
    Some(PathBuf::from(path))
}

pub(crate) fn move_sidecars(dir: &Path, from: &Path, to: &Path) {
    move_sidecar(dir, from, to);
    if !to.is_dir() {
        return;
    }
    for (file, _, _) in files(dir) {
        if let Some(rel) = read_path(&file)
            .as_deref()
            .and_then(|p| p.strip_prefix(from).ok())
            .filter(|r| !r.as_os_str().is_empty())
        {
            move_sidecar(dir, &from.join(rel), &to.join(rel));
        }
    }
}

fn files(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == EXT))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.path(), m.len(), m.modified().ok()?))
        })
        .collect()
}

pub(crate) fn prune(dir: &Path, max_bytes: u64, max_age: Duration) {
    let now = SystemTime::now();
    let mut list = files(dir);
    list.retain(|(p, _, t)| {
        let old = now.duration_since(*t).is_ok_and(|a| a > max_age);
        !(old && std::fs::remove_file(p).is_ok())
    });
    list.sort_by_key(|f| std::cmp::Reverse(f.2));
    let mut total = 0;
    for (p, len, _) in list {
        total += len;
        if total > max_bytes {
            let _ = std::fs::remove_file(p);
        }
    }
}

pub(crate) fn clear(dir: &Path) -> usize {
    files(dir)
        .into_iter()
        .filter(|f| std::fs::remove_file(&f.0).is_ok())
        .count()
}

enum Job {
    Load {
        file: PathBuf,
        path: PathBuf,
        version: u64,
        lost: u64,
        text: Arc<str>,
    },
    Prune(PathBuf),
    Rename(PathBuf, PathBuf, PathBuf, u64),
}

pub(crate) struct UndoStore {
    pub dir: PathBuf,
    gate: Gate,
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Loaded>>,
    waker: Arc<dyn Waker>,
    pub pending: usize,
}

impl UndoStore {
    pub fn new(dir: PathBuf, gate: Gate, waker: Arc<dyn Waker>) -> UndoStore {
        UndoStore {
            dir,
            gate,
            tx: None,
            rx: None,
            waker,
            pending: 0,
        }
    }

    fn send(&mut self, job: Job) {
        if self.tx.is_none() {
            let (tx, jobs) = unbounded::<Job>();
            let (done, rx) = unbounded();
            let (w, gate) = (self.waker.clone(), self.gate.clone());
            let spawned = std::thread::Builder::new()
                .name("iron-sheets-undo".into())
                .spawn(move || {
                    for job in jobs {
                        match job {
                            Job::Load {
                                file,
                                path,
                                version,
                                lost,
                                text,
                            } => {
                                let outcome = load(&file, &path, &text);
                                if done
                                    .send(Loaded {
                                        path,
                                        version,
                                        lost,
                                        outcome,
                                    })
                                    .is_err()
                                {
                                    return;
                                }
                                w.wake();
                            }
                            Job::Prune(dir) => {
                                let epoch = gate.epoch();
                                gate.run_if(epoch, &dir, || prune(&dir, MAX_DIR_BYTES, MAX_AGE));
                            }
                            Job::Rename(dir, from, to, epoch) => {
                                gate.run_if(epoch, &dir, || move_sidecars(&dir, &from, &to));
                            }
                        }
                    }
                });
            if spawned.is_err() {
                return;
            }
            self.tx = Some(tx);
            self.rx = Some(rx);
            self.send(Job::Prune(self.dir.clone()));
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }

    pub fn request(&mut self, path: &Path, version: u64, lost: u64, text: Arc<str>) {
        self.pending += 1;
        self.send(Job::Load {
            file: sidecar(&self.dir, path),
            path: path.to_path_buf(),
            version,
            lost,
            text,
        });
    }

    pub fn rename(&mut self, from: &Path, to: &Path) {
        let job = Job::Rename(
            self.dir.clone(),
            from.to_path_buf(),
            to.to_path_buf(),
            self.gate.epoch(),
        );
        self.send(job);
    }

    pub fn try_recv(&mut self) -> Option<Loaded> {
        let l = self.rx.as_ref()?.try_recv().ok()?;
        self.pending = self.pending.saturating_sub(1);
        Some(l)
    }

    #[cfg(test)]
    pub fn recv_timeout(&mut self, d: Duration) -> Option<Loaded> {
        let l = self.rx.as_ref()?.recv_timeout(d).ok()?;
        self.pending = self.pending.saturating_sub(1);
        Some(l)
    }
}

pub(crate) fn clear_in_background(
    dir: PathBuf,
    gate: Gate,
) -> Option<std::thread::JoinHandle<usize>> {
    std::thread::Builder::new()
        .name("iron-sheets-undo-clear".into())
        .spawn(move || gate.clear(&dir))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::history::SavedGroup;

    fn saved() -> Saved {
        Saved {
            undo: vec![SavedGroup {
                edits: vec![(0, 1, String::new())],
                origin: 0,
                at_ms: 5,
                restore: None,
                other: None,
                peer: 0,
                undid: Vec::new(),
            }],
            redo: Vec::new(),
            peers: Vec::new(),
        }
    }

    fn snap() -> Snapshot {
        let mut h = crate::editor::history::History::default();
        h.import(saved(), std::time::Instant::now());
        h.export(Limits {
            groups: MAX_GROUPS,
            bytes: MAX_FILE_BYTES,
            since_ms: 0,
        })
    }

    fn job(file: PathBuf) -> HistJob {
        HistJob {
            file,
            saved: snap(),
            gate: Gate::default(),
            epoch: 0,
        }
    }

    #[test]
    fn a_sidecar_is_trusted_only_for_the_text_it_ends_at() {
        let d = tempfile::tempdir().expect("tmp");
        let note = d.path().join("n.md");
        let dir = d.path().join("history");
        let job = job(sidecar(&dir, &note));
        let mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(7));
        write(&job, &note, "a\nb", mtime).expect("sidecar");
        assert_eq!(load(&job.file, &note, "a\nb"), Outcome::Fresh(saved()));
        assert_eq!(
            load(&job.file, &note, "a\nc"),
            Outcome::Stale(job_saved_at(&job.file)),
            "same length and mtime, other content: never trusted"
        );
        assert!(matches!(load(&job.file, &note, "a\nbc"), Outcome::Stale(_)));
        assert_eq!(
            load(&job.file, &d.path().join("x.md"), "a\nb"),
            Outcome::Missing,
            "another note's sidecar is never used"
        );
        write(
            &HistJob {
                saved: Snapshot::default(),
                ..job
            },
            &note,
            "",
            None,
        )
        .expect("remove");
        assert!(!sidecar(&dir, &note).exists());
    }

    #[test]
    fn a_write_or_move_from_before_a_clear_is_dropped() {
        let d = tempfile::tempdir().expect("tmp");
        let note = d.path().join("n.md");
        let mut j = job(sidecar(d.path(), &note));
        j.gate.bump();
        write(&j, &note, "x", None).expect("skipped");
        assert!(!j.file.exists(), "queued before the clear: not written");
        j.epoch = j.gate.epoch();
        write(&j, &note, "x", None).expect("written");
        assert!(j.file.exists());
        let to = d.path().join("m.md");
        let old = j.gate.epoch();
        j.gate.bump();
        assert_eq!(
            j.gate
                .run_if(old, d.path(), || move_sidecar(d.path(), &note, &to)),
            None
        );
        assert!(j.file.exists() && !sidecar(d.path(), &to).exists());
        assert_eq!(j.gate.clear(d.path()), 1);
    }

    #[test]
    fn a_renamed_folder_takes_the_sidecars_of_its_notes_along() {
        let d = tempfile::tempdir().expect("tmp");
        let hist = d.path().join("history");
        let (a, b) = (d.path().join("A"), d.path().join("B"));
        let (inner, other) = (a.join("sub").join("n.md"), d.path().join("Ab.md"));
        for n in [&inner, &other] {
            write(&job(sidecar(&hist, n)), n, "x", None).expect("written");
        }
        std::fs::create_dir_all(&b).expect("dir");
        move_sidecars(&hist, &a, &b);
        let moved = b.join("sub").join("n.md");
        assert!(!sidecar(&hist, &inner).exists());
        assert_eq!(
            load(&sidecar(&hist, &moved), &moved, "x"),
            Outcome::Fresh(saved())
        );
        assert!(
            sidecar(&hist, &other).exists(),
            "a sibling with the same prefix stays"
        );
    }

    #[test]
    fn a_write_after_a_clear_request_survives_the_background_clear() {
        let d = tempfile::tempdir().expect("tmp");
        let (old, note) = (d.path().join("old.md"), d.path().join("n.md"));
        let mut j = job(sidecar(d.path(), &old));
        write(&j, &old, "x", None).expect("written");
        j.gate.bump();
        j.epoch = j.gate.epoch();
        j.file = sidecar(d.path(), &note);
        write(&j, &note, "x", None).expect("written");
        assert!(!sidecar(d.path(), &old).exists(), "cleared first");
        assert_eq!(j.gate.clear(d.path()), 1);
        assert!(j.file.exists(), "the later write is kept");
    }

    #[test]
    fn a_sidecar_of_format_1_still_loads_without_selections() {
        #[derive(Serialize)]
        struct G1(Vec<(u32, u32, String)>, u8, u64);
        #[derive(Serialize)]
        struct F1(Header, Vec<G1>, Vec<G1>);
        let d = tempfile::tempdir().expect("tmp");
        let note = d.path().join("n.md");
        let file = sidecar(d.path(), &note);
        let header = Header {
            magic: MAGIC,
            version: 1,
            path: note.to_string_lossy().into_owned(),
            text_len: 3,
            mtime_ns: 0,
            sha256: sha("a\nb"),
            saved_at_ms: 9,
        };
        let header = Header {
            text_len: 3,
            ..header
        };
        let g = G1(vec![(0, 1, String::new())], 0, 5);
        std::fs::write(
            &file,
            postcard::to_stdvec(&F1(header, vec![g], vec![])).expect("encode"),
        )
        .expect("write");
        assert_eq!(load(&file, &note, "a\nb"), Outcome::Fresh(saved()));
    }

    #[test]
    fn a_sidecar_of_format_2_still_loads_and_format_3_keeps_peers() {
        use crate::editor::history::{SavedGroup, SavedSel};
        #[derive(Serialize)]
        struct G2(
            Vec<(u32, u32, String)>,
            u8,
            u64,
            Option<SavedSel>,
            Option<SavedSel>,
        );
        #[derive(Serialize)]
        struct F2(Header, Vec<G2>, Vec<G2>);
        let d = tempfile::tempdir().expect("tmp");
        let note = d.path().join("n.md");
        let file = sidecar(d.path(), &note);
        let header = |version| Header {
            magic: MAGIC,
            version,
            path: note.to_string_lossy().into_owned(),
            text_len: 3,
            mtime_ns: 0,
            sha256: sha("a\nb"),
            saved_at_ms: 9,
        };
        let g = G2(vec![(0, 1, String::new())], 0, 5, None, None);
        std::fs::write(
            &file,
            postcard::to_stdvec(&F2(header(2), vec![g], vec![])).expect("encode"),
        )
        .expect("write");
        assert_eq!(load(&file, &note, "a\nb"), Outcome::Fresh(saved()));
        let mut h = crate::editor::history::History::default();
        let peers = Saved {
            undo: vec![
                SavedGroup {
                    origin: 6,
                    peer: 42,
                    ..saved().undo[0].clone()
                },
                SavedGroup {
                    origin: 7,
                    undid: vec![42, 43],
                    ..saved().undo[0].clone()
                },
            ],
            redo: Vec::new(),
            peers: vec![(42, "Bob".into())],
        };
        h.import(peers.clone(), std::time::Instant::now());
        h.name_peer(7, "not in any step");
        let j = HistJob {
            saved: h.export(Limits {
                groups: MAX_GROUPS,
                bytes: MAX_FILE_BYTES,
                since_ms: 0,
            }),
            ..job(file.clone())
        };
        write(&j, &note, "a\nb", None).expect("sidecar");
        assert_eq!(
            load(&file, &note, "a\nb"),
            Outcome::Fresh(peers),
            "steps by others, what the host undid and the names of the authors are kept"
        );
    }

    fn job_saved_at(file: &Path) -> u64 {
        let bytes = std::fs::read(file).expect("read");
        postcard::from_bytes::<File>(&bytes)
            .expect("decode")
            .header
            .saved_at_ms
    }

    #[test]
    fn a_moved_note_takes_its_sidecar_along_unless_a_newer_one_is_there() {
        let d = tempfile::tempdir().expect("tmp");
        let (a, b) = (d.path().join("a.md"), d.path().join("b.md"));
        let ja = job(sidecar(d.path(), &a));
        write(&ja, &a, "x", None).expect("sidecar");
        move_sidecar(d.path(), &a, &b);
        assert!(!ja.file.exists());
        assert_eq!(
            load(&sidecar(d.path(), &b), &b, "x"),
            Outcome::Fresh(saved())
        );
        write(&ja, &a, "old", None).expect("an older sidecar for a");
        std::thread::sleep(Duration::from_millis(3));
        write(&job(sidecar(d.path(), &b)), &b, "new", None).expect("saved after the move");
        move_sidecar(d.path(), &a, &b);
        assert!(!ja.file.exists());
        assert_eq!(
            load(&sidecar(d.path(), &b), &b, "new"),
            Outcome::Fresh(saved()),
            "the newer sidecar of the target is kept"
        );
    }

    #[test]
    fn a_1000_group_history_exports_encodes_and_loads_quickly() {
        use crate::docs::Doc;
        use crate::editor::transaction::{Origin, Transaction};
        let mut doc = Doc::scratch(&"word ".repeat(20_000));
        for i in 0..1000usize {
            let at = (i * 97) % 90_000;
            let insert = if i % 50 == 0 {
                "pasted ".repeat(500)
            } else {
                format!("e{i}")
            };
            doc.apply(Transaction::one(at..at + 3, insert, Origin::Command))
                .expect("valid");
        }
        let (export, saved) = (0..5)
            .map(|_| {
                let t = std::time::Instant::now();
                let saved = doc.history.export(limits());
                (t.elapsed(), saved)
            })
            .min_by_key(|(d, _)| *d)
            .expect("five attempts");
        let t = std::time::Instant::now();
        let bytes = postcard::to_stdvec(&saved.to_saved()).expect("encode");
        let encode = t.elapsed();
        let (load, h) = (0..5)
            .map(|_| {
                let t = std::time::Instant::now();
                let back: Saved = postcard::from_bytes(&bytes).expect("decode");
                let mut h = crate::editor::history::History::default();
                h.import(back, std::time::Instant::now());
                (t.elapsed(), h)
            })
            .min_by_key(|(d, _)| *d)
            .expect("five attempts");
        eprintln!(
            "UNDO_STORE 1000 groups, {} KB: snapshot (UI thread) {:.3} ms, convert+encode (saver thread) {:.2} ms, decode+import (worker) {:.2} ms",
            bytes.len() / 1024,
            export.as_secs_f64() * 1e3,
            encode.as_secs_f64() * 1e3,
            load.as_secs_f64() * 1e3
        );
        assert_eq!(h.undo_groups(), 1000);
        assert!(export.as_millis() < 20 && load.as_millis() < 200);
    }

    #[test]
    fn prune_drops_old_files_then_the_oldest_over_the_cap() {
        let d = tempfile::tempdir().expect("tmp");
        let now = SystemTime::now();
        for (name, age, len) in [("a", 1, 10), ("b", 2, 10), ("c", 3, 10), ("d", 100, 1)] {
            let p = d.path().join(format!("{name}.hist"));
            std::fs::write(&p, vec![0u8; len]).expect("write");
            let f = std::fs::File::options().write(true).open(&p).expect("open");
            f.set_modified(now - Duration::from_secs(age * 24 * 3600))
                .expect("mtime");
        }
        std::fs::write(d.path().join("journal"), "keep").expect("write");
        prune(d.path(), 25, MAX_AGE);
        let mut left: Vec<String> = std::fs::read_dir(d.path())
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["a.hist", "b.hist", "journal"]);
        assert_eq!(clear(d.path()), 2);
    }
}
