use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

type Read = Box<dyn FnOnce() + Send>;

thread_local! {
    static CLIP: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
    CLIP.with_borrow_mut(|c| {
        let clip = match c {
            Some(clip) => clip,
            None => c.insert(arboard::Clipboard::new().map_err(|e| e.to_string())?),
        };
        clip.set().file_list(paths).map_err(|e| e.to_string())
    })
}

pub fn html() -> Option<String> {
    CLIP.with_borrow_mut(|c| {
        let clip = match c {
            Some(clip) => clip,
            None => c.insert(arboard::Clipboard::new().ok()?),
        };
        clip.get().html().ok()
    })
}

type Busy = std::sync::Arc<parking_lot::Mutex<Option<Instant>>>;

const STUCK: Duration = Duration::from_secs(2);

fn spawn_reader() -> Option<(Sender<Read>, Busy)> {
    let (jobs, rx) = unbounded::<Read>();
    let busy = Busy::default();
    let b = busy.clone();
    std::thread::Builder::new()
        .name("iron-sheets-clipboard".into())
        .spawn(move || {
            for job in rx {
                *b.lock() = Some(Instant::now());
                job();
                *b.lock() = None;
            }
        })
        .ok()
        .map(|_| (jobs, busy))
}

pub fn read_async<T: Send + 'static>(
    f: impl FnOnce() -> Option<T> + Send + 'static,
) -> Receiver<Option<T>> {
    static WORKER: parking_lot::Mutex<Option<(Sender<Read>, Busy)>> = parking_lot::Mutex::new(None);
    let (tx, rx) = bounded(1);
    let mut worker = WORKER.lock();
    let stuck = worker
        .as_ref()
        .is_some_and(|(_, b)| b.lock().is_some_and(|t| t.elapsed() > STUCK));
    if worker.is_none() || stuck {
        *worker = spawn_reader();
    }
    let give_up = tx.clone();
    let mut job: Read = Box::new(move || {
        let _ = tx.send(f());
    });
    for _ in 0..2 {
        let Some((w, _)) = worker.as_ref() else { break };
        match w.send(job) {
            Ok(()) => return rx,
            Err(e) => {
                job = e.0;
                *worker = spawn_reader();
            }
        }
    }
    drop(job);
    let _ = give_up.send(None);
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hung_read_does_not_block_later_reads() {
        let hung = read_async(|| -> Option<String> {
            std::thread::sleep(Duration::from_secs(3600));
            None
        });
        std::thread::sleep(STUCK + Duration::from_millis(200));
        let next = read_async(|| Some(String::from("ok")));
        assert_eq!(
            next.recv_timeout(Duration::from_secs(1)),
            Ok(Some("ok".into()))
        );
        assert!(hung.try_recv().is_err());
    }
}
