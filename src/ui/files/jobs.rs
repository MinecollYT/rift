//! The transfer queue of the file panel: what a job is, its live progress, and
//! how one job runs on the SSH runtime.
//!
//! Transfers use a connection of their own, so browsing stays responsive while
//! a large file is on its way. The panel (`files/mod.rs`) keeps the list,
//! starts one job at a time and shows the [`Outcome`], including the questions
//! that follow from [`Outcome::Exists`] and [`Outcome::Conflict`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::Mutex;

use crate::transfer::edit::RemoteStamp;
use crate::transfer::remote::{Opener, Remote};
use crate::transfer::{self, Cancel, EntryKind, FileTransfer as _, TransferError, path};

/// What a job does.
#[derive(Debug, Clone)]
pub enum JobKind {
    /// Remote file into the local folder `dir`. Never overwrites.
    Download { remote: String, dir: PathBuf },
    /// Local file to the remote path `remote`. If that exists, the job ends
    /// with [`Outcome::Exists`] unless `overwrite` is set.
    Upload {
        local: PathBuf,
        remote: String,
        overwrite: bool,
    },
    /// Remote file into its local edit copy; the editor opens afterwards.
    EditOpen { remote: String, local: PathBuf },
    /// A saved edit copy back to the server. Ends with [`Outcome::Conflict`] if
    /// the remote file is no longer as `known` describes it, unless `force` is
    /// set.
    EditSave {
        /// Id of the edit this belongs to.
        edit: u64,
        remote: String,
        local: PathBuf,
        /// The remote file as it was after the last download or upload.
        known: RemoteStamp,
        /// The local copy as it was when the job was created.
        local_stamp: transfer::edit::LocalStamp,
        force: bool,
    },
}

impl JobKind {
    /// File name shown in the queue.
    pub fn name(&self) -> String {
        match self {
            Self::Download { remote, .. }
            | Self::EditOpen { remote, .. }
            | Self::EditSave { remote, .. }
            | Self::Upload { remote, .. } => path::remote_file_name(remote).to_string(),
        }
    }

    /// Whether data goes to the server (decides the arrow in the queue).
    pub fn is_upload(&self) -> bool {
        matches!(self, Self::Upload { .. } | Self::EditSave { .. })
    }
}

/// Where a job is in its life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Done,
    /// With the translated reason.
    Failed(String),
    Cancelled,
}

impl JobState {
    pub fn finished(&self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

/// Progress in bytes. The transfer writes it on the tokio runtime and the UI
/// reads it on a timer, without a lock and without waking the UI per block.
#[derive(Debug, Default)]
pub struct Meter {
    done: AtomicU64,
    /// `u64::MAX` while unknown.
    total: AtomicU64,
}

impl Meter {
    pub fn set(&self, done: u64, total: Option<u64>) {
        self.done.store(done, Ordering::Relaxed);
        self.total
            .store(total.unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Bytes done and the total, which is `None` while unknown.
    pub fn get(&self) -> (u64, Option<u64>) {
        let total = self.total.load(Ordering::Relaxed);
        (
            self.done.load(Ordering::Relaxed),
            (total != u64::MAX).then_some(total),
        )
    }

    /// 0.0 to 1.0, or `None` while the total is unknown. An empty file counts
    /// as complete.
    pub fn fraction(&self) -> Option<f32> {
        match self.get() {
            (_, Some(0)) => Some(1.0),
            (done, Some(total)) => Some((done as f64 / total as f64).min(1.0) as f32),
            _ => None,
        }
    }
}

/// One row of the queue.
pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    pub state: JobState,
    /// Set by the cancel button; the transfer checks it as it goes.
    pub cancel: Cancel,
    pub meter: Arc<Meter>,
}

impl Job {
    pub fn new(id: u64, kind: JobKind) -> Self {
        Self {
            id,
            kind,
            state: JobState::Queued,
            cancel: Cancel::default(),
            meter: Arc::new(Meter {
                done: AtomicU64::new(0),
                total: AtomicU64::new(u64::MAX),
            }),
        }
    }
}

/// How a job ended.
#[derive(Debug)]
pub enum Outcome {
    /// Finished. Edit jobs also report the remote file as it is afterwards, the
    /// next conflict check compares with it.
    Done(Option<RemoteStamp>),
    /// The upload target exists and `overwrite` was not set. Nothing was sent.
    Exists,
    /// The edited file changed on the server or is gone. Nothing was sent.
    Conflict,
    Failed(TransferError),
}

/// The transfer connection, opened on first use and reopened after it broke.
pub type Shared = Arc<Mutex<Option<Remote>>>;

/// Whether `e` means that the connection itself is unusable. Other errors
/// concern a single file, and the next job can use the same connection.
fn broken(e: &TransferError) -> bool {
    matches!(
        e,
        TransferError::Connect(_) | TransferError::SftpUnavailable | TransferError::Tls(_)
    )
}

/// Runs `kind` on the transfer connection `conn` and opens it with `opener` if
/// there is none. Has to be called on the SSH runtime. A connection that turns
/// out to be broken is dropped, so the next job opens a new one.
pub async fn run(
    conn: Shared,
    opener: Opener,
    kind: JobKind,
    cancel: Cancel,
    meter: Arc<Meter>,
) -> Outcome {
    let mut guard = conn.lock().await;
    if guard.is_none() {
        match opener.open().await {
            Ok(r) => *guard = Some(r),
            Err(e) => return Outcome::Failed(e),
        }
    }
    let Some(remote) = guard.as_mut() else {
        return Outcome::Failed(TransferError::SftpUnavailable);
    };
    let outcome = run_on(remote, kind, &cancel, &meter).await;
    if let Outcome::Failed(e) = &outcome
        && broken(e)
    {
        *guard = None;
    }
    outcome
}

/// The job itself, on an open connection.
async fn run_on(remote: &mut Remote, kind: JobKind, cancel: &Cancel, meter: &Meter) -> Outcome {
    let mut progress = |done, total| meter.set(done, total);
    let result = match kind {
        JobKind::Download { remote: from, dir } => {
            transfer::download(remote, &from, &dir, cancel, &mut progress)
                .await
                .map(|_| None)
        }
        JobKind::Upload {
            local,
            remote: to,
            overwrite,
        } => {
            if !overwrite {
                // Nothing is sent before the user has agreed to replace a file.
                // A failed lookup counts as "does not exist"; if the reason was
                // another one, the upload reports it.
                match remote.stat(&to).await {
                    Ok(e) if e.kind == EntryKind::Dir => {
                        return Outcome::Failed(TransferError::NotAFile(to));
                    }
                    Ok(_) => return Outcome::Exists,
                    Err(_) => {}
                }
            }
            transfer::upload_to(remote, &local, &to, cancel, &mut progress)
                .await
                .map(|_| None)
        }
        JobKind::EditOpen {
            remote: from,
            local,
        } => match transfer::download_to(remote, &from, &local, cancel, &mut progress).await {
            // The next save compares with this stamp.
            Ok(_) => remote.stat(&from).await.map(|e| Some(RemoteStamp::of(&e))),
            Err(e) => Err(e),
        },
        JobKind::EditSave {
            remote: to,
            local,
            known,
            force,
            ..
        } => {
            if !force {
                // Somebody else may have saved or deleted the file since it was
                // opened. "Remote" is the server's refusal, which here means
                // the file is gone.
                match remote.stat(&to).await {
                    Ok(e) if transfer::edit::remote_changed(&known, &RemoteStamp::of(&e)) => {
                        return Outcome::Conflict;
                    }
                    Ok(_) => {}
                    Err(TransferError::Remote(_)) => return Outcome::Conflict,
                    Err(e) => return Outcome::Failed(e),
                }
            }
            // The stamp after the upload is what the next save compares with.
            match transfer::upload_to(remote, &local, &to, cancel, &mut progress).await {
                Ok(_) => remote.stat(&to).await.map(|e| Some(RemoteStamp::of(&e))),
                Err(e) => Err(e),
            }
        }
    };
    match result {
        Ok(stamp) => Outcome::Done(stamp),
        Err(e) => Outcome::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::edit::LocalStamp;

    fn job(kind: JobKind) -> (JobKind, Cancel, Meter) {
        (kind, Cancel::default(), Meter::default())
    }

    async fn run_kind(r: &mut Remote, kind: JobKind) -> Outcome {
        let (kind, cancel, meter) = job(kind);
        run_on(r, kind, &cancel, &meter).await
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn edit_round_trip_with_conflict_check() {
        let server = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        std::fs::write(server.path().join("conf.ini"), "one").unwrap();
        let mut r = Remote::Sftp(crate::transfer::tests::sftp_pair(server.path(), false).await);
        let local = local_dir.path().join("x").join("conf.ini");
        std::fs::create_dir(local.parent().unwrap()).unwrap();

        let open = JobKind::EditOpen {
            remote: "/conf.ini".into(),
            local: local.clone(),
        };
        let Outcome::Done(Some(stamp)) = run_kind(&mut r, open).await else {
            panic!("open failed");
        };
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "one");

        std::fs::write(&local, "two!").unwrap();
        let save = |known, force| JobKind::EditSave {
            edit: 1,
            remote: "/conf.ini".into(),
            local: local.clone(),
            known,
            local_stamp: LocalStamp::read(&local).unwrap(),
            force,
        };
        let Outcome::Done(Some(stamp2)) = run_kind(&mut r, save(stamp, false)).await else {
            panic!("save failed");
        };
        assert_eq!(
            std::fs::read_to_string(server.path().join("conf.ini")).unwrap(),
            "two!"
        );
        assert_eq!(stamp2.size, 4);

        // Someone else saves on the server: the next save asks first.
        std::fs::write(server.path().join("conf.ini"), "server version").unwrap();
        std::fs::write(&local, "three").unwrap();
        assert!(matches!(
            run_kind(&mut r, save(stamp2, false)).await,
            Outcome::Conflict
        ));
        assert_eq!(
            std::fs::read_to_string(server.path().join("conf.ini")).unwrap(),
            "server version"
        );
        assert!(matches!(
            run_kind(&mut r, save(stamp2, true)).await,
            Outcome::Done(Some(_))
        ));
        assert_eq!(
            std::fs::read_to_string(server.path().join("conf.ini")).unwrap(),
            "three"
        );

        // Deleted on the server: also a conflict, not a silent re-create.
        std::fs::remove_file(server.path().join("conf.ini")).unwrap();
        assert!(matches!(
            run_kind(&mut r, save(stamp2, false)).await,
            Outcome::Conflict
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn upload_asks_before_replacing() {
        let server = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        std::fs::write(server.path().join("a.txt"), "old").unwrap();
        std::fs::create_dir(server.path().join("dir")).unwrap();
        let local = local_dir.path().join("a.txt");
        std::fs::write(&local, "new").unwrap();
        let mut r = Remote::Sftp(crate::transfer::tests::sftp_pair(server.path(), false).await);
        let up = |remote: &str, overwrite| JobKind::Upload {
            local: local.clone(),
            remote: remote.into(),
            overwrite,
        };
        assert!(matches!(
            run_kind(&mut r, up("/a.txt", false)).await,
            Outcome::Exists
        ));
        assert_eq!(
            std::fs::read_to_string(server.path().join("a.txt")).unwrap(),
            "old"
        );
        assert!(matches!(
            run_kind(&mut r, up("/a.txt", true)).await,
            Outcome::Done(None)
        ));
        assert_eq!(
            std::fs::read_to_string(server.path().join("a.txt")).unwrap(),
            "new"
        );
        assert!(matches!(
            run_kind(&mut r, up("/dir", false)).await,
            Outcome::Failed(TransferError::NotAFile(_))
        ));
        assert!(matches!(
            run_kind(&mut r, up("/b.txt", false)).await,
            Outcome::Done(None)
        ));
    }

    #[test]
    fn meter_fraction() {
        let m = Meter::default();
        m.set(0, None);
        assert_eq!(m.fraction(), None);
        m.set(5, Some(10));
        assert_eq!(m.fraction(), Some(0.5));
        m.set(0, Some(0));
        assert_eq!(m.fraction(), Some(1.0));
        m.set(20, Some(10));
        assert_eq!(m.fraction(), Some(1.0));
    }
}
