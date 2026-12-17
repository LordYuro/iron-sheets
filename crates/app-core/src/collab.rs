use crate::docs::{Applied, Doc};
use crate::editor::transaction::{Edit, Origin, Transaction};
use crate::i18n::{fill, tr};
use parking_lot::Mutex;
use std::sync::Arc;
use yrs::types::Delta;
use yrs::types::text::TextEvent;
use yrs::undo::UndoManager;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, IndexedSequence, Observable, Out, ReadTxn, StateVector, Text, TextRef, Transact, Update,
};

pub mod net;
pub mod session;
pub mod wire;

pub const MAX_SHARED_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_UPDATE_BYTES: usize = 8 * 1024 * 1024;
const UNDO_GROUP_MS: u64 = 1000;
const LOCAL: &str = "local";
const PEER: &[u8; 4] = b"peer";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollabError {
    NotShared,
    AlreadyShared,
    NotEmpty,
    ReadOnly,
    TooLarge,
    Bad(String),
    Ended(String),
}

impl std::fmt::Display for CollabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CollabError::NotShared => f.write_str(tr("the note is not shared")),
            CollabError::AlreadyShared => f.write_str(tr("the note is already shared")),
            CollabError::NotEmpty => {
                f.write_str(tr("a shared note can only be joined into an empty note"))
            }
            CollabError::ReadOnly => f.write_str(tr("the note is read-only")),
            CollabError::TooLarge => f.write_str(&fill(
                tr("too large to share (limit {mb} MB)"),
                &[("mb", &(MAX_SHARED_BYTES >> 20).to_string())],
            )),
            CollabError::Bad(e) => {
                f.write_str(&fill(tr("bad data from a peer: {error}"), &[("error", e)]))
            }
            CollabError::Ended(e) => {
                f.write_str(&fill(tr("sharing ended: {reason}"), &[("reason", e)]))
            }
        }
    }
}

type Inbox = Arc<Mutex<Vec<(Option<u64>, Option<Vec<Edit>>)>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub update: Vec<u8>,
    pub reverted: Option<(Vec<u64>, String)>,
}

pub struct Binding {
    ydoc: yrs::Doc,
    text: TextRef,
    undo: UndoManager<()>,
    outbox: Arc<Mutex<Vec<Outgoing>>>,
    inbox: Inbox,
    close_next: bool,
    host: bool,
    me: u64,
    clock: Arc<std::sync::atomic::AtomicU64>,
    epoch: std::time::Instant,
}

fn is(txn: &yrs::TransactionMut, origin: &str) -> bool {
    txn.origin()
        .is_some_and(|o| o.as_ref() == origin.as_bytes())
}

fn peer_origin(id: u64) -> [u8; 12] {
    let mut o = [0; 12];
    o[..4].copy_from_slice(PEER);
    o[4..].copy_from_slice(&id.to_le_bytes());
    o
}

fn peer_of(txn: &yrs::TransactionMut) -> Option<u64> {
    let o = txn.origin()?.as_ref();
    let id = o.strip_prefix(PEER)?;
    Some(u64::from_le_bytes(id.try_into().ok()?))
}

fn edits_of(delta: &[Delta]) -> Option<Vec<Edit>> {
    let mut out: Vec<Edit> = Vec::new();
    let mut pos = 0usize;
    let mut push = |range: std::ops::Range<usize>, insert: &str| match out.last_mut() {
        Some(last) if last.range.end == range.start => {
            last.range.end = range.end;
            last.insert.push_str(insert);
        }
        _ => out.push(Edit {
            range,
            insert: insert.to_owned(),
        }),
    };
    for d in delta {
        match d {
            Delta::Retain(n, _) => pos += *n as usize,
            Delta::Deleted(n) => {
                push(pos..pos + *n as usize, "");
                pos += *n as usize;
            }
            Delta::Inserted(Out::Any(Any::String(s)), _) => push(pos..pos, s),
            Delta::Inserted(..) => return None,
        }
    }
    Some(out)
}

impl Binding {
    fn new(seed: &str, host: bool) -> Result<Binding, CollabError> {
        let ydoc = yrs::Doc::new();
        let text = ydoc.get_or_insert_text("note");
        if !seed.is_empty() {
            text.insert(&mut ydoc.transact_mut(), 0, seed);
        }
        let outbox: Arc<Mutex<Vec<Outgoing>>> = Arc::default();
        let inbox: Inbox = Arc::default();
        let o = outbox.clone();
        ydoc.observe_update_v1("out", move |txn, e| {
            if peer_of(txn).is_none() && !std::thread::panicking() {
                o.lock().push(Outgoing {
                    update: e.update.clone(),
                    reverted: None,
                });
            }
        })
        .map_err(|e| CollabError::Ended(e.to_string()))?;
        let i = inbox.clone();
        text.observe("in", move |txn, e: &TextEvent| {
            if !is(txn, LOCAL) && !std::thread::panicking() {
                i.lock().push((peer_of(txn), edits_of(e.delta(txn))));
            }
        });
        let clock: Arc<std::sync::atomic::AtomicU64> = Arc::default();
        let c = clock.clone();
        let mut undo = UndoManager::with_options(yrs::undo::Options {
            capture_timeout_millis: UNDO_GROUP_MS,
            timestamp: Arc::new(move || c.load(std::sync::atomic::Ordering::Relaxed)),
            ..Default::default()
        });
        undo.expand_scope(&ydoc, &text);
        undo.include_origin(LOCAL);
        Ok(Binding {
            ydoc,
            text,
            undo,
            outbox,
            inbox,
            close_next: false,
            host,
            me: 0,
            clock,
            epoch: std::time::Instant::now(),
        })
    }

    pub(crate) fn local(&mut self, tx: &Transaction, now: std::time::Instant) {
        let ms = now.saturating_duration_since(self.epoch).as_millis() as u64 + 1;
        self.clock.store(ms, std::sync::atomic::Ordering::Relaxed);
        let typing = tx.origin == Origin::Typing;
        if !typing || self.close_next {
            self.undo.reset();
        }
        self.close_next = !typing
            || tx
                .edits
                .iter()
                .any(|e| e.insert.chars().any(char::is_whitespace));
        let mut t = self.ydoc.transact_mut_with(LOCAL);
        for e in tx.edits.iter().rev() {
            if !e.range.is_empty() {
                self.text
                    .remove_range(&mut t, e.range.start as u32, e.range.len() as u32);
            }
            if !e.insert.is_empty() {
                self.text.insert(&mut t, e.range.start as u32, &e.insert);
            }
        }
    }

    pub(crate) fn close_group(&mut self) {
        self.undo.reset();
    }

    pub(crate) fn len(&self) -> usize {
        self.text.len(&self.ydoc.transact()) as usize
    }

    #[cfg(test)]
    fn string(&self) -> String {
        use yrs::GetString;
        self.text.get_string(&self.ydoc.transact())
    }
}

impl Doc {
    pub fn share(&mut self) -> Result<(), CollabError> {
        if self.collab.is_some() {
            return Err(CollabError::AlreadyShared);
        }
        if self.read_only {
            return Err(CollabError::ReadOnly);
        }
        if self.text.len() > MAX_SHARED_BYTES {
            return Err(CollabError::TooLarge);
        }
        self.collab = Some(Box::new(Binding::new(&self.text, true)?));
        self.collab_ended = None;
        Ok(())
    }

    pub fn join(&mut self) -> Result<(), CollabError> {
        if self.collab.is_some() {
            return Err(CollabError::AlreadyShared);
        }
        if self.read_only {
            return Err(CollabError::ReadOnly);
        }
        if !self.text.is_empty() {
            return Err(CollabError::NotEmpty);
        }
        self.collab = Some(Box::new(Binding::new("", false)?));
        self.collab_ended = None;
        self.was_guest = true;
        Ok(())
    }

    pub fn unshare(&mut self) {
        self.collab = None;
    }

    pub(crate) fn end_collab(&mut self, why: CollabError) {
        self.collab = None;
        self.collab_ended = Some(why);
    }

    pub fn collab_ended(&self) -> Option<&CollabError> {
        self.collab_ended.as_ref()
    }

    pub fn is_shared(&self) -> bool {
        self.collab.is_some()
    }

    pub fn is_guest(&self) -> bool {
        self.collab.as_ref().is_some_and(|b| !b.host)
    }

    pub fn collab_take_out(&mut self) -> Vec<Outgoing> {
        self.collab
            .as_ref()
            .map(|b| std::mem::take(&mut *b.outbox.lock()))
            .unwrap_or_default()
    }

    pub fn collab_take_updates(&mut self) -> Vec<Vec<u8>> {
        self.collab_take_out()
            .into_iter()
            .map(|o| o.update)
            .collect()
    }

    pub fn collab_set_me(&mut self, me: u64) {
        if let Some(b) = self.collab.as_mut() {
            b.me = me;
        }
    }

    pub fn peer_id(&self) -> Option<u64> {
        self.collab.as_ref().map(|b| b.me).filter(|&me| me != 0)
    }

    pub(crate) fn collab_mark_reverted(&mut self, peers: Vec<u64>, what: String) {
        if let Some(b) = self.collab.as_ref().filter(|b| b.host)
            && let Some(o) = b.outbox.lock().last_mut()
        {
            o.reverted = Some((peers, what));
        }
    }

    pub fn collab_state_vector(&self) -> Result<Vec<u8>, CollabError> {
        let b = self.collab.as_ref().ok_or(CollabError::NotShared)?;
        Ok(b.ydoc.transact().state_vector().encode_v1())
    }

    pub fn collab_diff(&self, sv: &[u8]) -> Result<Vec<u8>, CollabError> {
        let b = self.collab.as_ref().ok_or(CollabError::NotShared)?;
        if sv.len() > MAX_UPDATE_BYTES {
            return Err(CollabError::TooLarge);
        }
        let sv = std::panic::catch_unwind(|| StateVector::decode_v1(sv))
            .map_err(|_| CollabError::Bad("state vector".into()))?
            .map_err(|e| CollabError::Bad(e.to_string()))?;
        Ok(b.ydoc.transact().encode_diff_v1(&sv))
    }

    pub fn collab_sticky(&self, at: usize) -> Option<yrs::StickyIndex> {
        let b = self.collab.as_ref()?;
        b.text.sticky_index(
            &b.ydoc.transact(),
            u32::try_from(at).ok()?,
            yrs::Assoc::After,
        )
    }

    pub fn collab_resolve(&self, pos: &yrs::StickyIndex) -> Option<usize> {
        let b = self.collab.as_ref()?;
        let at = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pos.get_offset(&b.ydoc.transact()).map(|o| o.index as usize)
        }))
        .ok()??;
        Some(self.text.floor_char_boundary(at))
    }

    pub fn collab_receive(&mut self, update: &[u8]) -> Result<(), CollabError> {
        self.collab_receive_from(update, 0)
    }

    pub fn collab_receive_from(&mut self, update: &[u8], peer: u64) -> Result<(), CollabError> {
        if self.collab.is_none() {
            return Err(CollabError::NotShared);
        }
        match decode_update(update) {
            Ok(u) => self.collab_apply(u, peer),
            Err(CollabError::TooLarge) => {
                self.end_collab(CollabError::TooLarge);
                Err(CollabError::TooLarge)
            }
            Err(e) => Err(e),
        }
    }

    pub fn collab_apply_reverted(
        &mut self,
        update: Update,
        by: u64,
        targets: Vec<u64>,
    ) -> Result<Option<Arc<Transaction>>, CollabError> {
        self.history.close_group();
        let before = self.history.last_step();
        let r = self.collab_apply(update, by);
        let after = self
            .history
            .last_step()
            .filter(|a| before.as_ref().is_none_or(|b| !Arc::ptr_eq(a, b)));
        if after.is_some() {
            self.history.mark_undid(targets);
        }
        r.map(|()| after)
    }

    pub fn collab_apply(&mut self, update: Update, peer: u64) -> Result<(), CollabError> {
        let b = self.collab.as_mut().ok_or(CollabError::NotShared)?;
        let merged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            b.ydoc
                .transact_mut_with(&peer_origin(peer)[..])
                .apply_update(update)
                .map_err(|e| CollabError::Bad(e.to_string()))
        }));
        let Ok(merged) = merged else {
            let e = CollabError::Ended(tr("the CRDT failed on a peer's update").into());
            self.end_collab(e.clone());
            return Err(e);
        };
        self.collab_drain(Origin::Remote(0))?;
        merged
    }

    fn collab_drain(&mut self, origin: Origin) -> Result<Option<Transaction>, CollabError> {
        let Some(b) = self.collab.as_ref() else {
            return Ok(None);
        };
        let batches = std::mem::take(&mut *b.inbox.lock());
        let mut last = None;
        let now = std::time::Instant::now();
        for (peer, edits) in batches {
            let tx = edits.map(|edits| Transaction {
                edits,
                select: None,
                origin: peer.map_or(origin, Origin::Remote),
            });
            let from = self.version;
            if let Some((tx, inverse)) =
                tx.and_then(|tx| self.apply_raw(&tx).ok().map(|inv| (tx, inv)))
            {
                if !tx.edits.is_empty() {
                    self.record(from, &tx, inverse, None, now);
                }
                last = Some(tx);
            } else {
                let e = CollabError::Ended(tr("a peer's change does not fit this note").into());
                self.end_collab(e.clone());
                return Err(e);
            }
        }
        if self
            .collab
            .as_ref()
            .is_some_and(|b| b.len() != self.text.len())
        {
            let e = CollabError::Ended(tr("the shared text and the note differ").into());
            self.end_collab(e.clone());
            return Err(e);
        }
        if self.text.len() > MAX_SHARED_BYTES {
            self.end_collab(CollabError::TooLarge);
            return Err(CollabError::TooLarge);
        }
        Ok(last)
    }
}

pub fn decode_update(bytes: &[u8]) -> Result<Update, CollabError> {
    if bytes.len() > MAX_UPDATE_BYTES {
        return Err(CollabError::TooLarge);
    }
    std::panic::catch_unwind(|| Update::decode_v1(bytes))
        .map_err(|_| CollabError::Bad("update".into()))?
        .map_err(|e| CollabError::Bad(e.to_string()))
}

pub(crate) fn step(doc: &mut Doc, redo: bool) -> Option<Applied> {
    let b = doc.collab.as_mut()?;
    let changed = if redo {
        b.undo.redo_blocking()
    } else {
        b.undo.undo_blocking()
    };
    if !changed {
        return None;
    }
    let tx = doc.collab_drain(Origin::Undo).ok()??;
    Some(Applied {
        version: doc.version,
        select: None,
        tx: Some(tx),
    })
}

pub(crate) fn reload(doc: &mut Doc, l: &iron_sheets_core::textio::LoadedText) -> bool {
    let new = &l.text;
    let (p, s) = iron_sheets_md::diff_texts(&doc.text, new);
    let tx = Transaction::one(
        p..doc.text.len() - s,
        &new[p..new.len() - s],
        Origin::Command,
    );
    let ok = !l.lossy && doc.apply(tx).is_ok();
    match doc.collab.as_mut() {
        Some(b) if ok => b.undo.clear_all(),
        _ => doc.end_collab(CollabError::Ended(
            if l.lossy {
                tr("the file on disk is no longer valid text")
            } else {
                tr("the file on disk could not be taken in")
            }
            .into(),
        )),
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::action::{EditAction, perform_at};
    use crate::editor::selection::{Sel, Selections};
    use std::time::{Duration, Instant};

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n.max(1)
        }
    }

    fn mirrored(d: &Doc) -> bool {
        d.collab.as_ref().is_some_and(|b| b.string() == d.text)
    }

    fn pair(text: &str) -> (Doc, Doc) {
        let mut a = Doc::scratch(text);
        a.share().expect("share");
        let mut b = Doc::scratch("");
        b.join().expect("join");
        sync(&mut a, &mut b);
        (a, b)
    }

    fn sync(a: &mut Doc, b: &mut Doc) {
        let d = a
            .collab_diff(&b.collab_state_vector().expect("sv"))
            .expect("diff");
        b.collab_receive(&d).expect("b receives");
        let d = b
            .collab_diff(&a.collab_state_vector().expect("sv"))
            .expect("diff");
        a.collab_receive(&d).expect("a receives");
        a.collab_take_updates();
        b.collab_take_updates();
    }

    fn send(from: &mut Doc, to: &mut Doc) {
        for u in from.collab_take_updates() {
            to.collab_receive(&u).expect("receive");
        }
    }

    fn type_at(d: &mut Doc, at: usize, s: &str, now: Instant) {
        perform_at(
            d,
            &Selections::caret(at),
            &EditAction::Insert(s.into()),
            true,
            now,
        )
        .expect("typed");
    }

    #[test]
    fn delta_becomes_sorted_merged_edits() {
        let d = [
            Delta::Retain(2, None),
            Delta::Deleted(3),
            Delta::Inserted(Out::Any(Any::from("é")), None),
            Delta::Retain(1, None),
            Delta::Inserted(Out::Any(Any::from("x")), None),
        ];
        let e = edits_of(&d).expect("plain text");
        assert_eq!(
            e,
            vec![
                Edit {
                    range: 2..5,
                    insert: "é".into()
                },
                Edit {
                    range: 6..6,
                    insert: "x".into()
                }
            ]
        );
        assert!(edits_of(&[Delta::Inserted(Out::Any(Any::Bool(true)), None)]).is_none());
    }

    #[test]
    fn join_gets_the_text_and_edits_flow_both_ways() {
        let (mut a, mut b) = pair("héllo 字 world\n");
        assert_eq!(b.text, a.text);
        assert!(b.is_dirty(), "the joined copy is unsaved until written");
        let now = Instant::now();
        type_at(&mut a, 0, "A", now);
        let end = b.text.len();
        type_at(&mut b, end, "B", now);
        send(&mut a, &mut b);
        send(&mut b, &mut a);
        assert_eq!(a.text, "Ahéllo 字 world\nB");
        assert_eq!(a.text, b.text);
        assert!(mirrored(&a) && mirrored(&b));
        assert_eq!(b.join(), Err(CollabError::AlreadyShared));
        let mut c = Doc::scratch("x");
        assert_eq!(
            c.join(),
            Err(CollabError::NotEmpty),
            "never merged into an existing text"
        );
    }

    #[test]
    fn remote_edits_are_not_in_the_history_and_undo_takes_own_edits_only() {
        let mut d = Doc::scratch("abc");
        d.apply(Transaction::one(0..0, "x", Origin::Remote(1)))
            .expect("apply");
        assert_eq!(d.history.undo_groups(), 0);

        let (mut a, mut b) = pair("middle");
        let t = Instant::now();
        type_at(&mut a, 0, "aaa ", t);
        send(&mut a, &mut b);
        let end = b.text.len();
        type_at(&mut b, end, " bbb", t);
        send(&mut b, &mut a);
        assert_eq!(a.text, "aaa middle bbb");
        assert_eq!(
            a.history.undo_groups(),
            2,
            "a shared note's history has every step, its own and the peer's"
        );
        let r = a.undo().expect("A undoes");
        assert!(r.tx.is_some_and(|tx| tx.origin == Origin::Undo));
        assert_eq!(a.text, "middle bbb", "only A's own text went");
        send(&mut a, &mut b);
        assert_eq!(b.text, "middle bbb");
        assert!(b.undo().is_some());
        assert_eq!(b.text, "middle");
        assert!(
            b.undo().is_none(),
            "B has nothing else to undo: the join is not an own edit"
        );
        send(&mut b, &mut a);
        assert!(a.redo().is_some());
        send(&mut a, &mut b);
        assert_eq!(
            (a.text.as_str(), b.text.as_str()),
            ("aaa middle", "aaa middle")
        );
        assert!(mirrored(&a) && mirrored(&b));
    }

    const HOST: u64 = 11;
    const BOB: u64 = 22;
    const CLEO: u64 = 33;

    fn trio(text: &str) -> [Doc; 3] {
        let (mut a, mut b) = pair(text);
        let mut c = Doc::scratch("");
        c.join().expect("join");
        sync(&mut a, &mut c);
        for (d, me) in [(&mut a, HOST), (&mut b, BOB), (&mut c, CLEO)] {
            d.collab_set_me(me);
            for (id, name) in [(HOST, "Hana"), (BOB, "Bob"), (CLEO, "Cleo")] {
                if id != me {
                    d.history.name_peer(id, name);
                }
            }
        }
        [a, b, c]
    }

    fn hub(d: &mut [Doc; 3]) -> Vec<Option<Arc<Transaction>>> {
        let mut back = Vec::new();
        for o in d[0].collab_take_out() {
            for g in &mut d[1..] {
                match &o.reverted {
                    None => g.collab_receive_from(&o.update, HOST).expect("receive"),
                    Some((targets, _)) => back.push(
                        g.collab_apply_reverted(
                            decode_update(&o.update).expect("decode"),
                            HOST,
                            targets.clone(),
                        )
                        .expect("reverted"),
                    ),
                }
            }
        }
        for (g, id) in [(1, BOB), (2, CLEO)] {
            for u in d[g].collab_take_updates() {
                d[0].collab_receive_from(&u, id).expect("host receives");
                d[3 - g].collab_receive_from(&u, id).expect("relayed");
            }
        }
        for x in d.iter() {
            assert!(mirrored(x) && x.text == d[0].text);
        }
        back
    }

    fn origins(d: &Doc) -> Vec<Origin> {
        let h = d.history().expect("history");
        (0..h.undo_groups())
            .map(|k| h.undo_step(k).expect("step").origin)
            .collect()
    }

    fn step_of(d: &Doc, o: Origin) -> usize {
        origins(d)
            .iter()
            .rposition(|x| *x == o)
            .expect("a step of that origin")
    }

    fn undo_step(d: &mut Doc, k: usize) -> UndoPlanResult {
        let plan = d.undo_plan(k).expect("plan");
        if !plan.steps.iter().all(|&s| d.may_undo_step(s)) {
            return UndoPlanResult::Refused(plan.steps);
        }
        d.apply_undo_plan(&plan).expect("applied");
        UndoPlanResult::Done
    }

    #[derive(Debug, PartialEq)]
    enum UndoPlanResult {
        Done,
        Refused(Vec<usize>),
    }

    #[test]
    fn every_peers_edits_are_steps_of_their_own_with_its_name() {
        let mut d = trio("one two");
        let t = Instant::now();
        type_at(&mut d[0], 0, "H", t);
        hub(&mut d);
        let end = d[1].text.len();
        type_at(&mut d[1], end, "b", t);
        hub(&mut d);
        let end = d[1].text.len();
        type_at(&mut d[1], end, "o", t + Duration::from_millis(100));
        hub(&mut d);
        type_at(&mut d[2], 1, "c", t);
        hub(&mut d);
        assert_eq!(d[0].text, "Hcone twobo");
        assert_eq!(
            origins(&d[0]),
            vec![Origin::Typing, Origin::Remote(BOB), Origin::Remote(CLEO)],
            "the host sees who made each step; Bob's two updates are one step"
        );
        assert_eq!(
            origins(&d[1]),
            vec![
                Origin::Remote(0),
                Origin::Remote(HOST),
                Origin::Typing,
                Origin::Remote(CLEO)
            ],
            "the note as joined is the guest's first step"
        );
        assert_eq!(d[2].history().and_then(|h| h.peer_name(BOB)), Some("Bob"));
        d[1].undo().expect("Ctrl+Z still takes the own step only");
        hub(&mut d);
        assert_eq!(d[0].text, "Hcone two");
        assert_eq!(
            origins(&d[1]).last(),
            Some(&Origin::Undo),
            "a yrs undo is an own step"
        );
    }

    #[test]
    fn the_host_undoes_a_guests_older_step_and_the_guest_takes_it_back() {
        let mut d = trio("one two three");
        let t = Instant::now();
        type_at(&mut d[1], 3, " B", t);
        hub(&mut d);
        let end = d[2].text.len();
        type_at(&mut d[2], end, " C", t);
        hub(&mut d);
        let k = step_of(&d[0], Origin::Remote(BOB));
        assert_eq!(undo_step(&mut d[0], k), UndoPlanResult::Done);
        d[0].history.mark_undid(vec![BOB]);
        d[0].collab_mark_reverted(vec![BOB], "+0 -2 \"B\"".into());
        let back = hub(&mut d);
        assert_eq!(d[1].text, "one two three C", "undone for everyone");
        let Some(Some(step)) = back.first().cloned() else {
            panic!("Bob's copy knows the host's step")
        };
        let mine = d[1]
            .history()
            .expect("history")
            .position_of(&step)
            .expect("found");
        let theirs = step_of(&d[2], Origin::Remote(HOST));
        assert_eq!(
            d[2].history()
                .and_then(|h| h.undo_step(theirs))
                .map(|s| s.undid.to_vec()),
            Some(vec![BOB]),
            "everyone's timeline knows whose change the host undid"
        );
        assert!(d[1].may_undo_step(mine), "Bob may take it back");
        assert!(!d[2].may_undo_step(theirs), "Cleo may not");
        assert_eq!(undo_step(&mut d[1], mine), UndoPlanResult::Done);
        hub(&mut d);
        assert_eq!(d[2].text, "one B two three C", "taken back for everyone");
    }

    #[test]
    fn take_back_after_someone_else_edited_the_same_place_is_refused() {
        let mut d = trio("one two");
        type_at(&mut d[1], 3, " B", Instant::now());
        hub(&mut d);
        let k = step_of(&d[0], Origin::Remote(BOB));
        undo_step(&mut d[0], k);
        d[0].collab_mark_reverted(vec![BOB], String::new());
        let step = hub(&mut d)[0].clone().expect("step");
        type_at(&mut d[2], 4, "!", Instant::now());
        hub(&mut d);
        let mine = d[1]
            .history()
            .expect("h")
            .position_of(&step)
            .expect("found");
        assert!(matches!(
            undo_step(&mut d[1], mine),
            UndoPlanResult::Refused(s) if s.len() == 2
        ));
        assert_eq!(d[1].text, "one !two", "nothing applied");
    }

    #[test]
    fn a_guest_undoes_its_own_older_step_but_never_anothers() {
        let mut d = trio("alpha beta");
        let t = Instant::now();
        type_at(&mut d[1], 0, "1 ", t);
        hub(&mut d);
        type_at(&mut d[2], 7, "c", t);
        hub(&mut d);
        let end = d[1].text.len();
        type_at(&mut d[1], end, " 2", t + Duration::from_secs(5));
        hub(&mut d);
        assert_eq!(d[0].text, "1 alphac beta 2");
        let own = d[1].history().expect("h").undo_groups() - 3;
        assert_eq!(origins(&d[1])[own], Origin::Typing);
        assert_eq!(undo_step(&mut d[1], own), UndoPlanResult::Done);
        hub(&mut d);
        assert_eq!(
            d[2].text, "alphac beta 2",
            "the older own step went, the later stayed"
        );
        let cleo = step_of(&d[1], Origin::Remote(CLEO));
        assert!(!d[1].may_undo_step(cleo));
        assert!(
            d[0].may_undo_step(step_of(&d[0], Origin::Remote(CLEO))),
            "the host may"
        );
    }

    #[test]
    fn the_host_keeps_everyones_steps_in_its_sidecar_and_a_guest_writes_none() {
        let d = tempfile::tempdir().expect("tmp");
        let (pa, pb, hist) = (
            d.path().join("host.md"),
            d.path().join("guest.md"),
            d.path().join("cache/history"),
        );
        std::fs::write(&pa, "one").expect("write");
        std::fs::write(&pb, "").expect("write");
        let waker: Arc<dyn crate::platform::Waker> = Arc::new(crate::test_support::NoopWaker);
        let store = || {
            let mut s = crate::docs::DocStore::new(d.path().join("untitled"));
            s.set_undo_dir(Some(hist.clone()), &waker);
            s
        };
        let mut s = store();
        s.open(&pa).expect("open").share().expect("share");
        s.open(&pb).expect("open").join().expect("join");
        s.wait_undo();
        let sv = s.get(&pb).expect("b").collab_state_vector().expect("sv");
        let diff = s.get(&pa).expect("a").collab_diff(&sv).expect("diff");
        s.get_mut(&pb)
            .expect("b")
            .collab_receive(&diff)
            .expect("join");
        let b = s.get_mut(&pb).expect("b");
        b.collab_take_updates();
        b.apply_edit(3..3, " two").then_some(()).expect("edit");
        let a = s.get_mut(&pa).expect("a");
        a.history.name_peer(BOB, "Bob");
        for u in s.get_mut(&pb).expect("b").collab_take_updates() {
            s.get_mut(&pa)
                .expect("a")
                .collab_receive_from(&u, BOB)
                .expect("receive");
        }
        assert!(s.save(&pa).expect("save") && s.save(&pb).expect("save"));
        assert!(
            !crate::undo_store::sidecar(&hist, &pb).exists(),
            "a guest's copy leaves no history behind"
        );
        s.get_mut(&pa).expect("a").unshare();
        drop(s);
        let mut s = store();
        s.open(&pa).expect("open");
        s.wait_undo();
        let h = s.get(&pa).and_then(Doc::history).expect("history");
        let last = h.undo_step(h.undo_groups() - 1).expect("step");
        assert_eq!(
            (last.origin, h.peer_name(BOB)),
            (Origin::Remote(BOB), Some("Bob"))
        );
        s.get_mut(&pa)
            .expect("a")
            .undo()
            .expect("undo after the session");
        assert_eq!(s.get(&pa).expect("a").text, "one");
    }

    #[test]
    fn a_former_guests_copy_never_writes_history_even_after_the_session_ends() {
        let d = tempfile::tempdir().expect("tmp");
        let (pa, pb, hist) = (
            d.path().join("host.md"),
            d.path().join("guest.md"),
            d.path().join("cache/history"),
        );
        std::fs::write(&pa, "secret").expect("write");
        std::fs::write(&pb, "").expect("write");
        let waker: Arc<dyn crate::platform::Waker> = Arc::new(crate::test_support::NoopWaker);
        let mut s = crate::docs::DocStore::new(d.path().join("untitled"));
        s.set_undo_dir(Some(hist.clone()), &waker);
        s.open(&pa).expect("open").share().expect("share");
        s.open(&pb).expect("open").join().expect("join");
        s.wait_undo();
        let sv = s.get(&pb).expect("b").collab_state_vector().expect("sv");
        let diff = s.get(&pa).expect("a").collab_diff(&sv).expect("diff");
        let b = s.get_mut(&pb).expect("b");
        b.collab_receive(&diff).expect("join");
        b.end_collab(CollabError::Ended("host left".into()));
        b.apply_edit(6..6, "!").then_some(()).expect("edit");
        assert!(s.save(&pb).expect("save"));
        assert!(!crate::undo_store::sidecar(&hist, &pb).exists());
        let b = s.get_mut(&pb).expect("b");
        b.share().expect("share as host");
        b.apply_edit(7..7, "?").then_some(()).expect("edit");
        assert!(s.save(&pb).expect("save"));
        assert!(!crate::undo_store::sidecar(&hist, &pb).exists());
        let b = s.get_mut(&pb).expect("b");
        b.undo().expect("undo stays in memory");
        assert_eq!(b.text, "secret!");
    }

    #[test]
    fn undo_groups_close_on_request() {
        let (mut a, _b) = pair("");
        let t = Instant::now();
        type_at(&mut a, 0, "a", t);
        a.close_history_group();
        type_at(&mut a, 1, "b", t + Duration::from_millis(10));
        a.undo().expect("undo");
        assert_eq!(a.text, "a");
        type_at(&mut a, 1, "bc", t);
        perform_at(
            &mut a,
            &Selections::caret(3),
            &EditAction::Paste("PASTE".into()),
            true,
            t,
        )
        .expect("paste");
        type_at(&mut a, 8, " ", t);
        type_at(&mut a, 9, "d", t);
        for want in ["abcPASTE ", "abcPASTE", "abc", "a"] {
            a.undo().expect("undo");
            assert_eq!(a.text, want);
        }
        type_at(&mut a, 1, "x", t + Duration::from_secs(10));
        type_at(&mut a, 2, "y", t + Duration::from_millis(10_500));
        type_at(&mut a, 3, "z", t + Duration::from_secs(12));
        a.undo().expect("undo");
        assert_eq!(a.text, "axy", "2 s later: a step of its own");
        a.undo().expect("undo");
        assert_eq!(a.text, "a", "0.5 s apart: one step");
    }

    #[test]
    fn own_edits_stay_under_the_cap_and_a_peer_above_it_ends_the_session() {
        let (mut a, _b) = pair(&"a".repeat(MAX_SHARED_BYTES - 2));
        assert_eq!(
            a.apply(Transaction::one(0..0, "xyz", Origin::Paste)).err(),
            Some(crate::editor::transaction::EditError::TooLarge)
        );
        assert!(a.apply(Transaction::one(0..0, "xy", Origin::Paste)).is_ok());
        assert!(a.is_shared());
        let (mut c, _d) = pair("x");
        assert_eq!(
            c.collab_receive(&vec![0; MAX_UPDATE_BYTES + 1]),
            Err(CollabError::TooLarge)
        );
        assert!(
            !c.is_shared() && c.collab_ended() == Some(&CollabError::TooLarge),
            "a dropped update would stall every later one"
        );
    }

    #[test]
    fn selections_of_every_tab_follow_remote_edits() {
        let (mut a, mut b) = pair("alpha beta gamma");
        let mut t1 = crate::tabs::Tab::new(1, a.path.clone());
        let mut t2 = crate::tabs::Tab::new(2, a.path.clone());
        t1.set_sel(Selections::caret(11));
        t2.set_sel(Selections::new(vec![Sel::new(6, 10)], 0));
        t1.sel_version = a.version;
        t2.sel_version = a.version;
        type_at(&mut b, 0, "π ", Instant::now());
        perform_at(
            &mut b,
            &Selections::new(vec![Sel::new(9, 13)], 0),
            &EditAction::Insert("BETA".into()),
            true,
            Instant::now(),
        )
        .expect("replace");
        send(&mut b, &mut a);
        assert_eq!(a.text, "π alpha BETA gamma");
        t1.composition = Some(crate::editor::ime::Composition {
            at: 11,
            text: "か".into(),
            cursor: None,
        });
        t1.follow(&a);
        t2.follow(&a);
        assert_eq!(
            t1.composition.as_ref().map(|c| &a.text[c.at..]),
            Some("gamma"),
            "the preedit stays before gamma"
        );
        assert_eq!(&a.text[t1.sel.primary().head..], "gamma");
        assert_eq!(
            t2.sel.primary().range(),
            9..13,
            "the replaced word stays selected"
        );
    }

    #[test]
    fn a_peers_position_stays_on_its_character_through_edits_on_both_sides() {
        let (mut a, mut b) = pair("alpha gamma");
        let pos = a.collab_sticky(6).expect("pos");
        let end = a.collab_sticky(a.text.len()).expect("end");
        assert_eq!(
            (b.collab_resolve(&pos), b.collab_resolve(&end)),
            (Some(6), Some(11))
        );
        type_at(&mut a, 0, "π ", Instant::now());
        send(&mut a, &mut b);
        type_at(&mut b, 3, "beta ", Instant::now());
        assert_eq!(
            &b.text[b.collab_resolve(&pos).expect("resolved")..],
            "gamma"
        );
        assert_eq!(b.collab_resolve(&end), Some(b.text.len()));
        let n = a.text.len();
        type_at(&mut a, n, "!", Instant::now());
        let unseen = a.collab_sticky(a.text.len() - 1).expect("pos");
        assert_eq!(b.collab_resolve(&unseen), None);
        let (c, _d) = pair("other");
        assert_eq!(b.collab_resolve(&c.collab_sticky(2).expect("pos")), None);
    }

    #[test]
    fn crlf_notes_keep_their_own_line_ending_on_save() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (pa, pb) = (dir.path().join("host.md"), dir.path().join("guest.md"));
        std::fs::write(&pa, "\u{feff}one\r\ntwo\r\n").expect("write");
        std::fs::write(&pb, "").expect("write");
        let mut s = crate::docs::DocStore::default();
        s.open(&pa).expect("open a").share().expect("share");
        s.open(&pb).expect("open b").join().expect("join");
        let (sa, sb) = (
            s.get(&pa).expect("a").collab_state_vector().expect("sv"),
            s.get(&pb).expect("b").collab_state_vector().expect("sv"),
        );
        let d = s.get(&pa).expect("a").collab_diff(&sb).expect("diff");
        s.get_mut(&pb)
            .expect("b")
            .collab_receive(&d)
            .expect("receive");
        let d = s.get(&pb).expect("b").collab_diff(&sa).expect("diff");
        s.get_mut(&pa)
            .expect("a")
            .collab_receive(&d)
            .expect("receive");
        assert_eq!(
            s.get(&pb).expect("b").text,
            "one\ntwo\n",
            "the shared text is LF without BOM"
        );
        let b = s.get_mut(&pb).expect("b");
        b.collab_take_updates();
        b.apply_edit(4..4, "1.5\n").then_some(()).expect("edit");
        for u in b.collab_take_updates() {
            s.get_mut(&pa)
                .expect("a")
                .collab_receive(&u)
                .expect("receive");
        }
        s.save(&pa).expect("save a");
        s.save(&pb).expect("save b");
        assert_eq!(
            std::fs::read_to_string(&pa).expect("read"),
            "\u{feff}one\r\n1.5\r\ntwo\r\n"
        );
        assert_eq!(
            std::fs::read_to_string(&pb).expect("read"),
            "one\n1.5\ntwo\n"
        );
        std::fs::write(&pa, "one\r\n1.5\r\ntwo\r\nthree\r\n").expect("write");
        s.reload(&pa).expect("reload");
        assert!(s.get(&pa).expect("a").is_shared());
        for u in s.get_mut(&pa).expect("a").collab_take_updates() {
            s.get_mut(&pb)
                .expect("b")
                .collab_receive(&u)
                .expect("receive");
        }
        assert_eq!(s.get(&pb).expect("b").text, "one\n1.5\ntwo\nthree\n");
        assert!(
            s.get_mut(&pa).expect("a").undo().is_none(),
            "a reload is not undoable"
        );
        std::fs::write(&pa, b"one\xff\n").expect("write");
        s.reload(&pa).expect("reload");
        let a = s.get(&pa).expect("a");
        assert!(a.read_only && !a.is_shared());
    }

    #[test]
    fn hostile_bytes_never_panic_and_keep_the_note() {
        let (mut a, _b) = pair("keep me");
        let mut r = Lcg(7);
        for n in 0..300 {
            let bytes: Vec<u8> = (0..r.next(64)).map(|_| r.next(256) as u8).collect();
            let _ = a.collab_receive(&bytes);
            let _ = a.collab_diff(&bytes);
            if !a.is_shared() {
                a.share().expect("share again");
            }
            assert_eq!(a.text, "keep me", "case {n}");
        }
        let (mut a, mut b) = pair("x");
        type_at(&mut b, 1, "yz", Instant::now());
        let u = b.collab_take_updates().concat();
        for cut in 0..u.len() {
            let _ = a.collab_receive(&u[..cut]);
        }
        assert_eq!(a.text, "x");
        assert!(mirrored(&a));
        let mut big = Doc::scratch(&"a".repeat(MAX_SHARED_BYTES + 1));
        assert_eq!(big.share(), Err(CollabError::TooLarge));
    }

    #[test]
    fn peers_converge_under_random_interleavings() {
        const BITS: [&str; 12] = [
            "a", "word ", " ", "\n", "é", "字", "🦀", "\r\n", "ab\ncd", "ß", "\t", "x",
        ];
        for seed in 0..40u64 {
            let mut r = Lcg(seed + 1);
            let n = 2 + r.next(3);
            let mut peers = vec![Doc::scratch("start 🦀 text\n")];
            peers[0].share().expect("share");
            for _ in 1..n {
                let mut d = Doc::scratch("");
                d.join().expect("join");
                let u = peers[0]
                    .collab_diff(&d.collab_state_vector().expect("sv"))
                    .expect("diff");
                d.collab_receive(&u).expect("receive");
                peers.push(d);
            }
            let mut wire: Vec<(usize, Vec<u8>)> = Vec::new();
            let mut t = Instant::now();
            for step in 0..150 {
                let p = r.next(n);
                let d = &mut peers[p];
                let a = d.text.floor_char_boundary(r.next(d.text.len() + 1));
                let b = d.text.floor_char_boundary(a + r.next(6));
                let ins: String = (0..r.next(3))
                    .map(|_| BITS[r.next(BITS.len())])
                    .collect::<String>()
                    .replace("\r\n", "\n");
                t += Duration::from_millis(r.next(1500) as u64);
                match r.next(10) {
                    0 => {
                        d.undo();
                    }
                    1 => {
                        d.redo();
                    }
                    _ => {
                        perform_at(
                            d,
                            &Selections::new(vec![Sel::new(a, b)], 0),
                            &EditAction::Insert(ins),
                            true,
                            t,
                        )
                        .expect("edit");
                    }
                }
                assert!(mirrored(d), "seed {seed} step {step}: own edit mirrored");
                for u in d.collab_take_updates() {
                    for to in (0..n).filter(|&to| to != p) {
                        match r.next(10) {
                            0 => {}
                            1 => wire.extend([(to, u.clone()), (to, u.clone())]),
                            _ => wire.push((to, u.clone())),
                        }
                    }
                }
                for _ in 0..r.next(wire.len() + 1) {
                    let (to, u) = wire.swap_remove(r.next(wire.len()));
                    peers[to].collab_receive(&u).expect("receive");
                    assert!(
                        mirrored(&peers[to]),
                        "seed {seed} step {step}: remote edit applied"
                    );
                }
            }
            for (to, u) in wire.drain(..) {
                peers[to].collab_receive(&u).expect("receive");
            }
            for i in 1..n {
                let (h, rest) = peers.split_at_mut(i);
                sync(&mut h[0], &mut rest[0]);
            }
            for i in 1..n {
                let (h, rest) = peers.split_at_mut(i);
                sync(&mut h[0], &mut rest[0]);
            }
            for d in &peers {
                assert_eq!(d.text, peers[0].text, "seed {seed}: converged");
                assert!(mirrored(d) && !d.text.contains('\r'), "seed {seed}");
            }
        }
    }
}
