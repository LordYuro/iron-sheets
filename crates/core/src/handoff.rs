use crate::applink::is_app_link;
use crossbeam_channel::{Receiver, unbounded};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(800);
const MAX_MSG: u64 = 64 * 1024;

pub struct LinkServer {
    pub links: Receiver<String>,
    addr: SocketAddr,
    file: PathBuf,
    text: String,
    stop: Arc<AtomicBool>,
}

fn token() -> String {
    let s = std::collections::hash_map::RandomState::new();
    let mut a = s.build_hasher();
    a.write_u32(std::process::id());
    let mut b = std::collections::hash_map::RandomState::new().build_hasher();
    b.write_u64(a.finish());
    format!("{:016x}{:016x}", a.finish(), b.finish())
}

pub fn serve(file: &Path, wake: impl Fn() + Send + 'static) -> io::Result<LinkServer> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let tok = token();
    let text = format!("{} {tok}\n", addr.port());
    let (path, body) = (file.to_path_buf(), text.clone());
    let (tx, links) = unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::Builder::new()
        .name("iron-sheets-links".into())
        .spawn(move || {
            if let Err(e) = write_private(&path, &body) {
                eprintln!(
                    "iron sheets: link handoff disabled, {}: {e}",
                    path.display()
                );
                return;
            }
            for conn in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(mut conn) = conn else { continue };
                if let Some(link) = receive(&mut conn, &tok) {
                    if tx.send(link).is_err() {
                        return;
                    }
                    wake();
                    let _ = conn.write_all(b"ok\n");
                }
            }
        })?;
    Ok(LinkServer {
        links,
        addr,
        file: file.to_path_buf(),
        text,
        stop,
    })
}

fn write_private(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn receive(conn: &mut TcpStream, tok: &str) -> Option<String> {
    conn.set_read_timeout(Some(TIMEOUT)).ok()?;
    let mut lines = BufReader::new(conn.take(MAX_MSG)).lines();
    if lines.next()?.ok()? != tok {
        return None;
    }
    lines.next()?.ok().filter(|l| is_app_link(l))
}

impl Drop for LinkServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, TIMEOUT);
        if std::fs::read_to_string(&self.file).is_ok_and(|t| t == self.text) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

pub fn hand_over(file: &Path, link: &str) -> bool {
    let send = || -> Option<()> {
        let text = std::fs::read_to_string(file).ok()?;
        let (port, tok) = text.trim().split_once(' ')?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?));
        let mut conn = TcpStream::connect_timeout(&addr, TIMEOUT).ok()?;
        conn.set_read_timeout(Some(TIMEOUT)).ok()?;
        conn.write_all(format!("{tok}\n{}\n", link.trim()).as_bytes())
            .ok()?;
        let mut reply = String::new();
        BufReader::new(conn.take(16)).read_line(&mut reply).ok()?;
        (reply == "ok\n").then_some(())
    };
    send().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_writes_its_file_off_the_caller_thread_and_private() {
        let t = tempfile::tempdir().unwrap();
        let blocker = t.path().join("blocker");
        std::fs::write(&blocker, "").unwrap();
        assert!(
            serve(&blocker.join("links"), || {}).is_ok(),
            "no file IO in serve"
        );
        let file = t.path().join("cache").join("links");
        let _server = serve(&file, || {}).unwrap();
        let t0 = std::time::Instant::now();
        while !hand_over(&file, "iron-sheets://x") && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_second_process_hands_its_link_to_the_first() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("cache").join("links");
        assert!(!hand_over(&file, "iron-sheets://open?root=a&path=b.md"));
        let woken = Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        let server = serve(&file, move || w.store(true, Ordering::SeqCst)).unwrap();
        let t0 = std::time::Instant::now();
        while !hand_over(&file, "iron-sheets://open?root=a&path=b.md") {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "server never listened"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            server.links.recv_timeout(TIMEOUT).unwrap(),
            "iron-sheets://open?root=a&path=b.md"
        );
        assert!(woken.load(Ordering::SeqCst));
        assert!(!hand_over(&file, "https://example.org"), "only app links");

        let text = std::fs::read_to_string(&file).unwrap();
        let port = text.split_once(' ').unwrap().0;
        std::fs::write(&file, format!("{port} wrong-token\n")).unwrap();
        assert!(!hand_over(&file, "iron-sheets://open?root=a&path=b.md"));
        assert!(server.links.try_recv().is_err());

        std::fs::write(&file, &text).unwrap();
        drop(server);
        assert!(!file.exists(), "the server removes its file");
        assert!(!hand_over(&file, "iron-sheets://open?root=a&path=b.md"));
    }
}
