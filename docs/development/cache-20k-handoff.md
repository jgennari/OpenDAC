# 20 KiB handoff and capacity follow-up

**Decision for local v0.5.2 at 23ea4a5** — Keep the range unallocated. The saved OpenDAC handoff and player simulation both leave it alone. A physical ownership test still needs a smaller diagnostic build. No device writes or flash during this investigation.

## Who touches the memory?

The Nano TRM §12 Table 12-1 places the interval in SYSRAM0. The 32 KiB block starting at `0x03008000` also contains the process stack and crash area. Keep the entire block clocked. The emergency stack descends from `0x0300b000`. The codec arena starts at the exclusive end `0x03010000`. See the [layout](../../src/nano_layout/mod.rs) and [startup](../../board/src/bin/player/device.rs).

I traced every overlapping memory request through the [offline Loader replay](../cleanup-loader.md), including sector destinations. Both saved 1.4 and 1.5 references have the same NandBoot2 digest, so these are repeats of one Loader implementation.

| Handoff per reference | Reads | Writes in the interval |
|---|---:|---|
| Saved stock 1.6.0 slot | 0 | 14,008 bytes at `[0x0300b000, 0x0300e6b8)` and 128 at `[0x0300e6bc, 0x0300e73c)` |
| Current OpenDAC | 0 | 0 |
| Legacy destination and two damaged header cases | 0 | 0 |

The stock run is a positive control. Its second span matches the [known overlay destination](../history/hybrid-usb.md). The OpenDAC replay reached Reset at `0x03050484` with SP `0x03004000` and VTOR `0x03050000`. The interpreter starts at the relocated Loader entry, substitutes storage, log and cleanup hooks and stops at handoff. It cannot establish the identity of the installed Loader or what earlier boot stages, real peripherals or reset paths access.

Separately, the [runtime guard](cache-20k-probes.md#memory) passed 59 linked tests with 76 intact final patterns on the flashed ELF (SHA-256 `6ea2b4556927d9ba3775379d0ee8a392a430c6b5f2015f46192555abf015d1dc`). The Loader and runtime runs use separate synthetic RAM. Neither proves physical ownership.

## Diagnostic cost and next experiment

The verified player has 4,104 B free before the high page and must keep 4,096 B. I compiled two disposable read-only probes in an isolated checkout. They sample 5,120 words at the start of the boot proof, after DAC probing, and again during a size request. Writing the two results separately left 4,036 B. Serializing all five words together left 4,044 B. **Both failed the memory gate.** Neither was installed. This is a code space constraint independent of the potential cache RAM.

Recover at least 52 more low RX bytes for the smaller experiment, with additional room for instrumentation. Keep the proof and stack limits intact. Move the first baseline earlier to cover startup and add boundary samples. Restrict on-demand sampling to quiescent points so a long synchronous read cannot interrupt audio. Verify timing and replay before any bench install. Follow the [hardware gates](cache-20k.md#is-0x0300b0000x03010000-available) before any writes. A changing baseline stops the experiment. A stable result still needs an audit for readers and aliasing.

If qualified, use the [guarded budget and measured Saturn directory sizes](cache-20k-budget.md#recommended-layout-for-saturn). Keep the protected parent, use one cooperative index scan per mount and checkpoint every second Files page. The model includes full-width numbering and a separate stable order. It leaves 512 bytes for recent titles. Long text and oversized catalogs still need fallback. Measure real sector counts and latency before changing playback prefetch.

## Reproduction

Use an isolated checkout at 23ea4a5 with the original absolute ELF path in NANO_RX and the private target directory in DATA. Follow the [existing commands](cache-20k-probes.md) through the two linked test invocations, substituting this commit. Apply the first patch below with `git apply --unidiff-zero` and run the following. The five runs per reference are stock, player, legacy destination, signature and mirror.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- verify-loader --elf "$NANO_RX" --data "$DATA" 2>access.log
awk '/^begin/{i++} /^access/{print i,$2,$3}' access.log | sort | uniq -c
```

Apply the second patch separately to reproduce the smaller size experiment with `./scripts/player.sh build` and `cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)"`. Expect a refusal. Keep it offline.

```diff
diff --git a/xtask/src/loader.rs b/xtask/src/loader.rs
index 8b7cb40..a47f9c2 100644
--- a/xtask/src/loader.rs
+++ b/xtask/src/loader.rs
@@ -29,0 +30,2 @@ struct Memory {
+    pc: u32,
+    kind: char,
@@ -35,0 +38,3 @@ impl Memory {
+        if address < 0x03010000 && address.saturating_add(size as u32)>0x0300b000 {
+            eprintln!("access {:x} {} {:x} {}", self.pc,self.kind,address,size);
+        }
@@ -63,0 +69 @@ impl Bus for Memory {
+        self.kind = 'R';
@@ -69,0 +76 @@ impl Bus for Memory {
+        self.kind = 'W';
@@ -90,0 +98 @@ fn execute(raw: &[u8], slot: &[u8]) -> Result<Execution, String> {
+    eprintln!("begin");
@@ -94,0 +103 @@ fn execute(raw: &[u8], slot: &[u8]) -> Result<Execution, String> {
+        pc: 0, kind: 'S',
@@ -107,0 +117,2 @@ fn execute(raw: &[u8], slot: &[u8]) -> Result<Execution, String> {
+        memory.pc = pc;
+        memory.kind = 'S';
```
```diff
diff --git a/board/src/bin/player/size.rs b/board/src/bin/player/size.rs
index 0bdad77..3502270 100644
--- a/board/src/bin/player/size.rs
+++ b/board/src/bin/player/size.rs
@@ -44 +44,13 @@ fn mix(hash: u32, word: u32) -> u32 {
-pub struct Proof([u32; 3]);
+// Offline size experiment only. Not qualified for a physical target.
+#[inline(never)]
+fn sample() -> u32 {
+    let mut hash = SEED;
+    for offset in 0..5120 {
+        #[expect(unsafe_code)]
+        let word = unsafe { (0x0300_b000 as *const u32).add(offset).read_volatile() };
+        hash = mix(hash, word);
+    }
+    hash
+}
+
+pub struct Proof([u32; 3], u32);
@@ -58 +70 @@ impl Proof {
-        for (out, value) in report[8..20].chunks_exact_mut(4).zip(self.0) {
+        for (out, value) in report[8..28].chunks_exact_mut(4).zip([self.0[0], self.0[1], self.0[2], self.1, sample()]) {
@@ -66,0 +79 @@ pub fn run() -> Proof {
+    let initial = sample();
@@ -75 +88 @@ pub fn run() -> Proof {
-        return Proof([hash, 0, 0]);
+        return Proof([hash, 0, 0], initial);
@@ -82 +95 @@ pub fn run() -> Proof {
-        return Proof([hash, code, 0]);
+        return Proof([hash, code, 0], initial);
@@ -99 +112 @@ pub fn run() -> Proof {
-    Proof([hash, code, ram])
+    Proof([hash, code, ram], initial)
```
