# USB File performance plan

Start from main at 4b48ed6 and keep the verified eb559f5 image available for recovery. The [HW 1.0.0 bench](../firmware/usb-modes.md#internal-clock-bench-on-eb559f5) measured 2.209/1.547 MB/s SD read/write and 1.330/0.354 MB/s internal. These are single trials. Establish repeatability before attributing changes to firmware.

## Parallel work

Use Threave Codex with GPT-6.3-Astra for design and independent review and GPT-6.2-Sol for implementation and tests. The parent owns integration, the Mac and Nano, shared interfaces, build verification and roadmap edits. No child accesses USB hardware, private backups or target/dist.

Start three Astra reviews together. Each returns a short design, failure modes, test matrix and a go or stop decision for its own lane. Start each Sol task as soon as its design is ready. Other lanes can continue independently. The parent prepares the baseline and measurement format concurrently.

Create each branch from the same starting commit with `git worktree add -b feat/usb-<lane> ../EchoLab-usb-<lane> 4b48ed6`. Give the design and implementation agents sequential ownership of that lane's worktree. Split independent simulator work into its own branch. Use separate Cargo targets and limit concurrent compilation if the Mac shows contention.

| Lane | Astra question | Sol deliverable and ownership |
| --- | --- | --- |
| internal | Where could [aeb4e4a](../firmware/usb-modes.md#interrupted-file-session-on-aeb4e4a) stall during enumeration or background writes? | Instrument board/src/emmc.rs and its register tests. Separate diagnostics, read batching and write batching into independently selectable commits. |
| sim | Parent supplies the internal command and fault matrix | In sim/src/nano/emmc.rs and its tests, reproduce the physical card's addressing and stop/busy behavior, then inject failures. Run alongside the driver work. |
| width | What evidence supports D1–D3 connectivity and safe recovery? | In board/src/sd.rs and board/src/sd/, build capability and fallback tests. Keep physical switching disabled pending review. Record evidence in a dedicated development note. |
| pipeline | Which USB and media operations can safely overlap? | In board/src/bin/player/usb/file.rs and board/tests/usb_file.rs, trace bank ownership and prototype read overlap. Keep writes separate. |

Parent owns any changes to shared File adapters, Control reports, linked replay, feature flags, linker layout and bench scripts. Agree on counter widths, units and reset semantics before implementation. Track exact child run IDs, review each diff and test log, commit each feature with tests and documentation, then archive completed children. Integrate approved changes individually in the existing release/v0.5.13 worktree after fast-forwarding it to the starting commit. Keep experimental combinations off main until verified.

## Experiments and stop conditions

### Internal storage

1. Keep the 24 MHz single-sector path. Measure command, FIFO, stop, busy and ready times separately, with bounded waits. Capture the last command, status, error and USB reset state. Prove what survives a forced restart before relying on retained RAM. If state is lost, use host traces and a bounded failure return to Control. Never log to the media under test.
2. Exercise byte and sector addressing, range limits, CRC errors, short transfers, stop failures and stuck busy states. Check both logical units after faults. An interrupted write may have committed a prefix. Never retry it blindly.
3. Test internal reads at two, four and eight sectors in order, initially with a write-protected host view. Keep single-sector writes for the first writable comparison. Only then try multi-sector writes starting at two. Hold clock, SD width and USB scheduling constant. Stop increasing batch size when gains flatten or a fault occurs.
4. Aim for 2 MB/s reads and examine whether 0.8 MB/s writes are feasible. If busy time dominates, document that limit and keep the safest measured setting.

### Removable SD width

1. Reconcile the [stock pin mux and one-bit initialization](0513-sd.md#bus-width) with board evidence, pin conflicts and card capabilities. Separate SoC support, card support and actual wiring. Keep the clock at 24 MHz.
2. Require a reviewed safe pin configuration and recovery sequence before a hardware probe. Use a backed-up test card without exposing writable storage. Compare known sectors at one bit and four bits after card and controller negotiation. Test removal and reinitialization. On mismatch, timeout or CRC error, retire the session and verify one-bit recovery from a fresh initialization.
3. If evidence or recovery is insufficient, leave one bit enabled and record the missing evidence. Otherwise repeat across resets and cards before enabling writes. The four-bit raw ceiling is 12 MB/s. Measure actual throughput separately. Defer clock increases.

### USB pipeline

1. Trace the [existing alternating banks](scsi.md), USB completion, FIFO waits and storage service on the same commands. Session counters include other filesystem traffic. Their difference from file throughput cannot establish the overlap opportunity.
2. Try filling the inactive bank while USB transmits the previous bank, within the current command and transfer length. Preserve exclusive bank ownership and bounded USB service. Consider DMA only after confirming routing, alignment, memory lifetime and cancellation. Keep the synchronous path for comparison.
3. Test 1, 31, 32, 33 and 65 sectors at both link speeds, including reset, eject, removal, faults in either bank, short packets and switching volumes. Discard stale completions. For write overlap, preserve residue and acknowledge success only after media completion. Verify decoder memory is available again after File exit.
4. Target 2.5 MB/s SD reads at one bit without a repeatable write regression. Drop the extra complexity if the gain falls inside normal variation.

## Serial hardware verification

- Run targeted tests in each worktree. Parent runs linked replay at both speeds, `./scripts/check.sh` and `./scripts/build-dist.sh --verify` on each proposed bench revision. Check clean commit, hashes, verification results, skipped checks and firmware space. Avoid running timing-sensitive checks alongside parallel builds.
- Follow [deployment](../deploy.md) and [recovery](../recovery.md). Confirm backups, paused sync, disconnected audio and stable power. Preserve stock recovery and compare full slot readbacks before and after installation. Only one agent controls the device.
- Establish a repeated baseline first. Bench diagnostics and internal reads first if ready, then the independent one-bit pipeline and isolated width probe. Move a ready low-risk trial ahead of a blocked lane. Defer experimental writes until the corresponding reads pass. Compare each change against its immediate control before combining winners.
- Use the same Mac, port, card and mount order. Record at least three matched 8 MiB trials per finalist, median and range, write through fsync, fresh SHA-256 reads after remount, both mount times, link speed, errors, resets and controller timings. Keep both volumes mounted for normal comparisons. Report isolated tests separately. Verify hashes again before cleanup and eject both disks normally. Group trials to minimize manual wheel exits.
- Halt on any mismatch, unexpected re-enumeration, hang, I/O error or failed eject. Preserve evidence, stop writes, follow recovery and verify both filesystems before continuing. Never force an eject to keep a test running.
- Repeat the combined configuration against baseline. Check Control, DAC digital streaming, playback after File, and Full-Speed hardware when a suitable hub is available. Label replay and physical results separately. Publish measured tradeoffs and remaining gaps in the bench notes and update the roadmap on main.
