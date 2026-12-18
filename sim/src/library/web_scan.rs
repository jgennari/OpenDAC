//! Browser file handles back a bounded virtual library and resumable catalog scan.
use super::{Entry, MAX_DIRECTORY, supported};
use echolab::{
    metadata::{InfoError, InfoReader, WaveInfo},
    ui::Directory,
};
use js_sys::{Reflect, Uint8Array};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::mpsc::TryRecvError,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Event, File, HtmlInputElement};

const MAX_VISITED: usize = 32_768;
const MAX_PATH_BYTES: usize = 4096;
const MAX_DEPTH: usize = 64;
const MOUNT_BATCH: usize = 128;
const BATCH: usize = 32;

thread_local! {
    static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
    static SELECTION: RefCell<Option<Selection>> = const { RefCell::new(None) };
    static MOUNTING: RefCell<Option<(std::vec::IntoIter<File>, Volume)>> = const { RefCell::new(None) };
    static VOLUME: RefCell<Option<Rc<Volume>>> = const { RefCell::new(None) };
}

pub fn web_root() -> PathBuf {
    PathBuf::from("/Music")
}

struct Selection {
    files: Vec<File>,
    limited: bool,
}

struct Picker {
    input: HtmlInputElement,
    _change: Closure<dyn FnMut(Event)>,
}

impl Picker {
    fn new() -> Result<Self, JsValue> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or_else(|| JsValue::from_str("Document unavailable"))?;
        let input = document
            .create_element("input")?
            .dyn_into::<HtmlInputElement>()?;
        input.set_type("file");
        input.set_multiple(true);
        input.set_attribute("webkitdirectory", "")?;
        input.set_hidden(true);
        let change = Closure::<dyn FnMut(Event)>::new(|event: Event| {
            if let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
            {
                if let Some(files) = input.files() {
                    let limit = MAX_VISITED as u32;
                    let selection = Selection {
                        files: (0..files.length().min(limit))
                            .filter_map(|index| files.get(index))
                            .collect(),
                        limited: files.length() > limit,
                    };
                    SELECTION.with(|pending| pending.replace(Some(selection)));
                }
                // Clearing the chooser also clears its live FileList.
                input.set_value("");
            }
        });
        input.add_event_listener_with_callback("change", change.as_ref().unchecked_ref())?;
        document
            .body()
            .ok_or_else(|| JsValue::from_str("Document body unavailable"))?
            .append_child(&input)?;
        Ok(Self {
            input,
            _change: change,
        })
    }
}

/// Invoke synchronously during a user gesture, such as a button click.
pub fn web_pick() -> Result<(), String> {
    PICKER.with(|picker| {
        let input = {
            let mut picker = picker.borrow_mut();
            if picker.is_none() {
                *picker = Some(Picker::new().map_err(|_| "Music folder picker unavailable")?);
            }
            picker.as_ref().unwrap().input.clone()
        };
        input
            .show_picker()
            .map_err(|_| "Could not open the music folder picker".to_owned())
    })
}

#[derive(Clone, Default)]
struct Folder {
    rows: Vec<Entry>,
    seen: usize,
}

impl Folder {
    fn add(&mut self, path: PathBuf, folder: bool) {
        self.seen += 1;
        if self.rows.len() < MAX_DIRECTORY {
            self.rows.push(Entry::path(path, folder));
        }
    }
}

struct Volume {
    root: PathBuf,
    folders: HashMap<PathBuf, Rc<Folder>>,
    files: Vec<(PathBuf, File)>,
    slots: HashMap<PathBuf, usize>,
    visited: usize,
    limited: bool,
}

impl Volume {
    fn new(root: PathBuf) -> Self {
        Self {
            folders: HashMap::from([(root.clone(), Rc::default())]),
            root,
            files: Vec::new(),
            slots: HashMap::new(),
            visited: 0,
            limited: false,
        }
    }

    fn add(&mut self, file: File) {
        let Some(relative) = Reflect::get(&file, &JsValue::from_str("webkitRelativePath"))
            .ok()
            .and_then(|value| value.as_string())
        else {
            return;
        };
        let Some((_, relative)) = relative.split_once('/') else {
            return;
        };
        let mut parts = relative.split('/').peekable();
        if relative.len() > MAX_PATH_BYTES
            || parts.clone().count() > MAX_DEPTH
            || parts
                .clone()
                .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return;
        }

        let mut parent = self.root.clone();
        while let Some(part) = parts.next() {
            let path = parent.join(part);
            if parts.peek().is_some() {
                if !self.folders.contains_key(&path) {
                    if self.folders.len() == MAX_VISITED {
                        self.limited = true;
                        return;
                    }
                    self.add_row(&parent, path.clone(), true);
                    self.folders.insert(path.clone(), Rc::default());
                }
                parent = path;
            } else {
                if supported(&path) && !self.slots.contains_key(&path) {
                    self.add_row(&parent, path.clone(), false);
                    self.slots.insert(path.clone(), self.files.len());
                    self.files.push((path, file));
                }
                break;
            }
        }
    }

    fn add_row(&mut self, parent: &Path, path: PathBuf, folder: bool) {
        Rc::make_mut(self.folders.get_mut(parent).unwrap()).add(path, folder);
    }
}

pub fn file(path: &Path) -> Option<File> {
    VOLUME.with(|volume| {
        let volume = volume.borrow();
        let volume = volume.as_ref()?;
        let slot = volume.slots.get(path)?;
        Some(volume.files[*slot].1.clone())
    })
}

pub struct Worker<T>(RefCell<Box<dyn FnMut() -> Result<T, TryRecvError>>>);

impl<T> Worker<T> {
    fn new(poll: impl FnMut() -> Result<T, TryRecvError> + 'static) -> Self {
        Self(RefCell::new(Box::new(poll)))
    }

    pub fn poll(&self) -> Result<T, TryRecvError> {
        self.0.borrow_mut()()
    }
}

#[derive(Clone, Copy)]
pub struct Mount;

pub fn mount_pending() -> bool {
    MOUNTING.with(|mounting| mounting.borrow().is_some())
        || SELECTION.with(|pending| pending.borrow().is_some())
}

pub fn monitor(path: PathBuf) -> Worker<Result<Mount, Directory>> {
    let mut reported = false;
    Worker::new(move || {
        let mounted = MOUNTING.with(|mounting| {
            let mut mounting = mounting.borrow_mut();
            if let Some(selection) = SELECTION.with(|pending| pending.take()) {
                let mut volume = Volume::new(path.clone());
                volume.limited = selection.limited;
                *mounting = Some((selection.files.into_iter(), volume));
            }
            let (files, volume) = mounting.as_mut()?;
            for file in files.by_ref().take(MOUNT_BATCH) {
                volume.visited += 1;
                volume.add(file);
            }
            if files.len() != 0 {
                return None;
            }
            let (_, volume) = mounting.take().unwrap();
            Some(volume)
        });
        if let Some(volume) = mounted {
            VOLUME.with(|mounted| mounted.replace(Some(Rc::new(volume))));
            reported = true;
            return Ok(Ok(Mount));
        }
        if !reported {
            reported = true;
            Ok(if VOLUME.with(|volume| volume.borrow().is_some()) {
                Ok(Mount)
            } else {
                Err(Directory::Missing)
            })
        } else {
            Err(TryRecvError::Empty)
        }
    })
}

pub enum FolderUpdate {
    Batch(Vec<Entry>, usize),
    Done(Result<(), Directory>),
}

pub fn folder(path: PathBuf) -> Worker<FolderUpdate> {
    let folder = VOLUME.with(|volume| volume.borrow().as_ref()?.folders.get(&path).cloned());
    let mut offset = 0;
    Worker::new(move || {
        let Some(folder) = &folder else {
            return Ok(FolderUpdate::Done(Err(Directory::Missing)));
        };
        let end = (offset + BATCH).min(folder.rows.len());
        if end != offset {
            let rows = folder.rows[offset..end].to_vec();
            offset = end;
            return Ok(FolderUpdate::Batch(rows, end));
        }
        Ok(FolderUpdate::Done(if folder.seen > MAX_DIRECTORY {
            Err(Directory::TooLarge)
        } else {
            Ok(())
        }))
    })
}

pub enum IndexUpdate {
    Batch(Vec<(PathBuf, Option<WaveInfo>)>, usize),
    Done { visited: usize, limited: bool },
}

pub fn index(root: PathBuf) -> Worker<IndexUpdate> {
    let volume = VOLUME.with(|volume| {
        volume
            .borrow()
            .as_ref()
            .filter(|volume| volume.root == root)
            .cloned()
    });
    let mut offset = 0;
    let mut job: Option<Rc<RefCell<Option<IndexUpdate>>>> = None;
    Worker::new(move || {
        if let Some(result) = &job {
            let update = result.borrow_mut().take().ok_or(TryRecvError::Empty)?;
            job = None;
            return Ok(update);
        }
        let Some(volume) = &volume else {
            return Err(TryRecvError::Disconnected);
        };
        if offset == volume.files.len() {
            return Ok(IndexUpdate::Done {
                visited: volume.visited,
                limited: volume.limited,
            });
        }
        let end = (offset + BATCH).min(volume.files.len());
        let files = volume.files[offset..end].to_vec();
        offset = end;
        let result = Rc::new(RefCell::new(None));
        spawn_local(index_batch(files, end, Rc::downgrade(&result)));
        job = Some(result);
        Err(TryRecvError::Empty)
    })
}

async fn index_batch(
    files: Vec<(PathBuf, File)>,
    visited: usize,
    result: Weak<RefCell<Option<IndexUpdate>>>,
) {
    let mut batch = Vec::with_capacity(files.len());
    for (path, file) in files {
        if result.strong_count() == 0 {
            return;
        }
        let info = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        {
            wave_info(&file, &result).await
        } else {
            None
        };
        batch.push((path, info));
    }
    if let Some(result) = result.upgrade() {
        result.replace(Some(IndexUpdate::Batch(batch, visited)));
    }
}

async fn wave_info(file: &File, result: &Weak<RefCell<Option<IndexUpdate>>>) -> Option<WaveInfo> {
    let mut reader = InfoReader::new(file.size() as u64);
    loop {
        if result.strong_count() == 0 {
            return None;
        }
        // The reader asks for a header or bounded tag at an exact offset.
        let Err(InfoError::Source((offset, len))) =
            reader.step(|offset, dst| Err((offset, dst.len())))
        else {
            return None;
        };
        let blob = file
            .slice_with_f64_and_f64(offset as f64, (offset + len as u64) as f64)
            .ok()?;
        let bytes = JsFuture::from(blob.array_buffer()).await.ok()?;
        let bytes = Uint8Array::new(&bytes);
        let received = bytes.length() as usize;
        if received > len {
            return None;
        }
        let done = reader
            .step(|_, dst| {
                bytes.copy_to(&mut dst[..received]);
                Ok::<_, std::convert::Infallible>(received)
            })
            .ok()?;
        if done {
            return reader.info().copied();
        }
    }
}
