//! File transfer in both directions (docs/PROTOCOL.md "Files").
//!
//! `FileOffer` -> `FileAccept` -> `FileChunk`s (64 KiB, at most 4 MiB unacknowledged) -> `FileEnd`; the receiver
//! acknowledges every 1 MiB and once more with the full size after the file is renamed into place. Data goes to a
//! hidden temporary name first. When a path fails, chunks may be lost: senders rewind to the last acknowledged
//! offset, receivers repeat their position, duplicates are skipped and chunks past a gap are dropped.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rc_proto::msg::{FileDest, Msg};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::api::{FileTransfer, TransferDirection, TransferStatus};
use crate::channel::Outbox;

pub(crate) const CHUNK: usize = 64 * 1024;
pub(crate) const WINDOW: u64 = 4 * 1024 * 1024;
pub(crate) const ACK_EVERY: u64 = 1024 * 1024;
const OFFER_TIMEOUT: Duration = Duration::from_secs(60);
const STALL: Duration = Duration::from_secs(15);
const MAX_STALLS: u32 = 4;
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

pub(crate) type FileEvents = Arc<dyn Fn(FileTransfer) + Send + Sync>;

enum OutCtl {
    Accept,
    Reject(String),
    Ack(u64),
    Cancel(String),
    Rewind,
    LocalCancel,
}

enum InMsg {
    Chunk { offset: u64, data: Vec<u8> },
    End,
    Cancel(String),
    LocalCancel,
    Reack,
}

/// All transfers of one session.
pub(crate) struct Files {
    outbox: Outbox,
    events: FileEvents,
    outgoing: HashMap<u32, mpsc::UnboundedSender<OutCtl>>,
    incoming: HashMap<u32, mpsc::Sender<InMsg>>,
    /// Finished incoming transfers (id -> size), so a repeated `FileEnd` after a path failure still gets its ack.
    completed: Arc<Mutex<HashMap<u32, u64>>>,
}

impl Drop for Files {
    fn drop(&mut self) {
        for tx in self.incoming.values() {
            let _ = tx.try_send(InMsg::Cancel("session ended".into()));
        }
        for tx in self.outgoing.values() {
            let _ = tx.send(OutCtl::Cancel("session ended".into()));
        }
    }
}

impl Files {
    pub fn new(outbox: Outbox, events: FileEvents) -> Self {
        Self {
            outbox,
            events,
            outgoing: HashMap::new(),
            incoming: HashMap::new(),
            completed: Arc::default(),
        }
    }

    fn prune(&mut self) {
        self.outgoing.retain(|_, tx| !tx.is_closed());
        self.incoming.retain(|_, tx| !tx.is_closed());
    }

    pub fn is_active(&self, id: u32) -> bool {
        self.outgoing.get(&id).is_some_and(|t| !t.is_closed())
            || self.incoming.get(&id).is_some_and(|t| !t.is_closed())
    }

    /// Offers a local file to the peer. `answer_fetch`: this answers the peer's `FetchFile`, so failures to open
    /// the file are reported with `FileReject`.
    pub fn send_file(&mut self, id: u32, path: PathBuf, dest: FileDest, answer_fetch: bool) {
        self.prune();
        let (tx, rx) = mpsc::unbounded_channel();
        self.outgoing.insert(id, tx);
        tokio::spawn(run_outgoing(
            id,
            path,
            dest,
            answer_fetch,
            self.outbox.clone(),
            rx,
            self.events.clone(),
        ));
    }

    /// Accepts an offered file into `dir`.
    pub fn receive(&mut self, id: u32, name: String, size: u64, dir: PathBuf) {
        self.prune();
        let (tx, rx) = mpsc::channel(256);
        self.incoming.insert(id, tx);
        tokio::spawn(run_incoming(
            id,
            name,
            size,
            dir,
            self.outbox.clone(),
            rx,
            self.events.clone(),
            self.completed.clone(),
        ));
    }

    /// Routes transfer messages from the peer. Returns false for messages that are not about transfers in progress.
    pub fn on_msg(&mut self, msg: &Msg) -> bool {
        match msg {
            Msg::FileAccept { id } => self.to_out(*id, OutCtl::Accept),
            Msg::FileReject { id, reason } => self.to_out(*id, OutCtl::Reject(reason.clone())),
            Msg::FileAck { id, received } => self.to_out(*id, OutCtl::Ack(*received)),
            Msg::FileChunk { id, offset, data } => {
                if let Some(tx) = self.incoming.get(id) {
                    if tx
                        .try_send(InMsg::Chunk {
                            offset: *offset,
                            data: data.clone(),
                        })
                        .is_err()
                        && !tx.is_closed()
                    {
                        tracing::warn!(id, "peer ignores the transfer window, cancelling");
                        let _ = self.outbox.try_send(Msg::FileCancel {
                            id: *id,
                            reason: "flow control violated".into(),
                        });
                        let _ = tx.try_send(InMsg::LocalCancel);
                    }
                    true
                } else {
                    self.ack_completed(*id)
                }
            }
            Msg::FileEnd { id } => {
                if let Some(tx) = self.incoming.get(id) {
                    let _ = tx.try_send(InMsg::End);
                    true
                } else {
                    self.ack_completed(*id)
                }
            }
            Msg::FileCancel { id, reason } => {
                let a = self.to_out(*id, OutCtl::Cancel(reason.clone()));
                let b = match self.incoming.get(id) {
                    Some(tx) => {
                        let _ = tx.try_send(InMsg::Cancel(reason.clone()));
                        true
                    }
                    None => false,
                };
                a || b
            }
            _ => false,
        }
    }

    fn ack_completed(&self, id: u32) -> bool {
        match self.completed.lock().get(&id) {
            Some(size) => {
                let _ = self.outbox.try_send(Msg::FileAck {
                    id,
                    received: *size,
                });
                true
            }
            None => false,
        }
    }

    fn to_out(&self, id: u32, c: OutCtl) -> bool {
        match self.outgoing.get(&id) {
            Some(tx) => tx.send(c).is_ok(),
            None => false,
        }
    }

    /// Cancels a transfer from this side.
    pub fn cancel(&mut self, id: u32) -> bool {
        if self.to_out(id, OutCtl::LocalCancel) {
            return true;
        }
        match self.incoming.get(&id) {
            Some(tx) => tx.try_send(InMsg::LocalCancel).is_ok(),
            None => false,
        }
    }

    pub fn cancel_all(&mut self) {
        let ids: Vec<u32> = self
            .outgoing
            .keys()
            .chain(self.incoming.keys())
            .copied()
            .collect();
        for id in ids {
            self.cancel(id);
        }
    }

    /// After a path failure: senders resend from the last acknowledged offset, receivers repeat their position.
    pub fn on_path_failure(&mut self) {
        self.prune();
        for tx in self.outgoing.values() {
            let _ = tx.send(OutCtl::Rewind);
        }
        for tx in self.incoming.values() {
            let _ = tx.try_send(InMsg::Reack);
        }
    }
}

struct Progress {
    t: FileTransfer,
    events: FileEvents,
    last: Instant,
}

impl Progress {
    fn new(t: FileTransfer, events: FileEvents) -> Self {
        let p = Self {
            t,
            events,
            last: Instant::now(),
        };
        (p.events)(p.t.clone());
        p
    }

    fn status(&mut self, s: TransferStatus) {
        self.t.status = s;
        self.last = Instant::now();
        (self.events)(self.t.clone());
    }

    fn fail(&mut self, s: TransferStatus, error: impl Into<String>) {
        self.t.error = Some(error.into());
        self.status(s);
    }

    fn progress(&mut self, transferred: u64) {
        self.t.transferred = transferred;
        if self.last.elapsed() >= PROGRESS_EVERY {
            self.last = Instant::now();
            (self.events)(self.t.clone());
        }
    }
}

async fn read_chunk(file: &mut tokio::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let r = file.read(&mut buf[n..]).await?;
        if r == 0 {
            break;
        }
        n += r;
    }
    Ok(n)
}

async fn run_outgoing(
    id: u32,
    path: PathBuf,
    dest: FileDest,
    answer_fetch: bool,
    outbox: Outbox,
    mut ctl: mpsc::UnboundedReceiver<OutCtl>,
    events: FileEvents,
) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let mut p = Progress::new(
        FileTransfer {
            id,
            name: name.clone(),
            size: 0,
            transferred: 0,
            direction: TransferDirection::Upload,
            status: TransferStatus::Waiting,
            path: Some(path.to_string_lossy().into_owned()),
            error: None,
        },
        events,
    );
    let opened = async {
        let f = tokio::fs::File::open(&path).await?;
        let meta = f.metadata().await?;
        if !meta.is_file() {
            return Err(std::io::Error::other("not a regular file"));
        }
        Ok((f, meta.len()))
    }
    .await;
    let (mut file, size) = match opened {
        Ok(v) => v,
        Err(e) => {
            if answer_fetch {
                outbox
                    .send(Msg::FileReject {
                        id,
                        reason: e.to_string(),
                    })
                    .await;
            }
            p.fail(TransferStatus::Failed, e.to_string());
            return;
        }
    };
    p.t.size = size;
    if !outbox
        .send(Msg::FileOffer {
            id,
            name,
            size,
            dest,
        })
        .await
    {
        p.fail(TransferStatus::Failed, "session ended");
        return;
    }
    match tokio::time::timeout(OFFER_TIMEOUT, async {
        loop {
            match ctl.recv().await {
                Some(OutCtl::Accept) => return Ok(()),
                Some(OutCtl::Reject(r)) => return Err((TransferStatus::Failed, r)),
                Some(OutCtl::Cancel(r)) => return Err((TransferStatus::Cancelled, r)),
                Some(OutCtl::LocalCancel) => {
                    outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "cancelled".into(),
                        })
                        .await;
                    return Err((TransferStatus::Cancelled, "cancelled".into()));
                }
                Some(_) => {}
                None => return Err((TransferStatus::Failed, "session ended".into())),
            }
        }
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err((s, r))) => return p.fail(s, r),
        Err(_) => {
            outbox.try_send(Msg::FileCancel {
                id,
                reason: "not accepted in time".into(),
            });
            return p.fail(TransferStatus::Failed, "the peer did not accept the file");
        }
    }
    p.status(TransferStatus::Active);

    let mut buf = vec![0u8; CHUNK];
    let (mut sent, mut acked, mut pos) = (0u64, 0u64, 0u64);
    let mut end_sent = false;
    let mut stalls = 0;
    loop {
        // Fill the window, reacting to control messages between chunks.
        while sent < size && sent - acked < WINDOW {
            while let Ok(c) = ctl.try_recv() {
                match c {
                    OutCtl::Ack(r) => {
                        acked = acked.max(r.min(size));
                        sent = sent.max(acked);
                        p.progress(acked);
                    }
                    OutCtl::Rewind => {
                        sent = acked;
                        end_sent = false;
                    }
                    OutCtl::Cancel(r) => return p.fail(TransferStatus::Cancelled, r),
                    OutCtl::LocalCancel => {
                        outbox
                            .send(Msg::FileCancel {
                                id,
                                reason: "cancelled".into(),
                            })
                            .await;
                        return p.fail(TransferStatus::Cancelled, "cancelled");
                    }
                    OutCtl::Accept | OutCtl::Reject(_) => {}
                }
            }
            if sent >= size {
                break;
            }
            if pos != sent {
                if let Err(e) = file.seek(SeekFrom::Start(sent)).await {
                    outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "read error".into(),
                        })
                        .await;
                    return p.fail(TransferStatus::Failed, e.to_string());
                }
            }
            let want = ((size - sent) as usize).min(CHUNK);
            let n = match read_chunk(&mut file, &mut buf[..want]).await {
                Ok(n) if n == want => n,
                Ok(_) => {
                    outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "file changed while sending".into(),
                        })
                        .await;
                    return p.fail(TransferStatus::Failed, "file changed while sending");
                }
                Err(e) => {
                    outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "read error".into(),
                        })
                        .await;
                    return p.fail(TransferStatus::Failed, e.to_string());
                }
            };
            if !outbox
                .bulk(Msg::FileChunk {
                    id,
                    offset: sent,
                    data: buf[..n].to_vec(),
                })
                .await
            {
                return p.fail(TransferStatus::Failed, "session ended");
            }
            sent += n as u64;
            pos = sent;
        }
        if sent >= size && !end_sent {
            if !outbox.bulk(Msg::FileEnd { id }).await {
                return p.fail(TransferStatus::Failed, "session ended");
            }
            end_sent = true;
        }
        match tokio::time::timeout(STALL, ctl.recv()).await {
            Ok(Some(OutCtl::Ack(r))) => {
                stalls = 0;
                if r >= size && end_sent {
                    p.t.transferred = size;
                    return p.status(TransferStatus::Done);
                }
                acked = acked.max(r.min(size));
                sent = sent.max(acked);
                p.progress(acked);
            }
            Ok(Some(OutCtl::Rewind)) => {
                sent = acked;
                end_sent = false;
            }
            Ok(Some(OutCtl::Cancel(r))) => return p.fail(TransferStatus::Cancelled, r),
            Ok(Some(OutCtl::LocalCancel)) => {
                outbox
                    .send(Msg::FileCancel {
                        id,
                        reason: "cancelled".into(),
                    })
                    .await;
                return p.fail(TransferStatus::Cancelled, "cancelled");
            }
            Ok(Some(_)) => {}
            Ok(None) => return p.fail(TransferStatus::Failed, "session ended"),
            Err(_) => {
                stalls += 1;
                if stalls > MAX_STALLS {
                    outbox
                        .send(Msg::FileCancel {
                            id,
                            reason: "transfer stalled".into(),
                        })
                        .await;
                    return p.fail(TransferStatus::Failed, "transfer stalled");
                }
                tracing::debug!(
                    id,
                    acked,
                    sent,
                    "file transfer stalled, resending from the last ack"
                );
                sent = acked;
                end_sent = false;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_incoming(
    id: u32,
    name: String,
    size: u64,
    dir: PathBuf,
    outbox: Outbox,
    mut rx: mpsc::Receiver<InMsg>,
    events: FileEvents,
    completed: Arc<Mutex<HashMap<u32, u64>>>,
) {
    let safe = sanitize_name(&name);
    let mut p = Progress::new(
        FileTransfer {
            id,
            name: safe.clone(),
            size,
            transferred: 0,
            direction: TransferDirection::Download,
            status: TransferStatus::Waiting,
            path: None,
            error: None,
        },
        events,
    );
    let temp = dir.join(format!(".{safe}.{id}.rcpart"));
    let created = async {
        tokio::fs::create_dir_all(&dir).await?;
        tokio::fs::File::create(&temp).await
    }
    .await;
    let mut file = match created {
        Ok(f) => f,
        Err(e) => {
            outbox
                .send(Msg::FileReject {
                    id,
                    reason: format!("cannot write: {e}"),
                })
                .await;
            return p.fail(TransferStatus::Failed, e.to_string());
        }
    };
    if !outbox.send(Msg::FileAccept { id }).await {
        let _ = tokio::fs::remove_file(&temp).await;
        return p.fail(TransferStatus::Failed, "session ended");
    }
    p.status(TransferStatus::Active);
    let mut received = 0u64;
    let mut next_ack = ACK_EVERY;
    let mut last_nack: Option<Instant> = None;

    let outcome: Result<PathBuf, (TransferStatus, String, bool)> = loop {
        let msg = match tokio::time::timeout(IDLE_TIMEOUT, rx.recv()).await {
            Ok(Some(m)) => m,
            Ok(None) => break Err((TransferStatus::Failed, "session ended".into(), false)),
            Err(_) => break Err((TransferStatus::Failed, "timed out".into(), true)),
        };
        match msg {
            InMsg::Chunk { offset, data } => {
                if offset > received {
                    if last_nack.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
                        last_nack = Some(Instant::now());
                        outbox.try_send(Msg::FileAck { id, received });
                    }
                    continue;
                }
                let skip = (received - offset) as usize;
                if skip >= data.len() {
                    continue;
                }
                let part = &data[skip..];
                if received + part.len() as u64 > size {
                    break Err((
                        TransferStatus::Failed,
                        "peer sent more data than announced".into(),
                        true,
                    ));
                }
                if let Err(e) = file.write_all(part).await {
                    break Err((TransferStatus::Failed, format!("write error: {e}"), true));
                }
                received += part.len() as u64;
                if received >= next_ack && received < size {
                    next_ack = (received / ACK_EVERY + 1) * ACK_EVERY;
                    outbox.send(Msg::FileAck { id, received }).await;
                }
                p.progress(received);
            }
            InMsg::End => {
                if received != size {
                    outbox.try_send(Msg::FileAck { id, received });
                    continue;
                }
                let finished = async {
                    file.flush().await?;
                    file.sync_all().await?;
                    drop(file);
                    let dir2 = dir.clone();
                    let temp2 = temp.clone();
                    let safe2 = safe.clone();
                    tokio::task::spawn_blocking(move || {
                        let target = unique_path(&dir2, &safe2);
                        std::fs::rename(&temp2, &target)?;
                        Ok::<_, std::io::Error>(target)
                    })
                    .await
                    .map_err(std::io::Error::other)?
                }
                .await;
                match finished {
                    Ok(target) => break Ok(target),
                    Err(e) => {
                        break Err((TransferStatus::Failed, format!("could not save: {e}"), true));
                    }
                }
            }
            InMsg::Cancel(r) => break Err((TransferStatus::Cancelled, r, false)),
            InMsg::LocalCancel => break Err((TransferStatus::Cancelled, "cancelled".into(), true)),
            InMsg::Reack => {
                outbox.try_send(Msg::FileAck { id, received });
            }
        }
    };
    match outcome {
        Ok(target) => {
            completed.lock().insert(id, size);
            outbox.send(Msg::FileAck { id, received: size }).await;
            p.t.transferred = size;
            p.t.path = Some(target.to_string_lossy().into_owned());
            p.status(TransferStatus::Done);
        }
        Err((status, reason, tell_peer)) => {
            let _ = tokio::fs::remove_file(&temp).await;
            if tell_peer {
                outbox
                    .send(Msg::FileCancel {
                        id,
                        reason: reason.clone(),
                    })
                    .await;
            }
            p.fail(status, reason);
        }
    }
}

/// A file name that is safe to create in a folder on any OS: last path component only, no reserved
/// characters or device names, at most 200 bytes.
pub(crate) fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if s.len() > 200 {
        let mut cut = 200;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    if s.is_empty() { "file".into() } else { s }
}

/// `dir/name`, or `dir/name (1).ext`, `dir/name (2).ext`, ... if taken.
pub(crate) fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1..10_000 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} ({}){ext}", rand::random::<u32>()))
}

/// The user's Downloads folder (created if missing).
pub(crate) fn downloads_dir() -> PathBuf {
    let d = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&d);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\x\\report.pdf"), "report.pdf");
        assert_eq!(sanitize_name("a<b>c:d\"e|f?g*h"), "a_b_c_d_e_f_g_h");
        assert_eq!(sanitize_name("..."), "file");
        assert_eq!(sanitize_name(""), "file");
        assert_eq!(sanitize_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_name("COM1"), "_COM1");
        assert_eq!(sanitize_name("COMPUTER.txt"), "COMPUTER.txt");
        assert_eq!(sanitize_name(" .hidden "), "hidden");
        assert_eq!(sanitize_name("tab\tname"), "tab_name");
        let long = "ä".repeat(300);
        let s = sanitize_name(&long);
        assert!(s.len() <= 200 && s.chars().all(|c| c == 'ä'));
    }

    #[test]
    fn unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let a = unique_path(dir.path(), "x.tar.gz");
        assert_eq!(a, dir.path().join("x.tar.gz"));
        std::fs::write(&a, b"1").unwrap();
        let b = unique_path(dir.path(), "x.tar.gz");
        assert_eq!(b, dir.path().join("x.tar (1).gz"));
        std::fs::write(&b, b"1").unwrap();
        assert_eq!(
            unique_path(dir.path(), "x.tar.gz"),
            dir.path().join("x.tar (2).gz")
        );
        std::fs::write(dir.path().join("noext"), b"1").unwrap();
        assert_eq!(
            unique_path(dir.path(), "noext"),
            dir.path().join("noext (1)")
        );
    }
}
