//! Filesystem work stays off the event loop. A dropped receiver cancels a request.
use super::{Entry, MAX_DIRECTORY, supported};
use echolab::metadata::{WaveInfo, read_wave_info};
use echolab::ui::Directory;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

const DIRECTORY_BATCH: usize = 32;
const INDEX_BATCH: usize = 32;
const MAX_VISITED: usize = 32_768;

pub struct Worker<T> {
    inbox: Receiver<T>,
    cancelled: Arc<AtomicBool>,
}

impl<T: Send + 'static> Worker<T> {
    pub fn start(job: impl FnOnce(SyncSender<T>, Arc<AtomicBool>) + Send + 'static) -> Self {
        let (outbox, inbox) = mpsc::sync_channel(2);
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        thread::spawn(move || job(outbox, flag));
        Self { inbox, cancelled }
    }

    pub fn poll(&self) -> Result<T, mpsc::TryRecvError> {
        self.inbox.try_recv()
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mount {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

pub fn probe(path: &Path) -> Result<Mount, Directory> {
    let info = fs::symlink_metadata(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Directory::Missing,
        _ => Directory::Unreadable,
    })?;
    if !info.is_dir() {
        return Err(Directory::Unreadable);
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(Mount {
        #[cfg(unix)]
        device: info.dev(),
        #[cfg(unix)]
        inode: info.ino(),
    })
}

pub fn monitor(path: PathBuf) -> Worker<Result<Mount, Directory>> {
    Worker::start(move |outbox, cancelled| {
        let mut previous = None;
        while !cancelled.load(Relaxed) {
            let status = probe(&path);
            if previous != Some(status) {
                if outbox.send(status).is_err() {
                    return;
                }
                previous = Some(status);
            }
            thread::sleep(Duration::from_millis(250));
        }
    })
}

pub enum FolderUpdate {
    Batch(Vec<Entry>, usize),
    Done(Result<(), Directory>),
}

pub fn folder(path: PathBuf) -> Worker<FolderUpdate> {
    Worker::start(move |outbox, cancelled| {
        let result = read_directory(&path, &outbox, &cancelled);
        let _ = outbox.send(FolderUpdate::Done(result));
    })
}

fn read_directory(
    path: &Path,
    outbox: &SyncSender<FolderUpdate>,
    cancelled: &AtomicBool,
) -> Result<(), Directory> {
    probe(path)?;
    let items = path.read_dir().map_err(|_| Directory::Unreadable)?;
    let mut batch = Vec::with_capacity(DIRECTORY_BATCH);
    let mut seen = 0;
    for item in items {
        if cancelled.load(Relaxed) {
            return Ok(());
        }
        if seen == MAX_DIRECTORY {
            return Err(Directory::TooLarge);
        }
        seen += 1;
        if let Some((path, folder)) = item.ok().and_then(candidate) {
            batch.push(Entry::path(path, folder));
        }
        if seen % DIRECTORY_BATCH == 0
            && outbox
                .send(FolderUpdate::Batch(std::mem::take(&mut batch), seen))
                .is_err()
        {
            return Ok(());
        }
    }
    if !batch.is_empty() || seen % DIRECTORY_BATCH != 0 {
        let _ = outbox.send(FolderUpdate::Batch(batch, seen));
    }
    Ok(())
}

fn candidate(item: fs::DirEntry) -> Option<(PathBuf, bool)> {
    if item.file_name().as_encoded_bytes().starts_with(b".") {
        return None;
    }
    let kind = item.file_type().ok()?;
    let path = item.path();
    (kind.is_dir() || (kind.is_file() && supported(&path))).then_some((path, kind.is_dir()))
}

pub enum IndexUpdate {
    Batch(Vec<(PathBuf, Option<WaveInfo>)>, usize),
    Done { visited: usize, limited: bool },
}

pub fn index(root: PathBuf) -> Worker<IndexUpdate> {
    Worker::start(move |outbox, cancelled| {
        let mut pending = VecDeque::from([root]);
        let mut batch = Vec::with_capacity(INDEX_BATCH);
        let mut visited = 0;
        let mut limited = false;
        'walk: while let Some(path) = pending.pop_front() {
            if cancelled.load(Relaxed) {
                return;
            }
            if probe(&path).is_err() {
                continue;
            }
            let Ok(items) = path.read_dir() else {
                continue;
            };
            for item in items {
                if cancelled.load(Relaxed) {
                    return;
                }
                if visited == MAX_VISITED {
                    limited = true;
                    break 'walk;
                }
                visited += 1;
                if let Some((path, directory)) = item.ok().and_then(candidate) {
                    if directory {
                        pending.push_back(path);
                    } else {
                        let info = wave_info(&path);
                        batch.push((path, info));
                    }
                }
                if visited % INDEX_BATCH == 0
                    && outbox
                        .send(IndexUpdate::Batch(std::mem::take(&mut batch), visited))
                        .is_err()
                {
                    return;
                }
            }
        }
        if !batch.is_empty() && outbox.send(IndexUpdate::Batch(batch, visited)).is_err() {
            return;
        }
        let _ = outbox.send(IndexUpdate::Done { visited, limited });
    })
}

fn wave_info(path: &Path) -> Option<echolab::metadata::WaveInfo> {
    if !path.extension()?.eq_ignore_ascii_case("wav") || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path).ok()?;
    let info = file.metadata().ok()?;
    if !info.is_file() {
        return None;
    }
    read_wave_info(info.len(), |offset, buffer| {
        file.seek(SeekFrom::Start(offset))?;
        file.read(buffer)
    })
    .ok()
}
