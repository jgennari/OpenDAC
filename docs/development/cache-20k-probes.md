# Reproducing the 20 KiB spike

See the [findings](cache-20k.md). These are disposable experiments against 63626dc. Keep them out of the installed firmware. Use an isolated worktree, the verified baseline ELF and the normal simulator dependencies.

```sh
export NOTE="$PWD/docs/development/cache-20k-probes.md"
export NANO_RX="$PWD/target/dist/firmware/opendac-player.elf"
shasum -a 256 "$NANO_RX"
git worktree add --detach ../cache-probe 63626dc
cd ../cache-probe
extract_probe() {
    awk -v title="## $1" '$0 == title {found=1;next} found && /^```/ {if (writing) exit; writing=1;next} writing' "$NOTE"
}
extract_probe "Memory" | git apply --unidiff-zero -
cargo test --offline --locked --release -p opendac-sim --test nano_endurance --test nano --test lifecycle --test standby --test dual_core --test audible -- --ignored --nocapture
cargo test --offline --locked --release -p opendac-sim --lib nano::crash_tests::linked -- --ignored --nocapture
extract_probe "Fixture" | git apply --unidiff-zero -
measure_back() {
    cargo test --offline --locked -p opendac-board --features player --test library_player -- --nocapture
}
measure_back
for variant in Minimal Full; do
    extract_probe "$variant" | git apply --unidiff-zero -
    measure_back
    ./scripts/player.sh build
    # Expect the Full variant to fail the size gate.
    cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)"
    extract_probe "$variant" | git apply --unidiff-zero -R -
done
extract_probe "Policy" | python3 -
# Optional, requires the read-only source share and Mutagen.
extract_probe "Library" | python3 -
```

## Policy

```python
from collections import OrderedDict

def walk(slots, protect):
    pages = OrderedDict()
    def visit(key):
        hit = key in pages
        pages[key] = True
        pages.move_to_end(key)
        if len(pages) > slots:
            del pages[next(k for k in pages if not protect or k != 'parent')]
        return hit
    visit('parent')
    for i in range(41):
        visit(i)
    reverse = sum(visit(i) for i in reversed(range(40)))
    return reverse, visit('parent')

assert walk(3, False) == (2, False)
assert walk(15, False) == (14, False)
assert walk(3, True) == (1, True)
assert walk(15, True) == (13, True)

# Unit-cost sector model. A new intent replaces queued work.
# A canceled in-flight sector retires before the next dispatch.
def replay(background):
    ready = {'parent'}
    generation, mount = 0, 1
    desired = 'parent'
    pending = None
    paint = []
    reads = []
    for tick in range(20):
        if tick in (3, 4, 5, 9, 12, 13):
            generation += 1
            desired = {3:'A',4:'B',5:'parent',9:'C',12:'D',13:'parent'}[tick]
        if tick == 13:
            mount += 1
            ready.clear()
        if pending:
            m, g, key = pending
            if (m, g) == (mount, generation):
                ready.add(key)
            pending = None
        if desired in ready and (not paint or paint[-1][1:] != (mount,desired)):
            paint.append((tick,mount,desired))
        if tick in (0,1,6,10,14):  # reserved audio service
            continue
        if desired not in ready:
            key = desired
        elif background and tick == 7:
            key = 'C'
        else:
            continue
        reads.append((tick,key))
        pending = mount,generation,key
    return paint, reads

assert replay(False)[0] == [(0,1,'parent'), (10,1,'C'), (14,2,'parent')]
assert replay(True)[0] == [(0,1,'parent'), (9,1,'C'), (14,2,'parent')]
assert replay(True)[1] == [(3,'A'), (4,'B'), (7,'C'), (12,'D'), (13,'parent')]
```

## Library

```python
from pathlib import Path
from collections import Counter
import mutagen
root=Path('/Volumes/media/music')
dirs=Counter()
names=Counter()
artists=set()
albums=Counter()
files=Counter()
for p in root.rglob('*'):
 if any(x.startswith('.') for x in p.relative_to(root).parts) or p.suffix.lower() not in ('.mp3','.flac','.wav'):continue
 files[p.suffix.lower()]+=1
 dirs[p.parent]+=1
 names['file']+=len(p.name.encode())+1
 try:
  f=mutagen.File(p,easy=True)
  t=f.tags or {}
  a=(t.get('albumartist') or t.get('artist') or ['Unknown Artist'])[0]
  b=(t.get('album') or ['Unknown Album'])[0]
  title=(t.get('title') or [p.name])[0]
  artists.add(a);albums[a,b]+=1
  names['title']+=len(title.encode())+1
 except Exception:names['errors']+=1
print(files,len(dirs),sum((x+7)//8 for x in dirs.values()),len(artists),len(albums),names)
print('strings',sum(len(x.encode())+1 for x in artists),sum(len(x.encode())+1 for _,x in albums))
print(max(albums.values()),max(Counter(a for a,b in albums).values()),sorted(dirs.values()))
```

## Memory

```diff
diff --git a/sim/src/nano/bus.rs b/sim/src/nano/bus.rs
index bbff0e1..99a3205 100644
--- a/sim/src/nano/bus.rs
+++ b/sim/src/nano/bus.rs
@@ -249,0 +250 @@ impl Board {
+        board.ram[0xb000..0x10000].fill(0x6d);
@@ -875,0 +877 @@ impl Bus for Board {
+        guard20(address, size);
@@ -907,0 +910 @@ impl Bus for Board {
+        guard20(address, size);
@@ -1016,0 +1020,15 @@ fn gcd(mut a: u64, mut b: u64) -> u64 {
+
+pub(super) fn guard20(address: u32, size: u32) {
+    assert!(
+        address >= 0x03010000 || address.saturating_add(size) <= 0x0300b000,
+        "RAM conflict {address:#x}"
+    );
+}
+impl Drop for Board {
+    fn drop(&mut self) {
+        if !std::thread::panicking() {
+            assert!(self.ram[0xb000..0x10000].iter().all(|&b| b == 0x6d));
+            eprintln!("20KiB intact");
+        }
+    }
+}
diff --git a/sim/src/nano/dma.rs b/sim/src/nano/dma.rs
index d748f24..5f1328a 100644
--- a/sim/src/nano/dma.rs
+++ b/sim/src/nano/dma.rs
@@ -429,0 +430 @@ fn read_word(ram: &[u8], address: u32) -> Option<u32> {
+    super::bus::guard20(address, 4);
@@ -438,0 +440 @@ fn write_word(ram: &mut [u8], address: u32, value: u32) -> bool {
+    super::bus::guard20(address, 4);
@@ -453,0 +456 @@ fn read_beat(ram: &[u8], address: u32, width: u32) -> Option<u32> {
+    super::bus::guard20(address, width);
```

## Fixture

```diff
diff --git a/board/tests/library_player.rs b/board/tests/library_player.rs
index 25e1b13..2e3fe62 100644
--- a/board/tests/library_player.rs
+++ b/board/tests/library_player.rs
@@ -872,0 +873,44 @@ mod large_card {
+    #[test]
+    fn warm_back_probe() {
+        for mode in ["short", "same-display", "long"] {
+            let (reads, removed) = (Cell::new(0), Cell::new(false));
+            let mut disk = Disk::new(&reads, &removed);
+            populate(&mut disk, 724, false);
+            for i in 0..724 {
+                let n = i % 17;
+                let mut who = format!("Artist{n:02}");
+                if mode == "same-display" && n == 1 {
+                    who = "ARTIST00".into();
+                }
+                if mode == "long" {
+                    who.push_str(&"z".repeat(42));
+                }
+                let key = BASE + i as u32;
+                let size = disk.wave(key, 1, &format!("Tune {i}"), &who, &who, 1);
+                disk.dir_entry(
+                    2,
+                    i,
+                    format!("F{i:07}WAV").as_bytes().try_into().unwrap(),
+                    key,
+                    size,
+                );
+            }
+            let mut v = Fat32::mount(&mut disk).unwrap();
+            let (mut p, mut ui) = open(2);
+            let mut last = reads.get();
+            settle(&mut p, &mut ui, &mut v, &reads);
+            let cold = reads.get() - last;
+            let mut counts = Vec::new();
+            for event in [Event::Select, Event::Back, Event::Select, Event::Back] {
+                last = reads.get();
+                p.input(&mut ui, event);
+                settle(&mut p, &mut ui, &mut v, &reads);
+                counts.push(reads.get() - last);
+            }
+            println!(
+                "{mode} cold {cold} jumps {counts:?} rows {:?}",
+                p.browser_position(0)
+            );
+        }
+    }
+
```

## Minimal

```diff
diff --git a/board/src/library/player/compact.rs b/board/src/library/player/compact.rs
index 4053396..9184a90 100644
--- a/board/src/library/player/compact.rs
+++ b/board/src/library/player/compact.rs
@@ -141 +141 @@ impl Compact {
-    pub(super) fn cacheable(&self) -> bool {
+    pub(super) fn cacheable(&self, group: bool) -> bool {
@@ -144,3 +144,4 @@ impl Compact {
-            || self.entries[..self.len as usize]
-                .iter()
-                .any(|r| r.conflicts != 0 || r.performer == u16::MAX))
+            || !group
+                && self.entries[..self.len as usize]
+                    .iter()
+                    .any(|r| r.conflicts != 0 || r.performer == u16::MAX))
diff --git a/board/src/library/player/folders.rs b/board/src/library/player/folders.rs
index 2fab5b6..e5539e1 100644
--- a/board/src/library/player/folders.rs
+++ b/board/src/library/player/folders.rs
@@ -290 +290,3 @@ impl Folders {
-            && self.index.cacheable()
+            && self
+                .index
+                .cacheable(self.scan.groups.active && self.scan.groups.depth() < 2)
```

## Full

```diff
diff --git a/board/src/library/player/compact.rs b/board/src/library/player/compact.rs
index 4053396..7b82f87 100644
--- a/board/src/library/player/compact.rs
+++ b/board/src/library/player/compact.rs
@@ -919,0 +920,34 @@ mod tests {
+
+#[derive(Clone, Copy)]
+pub(super) struct GroupSnapshot {
+    keys: [(FileKey, u16, u16); SLOTS],
+    text: [u8; TEXT_BYTES],
+    len: u8,
+    used: u16,
+}
+impl Compact {
+    pub(super) fn save_groups(&self) -> GroupSnapshot {
+        GroupSnapshot {
+            keys: self.entries.map(|r| (r.file, r.artist, r.album)),
+            text: self.text,
+            len: self.len,
+            used: self.used,
+        }
+    }
+    pub(super) fn recover_groups(&mut self, s: &GroupSnapshot, service: &mut dyn FnMut()) {
+        self.text = s.text;
+        self.len = s.len;
+        self.used = s.used;
+        for (r, (file, artist, album)) in self.entries.iter_mut().zip(s.keys) {
+            *r = Record {
+                file,
+                artist,
+                album,
+                performer: artist,
+                title: album,
+                ..Record::EMPTY
+            };
+        }
+        self.rebuild(service);
+    }
+}
diff --git a/board/src/library/player/folders.rs b/board/src/library/player/folders.rs
index 2fab5b6..6f19a4f 100644
--- a/board/src/library/player/folders.rs
+++ b/board/src/library/player/folders.rs
@@ -93,0 +94 @@ enum Listing {
+    Groups(super::compact::GroupSnapshot, IndexProgress),
@@ -286,0 +288 @@ impl Folders {
+        let group = self.scan.groups.active && self.scan.groups.depth() < 2;
@@ -290 +292 @@ impl Folders {
-            && self.index.cacheable()
+            && (group || self.index.cacheable())
@@ -293,0 +296,4 @@ impl Folders {
+            if group {
+                slot.listing = Listing::Groups(self.index.save_groups(), self.scan.progress);
+                return;
+            }
@@ -304,4 +310,12 @@ impl Folders {
-        if PAGED
-            && let Some(slot) = self.pages[0].access(key, false)
-            && let Listing::Tags(saved, progress) = &slot.listing
-        {
+        if PAGED && let Some(slot) = self.pages[0].access(key, false) {
+            let progress = match &slot.listing {
+                Listing::Tags(s, p) => {
+                    self.index.recover(s, service);
+                    p
+                }
+                Listing::Groups(s, p) => {
+                    self.index.recover_groups(s, service);
+                    p
+                }
+                _ => return,
+            };
@@ -310 +324 @@ impl Folders {
-            self.index.recover(saved, service);
+
```
