# Echo Nano boot and recovery evidence · 2026-12-16

**[First diagnostic boot confirmed](history/hello.md#first-hardware-result). The original application was restored and USB storage returned.** The owner confirmed a FiiO SNOWSKY Echo Nano with **HW 1.0.0 and SW 1.6.0**. Loader identity and any prior service history remain unknown. The recovery case that blocks installation is a structurally valid application that crashes immediately after handoff, before ordinary USB storage or the menu becomes usable.

## Bench observation on the owner’s unit

HW 1.0.0 / SW 1.6.0, macOS. Both FAT32 volumes were ejected. The owner reported a dark screen after reconnecting from power-off with Previous held. The Mac saw a transition from mass storage `071b:3203` to `2207:262d`, bcdUSB `0x0201`, interface `ff/06/05`. The [Nano community Loader tool](https://github.com/renatolousan/echo-nano-gapless/blob/main/tools/echoloader.py) returned chip ID C262 and 983,040 sectors. Two sequential reset requests were needed. The first returned to Loader, the second restored normal USB storage with both volumes mounted. No flash write commands were issued during that initial rehearsal.

Both 11 MiB application slots (LBA 0 and 26624) were read twice in blocks and verified identical. Their SHA-256 is `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Backups stay outside Git. These cover application slots only. They are not retail update files or a full flash backup.

The installed build is dated 2026-08-03. Comparing each slot with the first 11 MiB of the [official 1.6.0 image](history/standalone.md#direct-comparison-of-nano-releases) dated 2026-08-04 shows 277 changed bytes. Two are the dates in the mirrored headers and 275 are in the code region of module 27 (zero-based). The retail file also has a four-byte trailer. Preserve separate fingerprints. The functional impact of the changes is unknown.

## Recovery after Hello

On 2026-12-16 the Nano reappeared as `2207:262d` after the Hello test. The requested sequence combined Previous with [FiiO’s ten-second forced restart](https://www.fiio.com/newsinfo/1132454.html) while connected. The Mac recorded enumeration, not button timing. Chip C262 and 983,040 sectors matched. The full primary slot matched Hello and the secondary matched the original backup. Only the primary slot was restored from the original local backup. Its header block was committed last.

Before restarting, both 11 MiB readbacks matched the original digest above. The first reset returned to Loader. After a second reset the Mac mounted both the 262.1 MB ECHO NANO volume and 127.9 GB card. The owner confirmed the stock menu, then powered off and back on using the battery and confirmed 1.6.0 in About. No retail update was involved. This demonstrates one recovery from a running application without USB or normal shutdown. It does not prove automatic fallback, survival of a damaged loader or recovery from arbitrary early crashes.

## Recovery after the interactive menu

The owner reached Loader again from both [menu builds](history/menu.md#bench-calibration). With wheel left and buttons up, the physical key used for Loader was the **right end of the rocker**, farther from the wheel. On the restored 1.6.0 stock list, the owner confirmed this same end moved the highlight **down** and the left end moved it **up**. For this orientation use the right end for Loader regardless of the Previous label used in earlier reports. The baseline menu omits the ADC. The [rocker build](history/adc.md#corrected-menu-on-hardware) reads it after boot.

Before restoring, the primary slot matched the calibrated menu and the secondary matched the original backup. After writing only the primary slot, both full 11 MiB readbacks matched the original SHA-256. The first USB reset returned to Loader and the second brought back both stock USB volumes. Both were ejected without forcing unmount.

## RX192 recovery evidence

The isolated `menu192-native` bench run verified a no-write Live → USB Loader → Live round trip on HW 1.0.0. The archived receipt and both full slot readbacks are in `target/deploy/slots-lugc2aqg/`. Preserve that chain and the pinned RX152 baseline candidate and ELF for native restore. The software-requested transition depends on responsive Live firmware. Record battery cold boot and independent hardware Loader entry separately, with the installed image digest, key sequence, power conditions, enumeration and return to the expected firmware. Recovery from early application failure and interrupted writes remains open. [Isolated spike](firmware/firmware-size.md#isolated-rx192-irq-spike) · [RX152 rollback](history/pinned-deploy.md#roll-back-to-the-pinned-rx152-player)

## Recovery evidence

| Evidence | Implication for this unit |
| --- | --- |
| FiiO's 1.6.0 release notes describe a power-on sequencing change. FiiO documents a retail update staged on internal storage and a forced reboot for freezes. [Nano release thread](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232), [Nano FAQ](https://www.fiio.com/newsinfo/1132454.html) | The retail process needs storage access for staging. The FAQ gives no application-independent service procedure. Reinstall, downgrade and updater behavior after an early crash remain unknown. |
| The same forum user, `romiq`, reported HW 1.0.0 / SW 1.6.0 on August 31 and a failed retail update to 1.7.0 on September 2. An update screen appeared briefly, the staged IMG disappeared and the player still booted into 1.6.0. [FiiO forum, replies 27–28](https://forum.fiio.com/phoneNote/showNoteContent.do?id=202605161533005115232) | This is an exact HW/SW match for an update failure with a usable player. It shows that the update screen and file removal alone cannot confirm installation. The cause and loader identity were unreported. |
| On HW 1.0.0 / SW 1.7.0, a failed application boot-looped. Ordinary storage initially worked, but both application regions still held the failed build after stock was staged. The operator eventually accessed USB Loader, restored both regions and verified the bytes by readback. The owner reached the normal menu. [October 14 incident record](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/recovery-lessons-2026-10-14.md) | Closest documented boot-loop recovery. The successful entry timing was uncertain, the restore used redated 1.7.0 stock code, and another update appeared on restart. This leaves the final installed bytes and applicability to 1.6.0 unresolved. |
| A community mirror lists a Nano service package labeled HW 1.0 / SW 1.4.0 and attributes the material to FiiO Support. The factory-loader audit found a service branch before application load and identified the package loader's version string as 4.15. [Mirror manifest](https://github.com/BlackVllad/ECHO-Firmware-Tool#firmware-files-reference), [factory-loader audit](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/factory-loader-analysis.md) | The package's provenance, compatibility with the owner's unit and effect on its loader and storage remain unverified. The boot order supplies a hypothesis for offline testing. |
| The 2.0.0 gapless project reports a working USB Loader path on a player whose ordinary updater refused official files. Community reports after interrupted 3.0.0 updates describe both a verified repair and a case with no USB enumeration. [2.0.0 project](https://github.com/renatolousan/echo-nano-gapless#readme), [3.0.0 repair report](https://www.reddit.com/r/FiiO/comments/1yj84c6/echo_nano_completely_dead_after_official_v300/), [no-enumeration report](https://www.reddit.com/r/snowsky/comments/1ylbufq/help_pls_snowsky_echo_nano_completely_bricked/) | These are different firmware or failure conditions. USB ID `2207:262d` alone cannot identify the loader stage or establish a usable transport. Two copies can both contain a bad application. |
| NaniteCFW describes returning to stock code through the regular updater with a later build date. [NaniteCFW recovery notes](https://github.com/maaraneasi/nanitecfw/tree/e16fe09008f05988db6a93b28335959c00c35bbf#recovery) | The report assumes a reachable updater and uses a modified container. Acceptance of the untouched 1.6.0 retail IMG as a reinstall or downgrade remains unverified. |

## Offline boot model

The audited loader checks two 512-byte headers, loads startup code and data, and clears BSS. A failed load can return control to the loader and lead to an attempt from a configured second region. The routine spins when every configured load returns a failure. The audit leaves open what happens when an application takes control and crashes. [Factory-loader audit](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/factory-loader-analysis.md#application-validation-is-not-a-crash-watchdog)

The Rust [recovery boot model](../xtask/src/recovery.rs) records the last reached stage and stopping reason for a single synthetic boot. Loader reachability, the service decision, secondary-region configuration and application outcomes are inputs. The identical-copy scenario supplies the same early crash outcome for both regions. The modeled outcomes describe the audited boot ordering. Applicability to the owner's loader remains open.

| Scenario | Last reached stage | What the model establishes |
| --- | --- | --- |
| Primary load rejected, configured secondary starts | Secondary startup | Rejection before handoff can reach the secondary load in the same boot. |
| Primary load rejected, secondary configuration unknown | Primary load | The retry remains unresolved. |
| Both configured loads rejected | Loader loop | The loader runs out of configured load attempts before handoff. Subsequent reset or recovery remains unknown. |
| Valid application crashes after handoff, both copies contain it | Primary handoff | The trace stops at the crash. Watchdog, reset state and any later retry remain unknown. |
| Service selected with the same crashing copies | Loader service branch | The decision precedes either load. Enumeration, usable command transport and restoration require separate evidence. |
| Loader unavailable | Boot start | No earlier-stage recovery transition is established. |

The [board emulator](../board/README.md#earlier-startup-and-playback-proofs) supplies a stack and Thumb entry to one core. The [retail measurements](history/standalone.md#direct-comparison-of-nano-releases) support testing that hypothesis. They leave open which core starts, vector routing, live RAM, peripheral state, watchdog behavior and when loader memory becomes reusable. In particular, the audited factory loader relocates to `0x0304a000` with initial SP `0x03090000`. Check the entire live loader footprint and stack against the ELF before trusting any board allocation.

## Offline verification

From the repository root, run the Rust recovery model and its tests. Both use synthetic inputs.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- recovery boot-model
cargo test --offline --locked -p opendac-xtask recovery
```

For stock file identification, supply an already extracted local IMG stored outside the workspace.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- recovery stock /path/to/NANOV160.IMG
```

| FiiO archive | Member | SHA-256 of whole IMG | Header copy offset |
| --- | --- | --- | --- |
| [1.6.0](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) | NANOV160.IMG | `a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730` | `0xa58000` |
| [3.0.0](https://fiio-firmware.fiio.net/ECHO%20NANO/ECHO%20NANO%20V3.0.0.zip) | NANOV300.IMG | `5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780` | `0xa5c000` |

Both archive members were checked in memory against the Rust [recovery checker](../xtask/src/recovery.rs). These are locally measured fingerprints. Each IMG is 11,534,340 bytes including the four-byte trailer. The reader checks the [container layout](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/tools/rknano_fw.py), mirrored header, 91 module code/data source bounds and module 0 prefix. It requires a whole-file SHA-256 match and consistent release fields, regardless of filename. Exit 0 identifies an exact known retail file. Any other result is a refusal, including an unknown genuine release. The digest covers the trailer without separately interpreting its CRC. A match cannot authenticate the publisher, identify a connected unit, establish service compatibility or predict boot success.

## Evidence needed to revisit the decision

1. Identify the loader shipped with the HW 1.0.0 / SW 1.6.0 lineage from FiiO records or a matching test unit. Establish the repeatable entry and exit conditions when the application fails before ordinary USB storage, and verify usable service transport after enumeration. Determine what remains reachable if the loader itself fails.
2. Establish the provenance and compatibility of restore media for that lineage, including same-version and downgrade rules. Document which regions the process changes, whether it preserves the installed loader and what user data it affects. The retail IMG fingerprint identifies a file. Service compatibility requires separate evidence.
3. Obtain a repeatable recovery record from a matching unit with a valid application that fails immediately after handoff, ordinary storage unavailable and no pending retail update. The record must verify restored application contents and loader preservation, then show repeated cold boots into the expected stock version. No public record located in this review met those conditions for HW 1.0.0 / SW 1.6.0.
