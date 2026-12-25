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
    walk: CatalogScan,
    work: DirectoryWork,
}

const _: () = {
    assert!(core::mem::size_of::<Mount>() <= opendac::nano_layout::CATALOG_BYTES as usize);
    assert!(core::mem::align_of::<Mount>() <= 32);
};

impl Storage {
    pub const WORDS: usize = opendac::nano_layout::CATALOG_BYTES as usize / 4;
    pub(super) const EMPTY: Self = Self(None);

    #[cfg(target_os = "none")]
    pub fn attach(arena: &'static mut core::mem::MaybeUninit<[u32; Self::WORDS]>) -> Self {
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
            (&raw mut (*ptr).walk).write(CatalogScan::EMPTY);
            (&raw mut (*ptr).work).write(DirectoryWork::EMPTY);
            (*ptr).catalog.reset();
        }
    }

    pub(super) fn reset(&mut self) {
        if let Some(m) = self.0.as_deref_mut() {
            m.catalog.reset();
            m.walk.reset();
            m.work.owner = DirectoryOwner::Idle;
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

    /// Run at most one storage step per call. A rejected walk falls back to
    /// the ordinary scanner without ever exposing a partial catalog.
    #[inline(never)]
    pub(super) fn mount_step<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<bool, fat::Error<D::Error>> {
        let Some(m) = self.mount.0.as_deref_mut() else {
            return Ok(false);
        };
        if m.walk.progress.full {
            return Ok(false);
        }
        if !m.walk.progress.complete {
            m.walk.poll(
                volume,
                &mut m.work,
                &mut self.index,
                stage,
                service,
                Some(&mut m.catalog),
            )?;
            return Ok(true);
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
