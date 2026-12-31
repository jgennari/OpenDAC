//! One mount-wide walk, independent of the foreground Files cursor.
use super::super::mount::Catalog;
use super::*;

#[cfg(not(target_os = "none"))]
extern crate alloc;
#[cfg(not(target_os = "none"))]
type Owner = alloc::boxed::Box<Mount>;
#[cfg(target_os = "none")]
type Owner = &'static mut Mount;

pub struct Storage(Option<Owner>);

struct Mount {
    catalog: Catalog,
    state: State,
    walk: CatalogScan,
    work: DirectoryWork,
}

const _: () = {
    assert!(core::mem::size_of::<Mount>() <= Storage::WORK_BYTES);
    assert!(core::mem::align_of::<Mount>() <= 32);
};

impl Storage {
    // Tail of the linker-owned catalog arena is reserved for the foreground PEQ worker.
    pub const WORK_BYTES: usize = opendac::nano_layout::CATALOG_BYTES as usize - 8960;
    pub const WORDS: usize = opendac::nano_layout::CATALOG_BYTES as usize / 4;
    pub(super) const EMPTY: Self = Self(None);

    #[cfg(target_os = "none")]
    pub fn attach(arena: &'static mut core::mem::MaybeUninit<[u32; Self::WORK_BYTES / 4]>) -> Self {
        let ptr = arena.as_mut_ptr().cast::<Mount>();
        assert!(ptr.is_aligned());
        // SAFETY: caller supplied exclusively borrowed, aligned storage. Initialize
        // each field in place to avoid putting any large aggregate on the stack.
        #[expect(unsafe_code)]
        unsafe {
            Self::initialize(ptr);
            Self(Some(&mut *ptr))
        }
    }

    #[expect(unsafe_code)]
    unsafe fn initialize(ptr: *mut Mount) {
        // SAFETY: the catalog contains only integer records and byte arrays.
        // Walk and cursor contain enums and must be initialized explicitly.
        unsafe {
            (&raw mut (*ptr).catalog).write_bytes(0, 1);
            (&raw mut (*ptr).state).write(State::EMPTY);
            CatalogScan::init_empty(&raw mut (*ptr).walk);
            let work = &raw mut (*ptr).work;
            let _ = |DirectoryWork {
                         owner: _,
                         cursor: _,
                     }| {};
            (&raw mut (*work).owner).write(DirectoryOwner::Idle);
            (&raw mut (*work).cursor).write(None);
            (*ptr).catalog.reset();
        }
    }

    #[cfg(target_os = "none")]
    pub fn qualification(
        &self,
        start: *const core::mem::MaybeUninit<[u32; Self::WORDS]>,
    ) -> [u8; 4] {
        let Some(m) = self.0.as_deref() else {
            return [0; 4];
        };
        let owned = core::ptr::eq(core::ptr::from_ref(m), start.cast());
        let [low, high] = (m.catalog.len() as u16).to_le_bytes();
        [
            u8::from(owned),
            u8::from(m.walk.progress.complete),
            low,
            high,
        ]
    }

    pub(super) fn reset(&mut self) {
        if let Some(m) = self.0.as_deref_mut() {
            m.catalog.reset();
            m.restart(Phase::Open);
        }
    }

    pub(super) fn progress(&self) -> Option<IndexProgress> {
        self.0.as_ref().map(|m| m.walk.progress)
    }

    pub(super) fn available(&self) -> bool {
        self.0.as_ref().is_some_and(|m| !m.walk.progress.full)
    }
}

impl Folders {
    /// Host fixtures allocate the same arena without taking a physical address.
    #[cfg(not(target_os = "none"))]
    pub fn enable_catalog(&mut self) {
        let mut storage = alloc::boxed::Box::<Mount>::new_uninit();
        // SAFETY: this is exclusive uninitialized storage for exactly one Mount.
        #[expect(unsafe_code)]
        unsafe {
            Storage::initialize(storage.as_mut_ptr());
            self.mount = Storage(Some(storage.assume_init()));
        }
    }

    /// Home may restore and verify an existing snapshot. Creating an index,
    /// reading audio tags or rewriting the card waits for explicit navigation.
    pub fn preload_catalog<D: BlockDevice>(
        &mut self,
        v: &mut OwnedFat32<D>,
        stage: &mut [u8; 512],
    ) -> Result<(), fat::Error<D::Error>> {
        if let Some(m) = self.mount.0.as_deref_mut() {
            match m.state.phase {
                Phase::Open => m.open(v, stage),
                Phase::Verify => m.step(v, &mut self.index, stage, &mut || {})?,
                _ => {}
            }
        }
        Ok(())
    }

    pub fn rebuild_library(&mut self) {
        if let Some(m) = self.mount.0.as_deref_mut() {
            m.catalog.reset();
            m.restart(Phase::Scan);
        }
    }

    /// A restored file key cannot reach the audio pipeline until a matching
    /// directory entry has been observed on this mount.
    pub fn check_cached_start<D: BlockDevice>(
        &mut self,
        v: &mut OwnedFat32<D>,
        stage: &mut [u8; 512],
        first: u32,
        size: u32,
    ) -> Option<bool> {
        let Some(m) = self.mount.0.as_deref_mut() else {
            return Some(true);
        };
        if m.state.phase == Phase::Verify {
            if m.step(v, &mut self.index, stage, &mut || {}).is_err() {
                return Some(false);
            }
            return None;
        }
        if m.state.phase == Phase::Changed {
            return Some(
                m.catalog
                    .find_file(first, size)
                    .is_some_and(|(i, _)| m.state.seen(i)),
            );
        }
        Some(true)
    }

    /// Walk one directory or tag step per call. Idle snapshot I/O uses a
    /// bounded synchronous transfer. A rejected walk falls back to
    /// the ordinary scanner without ever exposing a partial catalog.
    #[inline(never)]
    pub(super) fn mount_step<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        idle: bool,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<bool, fat::Error<D::Error>> {
        let Some(m) = self.mount.0.as_deref_mut() else {
            return Ok(false);
        };
        if m.walk.progress.full {
            return Ok(false);
        }
        if m.state.phase == Phase::Open {
            if idle {
                m.open(volume, stage);
            } else {
                m.state.phase = Phase::Scan;
            }
        }
        // Publish the verified snapshot immediately. Directory checks yield to
        // foreground page fills and never mutate a visible group or queue.
        let filling = self.metadata && self.scan.target.is_some();
        match m.state.phase {
            Phase::Verify if idle && !filling => m.step(volume, &mut self.index, stage, service)?,
            Phase::Changed if idle && !self.metadata => {
                m.catalog.retain_verified(|i| m.state.seen(i));
                m.restart(Phase::Repair);
                m.walk.progress.tracks = m.catalog.len();
            }
            Phase::Scan | Phase::Repair => {
                m.step(volume, &mut self.index, stage, service)?;
                if idle
                    && m.walk.progress.full
                    && volume.device().cache_writable()
                    && let Some(f) = volume.cache_file(false)
                {
                    // Do not resurrect an obsolete partial library on reboot.
                    stage.fill(0);
                    stage[..8].copy_from_slice(b"ODIDX011");
                    volume.cache_disk().cache_write(f.lba, stage);
                }
                return Ok(true);
            }
            Phase::Save if idle && !filling => m.save(volume, stage),
            _ => {}
        }
        if !self.metadata {
            return Ok(true);
        }
        if !self.scan.groups.active {
            return Ok(false);
        }
        if !self.scan.progress.complete && !self.scan.progress.full {
            fill(&m.catalog, &mut self.scan, &mut self.index, service);
            return Ok(!self.scan.progress.full && !self.scan.progress.complete);
        }
        Ok(false)
    }
}

#[inline(never)]
fn fill(catalog: &Catalog, scan: &mut CatalogScan, index: &mut Compact, service: &mut dyn FnMut()) {
    // tracks counts consumed rows across pages, including variable-length
    // windows limited by the compact view's text pool.
    let progress = &mut scan.progress;
    service();
    let Some((key, tags, names)) = catalog.row(scan.groups.keys, progress.tracks, service) else {
        progress.complete = true;
        return;
    };
    let depth = scan.groups.depth();
    if depth < 2 {
        let (album, artist) = tag_key(tags);
        let group = if depth == 0 {
            (artist, &[][..])
        } else {
            (album, artist)
        };
        progress.full = !index.append_group(key, group);
    } else {
        progress.full = !index.insert_serviced(key, tags, tags.title, names, service);
    }
    if !progress.full {
        progress.tracks += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Scan,
    Verify,
    Changed,
    Repair,
    Save,
    Ready,
}

pub(super) struct State {
    phase: Phase,
    path: [u32; MAX_DEPTH + 1],
    stamp: u32,
    seen: [u8; super::super::mount::TRACKS / 8],
    changed: bool,
}
impl State {
    const EMPTY: Self = Self {
        phase: Phase::Open,
        path: [2166136261; MAX_DEPTH + 1],
        stamp: 0,
        seen: [0; super::super::mount::TRACKS / 8],
        changed: false,
    };

    fn seen(&self, i: usize) -> bool {
        self.seen[i / 8] & (1 << (i % 8)) != 0
    }

    pub(super) fn visit(&mut self, depth: usize, e: &Entry, modified: u32) {
        let mut stamp = self.path[depth];
        for &byte in e
            .name
            .as_bytes()
            .iter()
            .chain(e.long_name().unwrap_or("").as_bytes())
            .chain(&e.first_cluster().to_le_bytes())
        {
            stamp = (stamp ^ u32::from(byte)).wrapping_mul(16777619);
        }
        if e.is_dir() {
            if depth < MAX_DEPTH {
                self.path[depth + 1] = stamp;
            }
        } else {
            self.stamp = stamp ^ modified;
        }
    }
}

impl Mount {
    fn restart(&mut self, phase: Phase) {
        self.walk.reset();
        self.work.owner = DirectoryOwner::Idle;
        self.state = State {
            phase,
            ..State::EMPTY
        };
    }
    #[inline(never)]
    fn open<D: BlockDevice>(&mut self, v: &mut OwnedFat32<D>, stage: &mut [u8; 512]) {
        self.state.phase = Phase::Scan;
        if let Some(id) = v.cache_identity()
            && let Some(f) = v.cache_file(false)
            && self.catalog.load(id, stage, |n, b| {
                v.cache_disk().read_sector(f.lba + u64::from(n), b).is_ok()
            })
        {
            self.state.phase = Phase::Verify;
        }
    }
    #[inline(never)]
    fn save<D: BlockDevice>(&mut self, v: &mut OwnedFat32<D>, stage: &mut [u8; 512]) {
        self.state.phase = Phase::Ready;
        if v.device().cache_writable()
            && let Some(id) = v.cache_identity()
            && let Some(f) = v.cache_file(true)
        {
            self.catalog.save(id, stage, |n, b| {
                v.cache_disk().cache_write(f.lba + u64::from(n), b)
            });
        }
    }

    fn step<D: BlockDevice>(
        &mut self,
        v: &mut OwnedFat32<D>,
        index: &mut Compact,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<(), fat::Error<D::Error>> {
        self.walk.poll(
            v,
            &mut self.work,
            index,
            stage,
            service,
            Some((&mut self.catalog, &mut self.state)),
        )?;
        if self.walk.progress.complete {
            self.state.phase = if self.state.phase == Phase::Verify {
                if self.state.changed || self.walk.progress.tracks != self.catalog.len() {
                    Phase::Changed
                } else {
                    Phase::Ready
                }
            } else {
                Phase::Save
            };
        }
        Ok(())
    }
}

impl State {
    pub(super) fn reuse(&mut self, c: &Catalog, e: &Entry, p: &mut IndexProgress) -> bool {
        if !matches!(self.phase, Phase::Verify | Phase::Repair) {
            return false;
        }
        if let Some((i, stamp)) = c.find_file(e.first_cluster(), e.size)
            && stamp == self.stamp
        {
            if self.phase == Phase::Verify {
                if self.seen(i) {
                    self.changed = true;
                }
                self.seen[i / 8] |= 1 << (i % 8);
                p.tracks += 1;
            }
            return true;
        }
        self.changed = true;
        self.phase == Phase::Verify
    }
    pub(super) fn stamp(&self) -> u32 {
        self.stamp
    }
}
