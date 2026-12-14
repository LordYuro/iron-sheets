use crate::platform::Waker;
use parking_lot::{Condvar, Mutex};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

struct WakeOnPanic(Option<Arc<dyn Waker>>);

impl Drop for WakeOnPanic {
    fn drop(&mut self) {
        if let Some(w) = self.0.take().filter(|_| std::thread::panicking()) {
            w.wake();
        }
    }
}

struct Mailbox<Req> {
    req: Option<(Req, Option<Arc<dyn Waker>>)>,
    garbage: Vec<Box<dyn Send>>,
    closed: bool,
}

pub(crate) struct Latest<Req, Out> {
    shared: Arc<(Mutex<Mailbox<Req>>, Condvar)>,
    rx: Receiver<Out>,
}

impl<Req, Out> Drop for Latest<Req, Out> {
    fn drop(&mut self) {
        let mut mb = self.shared.0.lock();
        mb.closed = true;
        mb.req = None;
        mb.garbage.clear();
        self.shared.1.notify_one();
    }
}

impl<Req: Send + 'static, Out: Send + 'static> Latest<Req, Out> {
    pub(crate) fn spawn(
        name: &str,
        mut work: impl FnMut(Req) -> Out + Send + 'static,
    ) -> Option<Self> {
        let (tx, rx) = channel();
        let mailbox = Mailbox {
            req: None,
            garbage: Vec::new(),
            closed: false,
        };
        let shared = Arc::new((Mutex::new(mailbox), Condvar::new()));
        let bg = shared.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut on_panic = WakeOnPanic(None);
                let tx = tx;
                loop {
                    let mut mb = bg.0.lock();
                    while mb.req.is_none() && mb.garbage.is_empty() && !mb.closed {
                        bg.1.wait(&mut mb);
                    }
                    if mb.closed {
                        return;
                    }
                    let (req, garbage) = (mb.req.take(), std::mem::take(&mut mb.garbage));
                    drop(mb);
                    drop(garbage);
                    if let Some((req, waker)) = req {
                        on_panic.0 = waker.clone();
                        let _ = tx.send(work(req));
                        if let Some(w) = waker {
                            w.wake();
                        }
                    }
                }
            })
            .ok()?;
        Some(Latest { shared, rx })
    }

    pub(crate) fn request(&self, req: Req, waker: Option<Arc<dyn Waker>>) {
        let old = self.shared.0.lock().req.replace((req, waker));
        self.shared.1.notify_one();
        drop(old);
    }

    pub(crate) fn discard(&self, old: impl Send + 'static) {
        self.shared.0.lock().garbage.push(Box::new(old));
        self.shared.1.notify_one();
    }

    pub(crate) fn try_recv(&self) -> Result<Out, TryRecvError> {
        self.rx.try_recv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_newer_request_replaces_the_waiting_one_and_dropping_ends_the_thread() {
        let (go, gate) = channel::<()>();
        let alive = Arc::new(());
        let held = alive.clone();
        let w = Latest::spawn("latest-test", move |n: u32| {
            let _ = &held;
            let _ = gate.recv();
            n
        })
        .expect("thread");
        w.request(1, None);
        while w.shared.0.lock().req.is_some() {
            std::thread::yield_now();
        }
        w.request(2, None);
        w.request(3, None);
        for _ in 0..2 {
            go.send(()).expect("send");
        }
        let next = || w.rx.recv_timeout(Duration::from_secs(10)).ok();
        assert_eq!((next(), next()), (Some(1), Some(3)));
        assert!(w.try_recv().is_err());
        drop(w);
        let t = std::time::Instant::now();
        while Arc::strong_count(&alive) > 1 {
            assert!(t.elapsed() < Duration::from_secs(10), "the thread ended");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_panicking_worker_wakes_the_ui_once_its_end_is_visible() {
        struct Tell(Mutex<std::sync::mpsc::Sender<()>>);
        impl Waker for Tell {
            fn wake(&self) {
                let _ = self.0.lock().send(());
            }
        }
        let (tx, woken) = channel();
        let w = Latest::<(), ()>::spawn("latest-panic", |()| panic!("expected by the test"))
            .expect("thread");
        w.request((), Some(Arc::new(Tell(Mutex::new(tx)))));
        assert!(woken.recv_timeout(Duration::from_secs(10)).is_ok());
        assert_eq!(w.try_recv(), Err(TryRecvError::Disconnected));
    }
}
