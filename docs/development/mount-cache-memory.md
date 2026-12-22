# Nano mount cache memory spike

The [implemented cache](052-cache.md) combines the old parent cache and post-boot scratch. The measurements below describe the earlier baseline.

**Decision for bd2e616** — Keep the 192 KiB firmware window. Prototype three shared listing pages in the existing scratch tail, starting in the simulator. The capacity looks viable. Code size and physical RAM ownership still need proof. This investigation made no change to the installed firmware.

## What fits

The [linked layout](../firmware/player-layout.md) reports 4,660 bytes between low RX and the proof page. Preserving the 4,096-byte minimum leaves **564 bytes for additional code and constants**. Shrinking RX by one 4 KiB page would fail that minimum. The upper 64 KiB of SYSRAM1 is Loader margin. Keep the CAL mirror, proof page and both stack reservations intact.

The following ranges are half-open. Sizes come from the Thumb build and the linked memory verifier.

| SYSRAM0 | Bytes | Use |
| --- | ---: | --- |
| 0x03004000–0x03007000 | 12,288 | Media 11,552 and NativeCard 616 leave 120 bytes, including the required 32-byte gap. |
| 0x03007000–0x03008000 | 4,096 | Reserved as WAV PCM by the verifier. Candidate after the boot proof. Leave the last 32 bytes untouched for the diagnostic marker. |
| 0x03008000–0x0300b000 | 12,288 | Process stack, crash record and emergency stack. |
| 0x0300b000–0x03010000 | 20,480 | Secondary candidate only. Includes [stock settings and input addresses](../hardware/board-map.md). No exclusive ownership proof. |
| 0x03010000–0x03021c00 | 72,704 | Native playback arena and FAT links. Keep the entire reservation. |

The [media initializer](../../board/src/bin/player/media.rs) places NativeCard immediately before the tail. The [boot proof](../../board/src/bin/player/size.rs) uses the full 16 KiB scratch first. The IRQ player's [WAV input](../../board/src/bin/player/native.rs) feeds the same native renderer reserve as compressed playback. Its 5,224 stereo frames are in the codec arena. No active tail consumer was found in this player after boot. The [diagnostic marker](../../board/src/core_start.rs) starts at 0x03007fe0. Other firmware profiles keep their own contracts.

Folders occupies 9,392 bytes within Media. Its components include the 3,880-byte compact catalog, 1,488-byte folder, 1,328-byte directory work area, 1,268-byte browser cache and 1,108-byte catalog scan. A complete catalog copy would consume almost the entire candidate region. The existing folder cache also holds prefetch state.

## Proposed first experiment

- Reserve three 1,280-byte slots and 224 bytes of shared bookkeeping at 0x03007000–0x03007fe0. Each physical page needs eight entries plus lookahead (9 × 120 bytes), a 24-byte directory position and up to 176 bytes for keys, cursor, focus and other state. Use in-place writes. Avoid copying pages onto the stack.
- Start with Folders. Key by mount generation, parent cluster and page. Save the listing when leaving it. Promote hits and evict the least recently used page. Keep audio servicing first. Clear on removal, remount, I/O failure or loss of Music ownership. Reject late fills from abandoned navigation.
- Then test Artists and Albums with compact rows keyed by view, group identity and window. Preserve playable keys and navigation context. A label alone cannot restore a queue. Fall back to scanning when a window does not fit. Keep the pinned playback queue independent. Cache residency lasts until eviction or invalidation.
- A read-only count on Saturn found 724 visible WAV, FLAC and MP3 files in 12 artist directories. Including the music root gives 98 eight-entry pages, or 122.5 KiB at the proposed fixed slot size. Hozier alone spans seven pages. This is a locality experiment. The share and installed card can differ.
- Measure SD reads and input-to-complete-frame time on cold entry, Back, reopening, fourth-page eviction, switching views and card replacement. Require zero listing reads on complete hits, stable queue identities, no stale rows across mounts and no playback regression. Recheck linked size early. Reuse or replace existing cache logic if the RX margin is insufficient.
- Before bench use, update the layout, linker and verifier together to express the post-proof owner. Keep the proof and marker. Verify exact audio replay, stack bounds and cache boundaries, then check cold and warm boots, standby, USB transitions and card swaps on unloaded hardware. Leave the 20 KiB gap out of the first build.

## Evidence and reproduction

The temporary patch below was applied in an isolated worktree at bd2e616. The size assertions produced an identical player ELF (SHA-256 f269fce587eaaa14d6409ab7ce31f26c3950a8a1f53dcaae2d906571d82a58ab). The simulator ran the original verified ELF. At the first simulated button input it filled both candidates, trapped overlapping writes through the board write hook and checked both patterns again at normal teardown.

All 31 tests passed. **25 simulator instances armed and retained both patterns** (19 in nano_endurance, six across nano, lifecycle and standby). Tests using other input paths can finish without arming. This covers sampled execution after input, including mixed playback, browsing and repeated stops. It cannot establish hardware aliasing, Loader behavior, exhaustive DMA coverage or actual cache performance.

Save this note's path as NOTE before moving to a clean disposable worktree at bd2e616. Use a machine with the normal player and simulator prerequisites.

```sh
sed -n '/^```diff$/,/^```$/p' "$NOTE" | sed '1d;$d' | git apply --unidiff-zero -
./scripts/player.sh build
export NANO_RX="$(./scripts/player.sh path)"
cargo run --offline --locked -p opendac-xtask -- verify-memory "$NANO_RX"
cargo test --offline --locked --release -p opendac-sim --test nano_endurance --test nano --test lifecycle --test standby -- --ignored --nocapture
```

<details>
<summary>Temporary probe for bd2e616</summary>

```diff
diff --git a/board/src/bin/player/media.rs b/board/src/bin/player/media.rs
index d2f898a..fa5a0d1 100644
--- a/board/src/bin/player/media.rs
+++ b/board/src/bin/player/media.rs
@@ -648,0 +649,10 @@ use playback::native_stop;
+
+const _: () = {
+    use opendac_board::library::{Folders,Compact};
+    assert!(size_of::<Media>() == 11552);
+    assert!(size_of::<NativeCard>() == 616);
+    assert!(size_of::<Folders>() == 9392);
+    assert!(size_of::<Compact>() == 3880);
+    assert!(size_of::<Option<Entry>>() == 120);
+    assert!(3 * (9 * size_of::<Option<Entry>>() + 24 + 176) + 224 + 32 == 4096);
+};
diff --git a/board/src/fat.rs b/board/src/fat.rs
index 2f9c690..800c160 100644
--- a/board/src/fat.rs
+++ b/board/src/fat.rs
@@ -1633,0 +1634 @@ mod tests {
+const _: () = assert!(core::mem::size_of::<DirectoryPosition>() == 24);
diff --git a/sim/src/nano/bus.rs b/sim/src/nano/bus.rs
index bbff0e1..7b3382e 100644
--- a/sim/src/nano/bus.rs
+++ b/sim/src/nano/bus.rs
@@ -150,0 +151 @@ pub struct Board {
+    guard_cache: bool,
@@ -194,0 +196 @@ impl Board {
+            guard_cache: false,
@@ -550,0 +553,5 @@ impl Board {
+        if self.guard_cache {
+            for (lo,hi) in [(0x03007000,0x03007fe0),(0x0300b000,0x03010000)] {
+                assert!(address >= hi || address.saturating_add(bytes) <= lo,"cache conflict {address:#x}");
+            }
+        }
@@ -590,0 +598,6 @@ impl Board {
+        if !self.guard_cache {
+            self.guard_cache=true;
+            eprintln!("armed post-boot RAM checks");
+            self.ram[0x7000..0x7fe0].fill(0x5a);
+            self.ram[0xb000..0x10000].fill(0xa5);
+        }
@@ -1016,0 +1030,10 @@ fn gcd(mut a: u64, mut b: u64) -> u64 {
+
+impl Drop for Board {
+    fn drop(&mut self) {
+        if self.guard_cache && !std::thread::panicking() {
+            assert!(self.ram[0x7000..0x7fe0].iter().all(|&x| x==0x5a));
+            assert!(self.ram[0xb000..0x10000].iter().all(|&x| x==0xa5));
+            eprintln!("both RAM patterns intact");
+        }
+    }
+}
```

</details>
