# Echo Nano boot and recovery evidence · 2026-12-16

**Go for host-only development. No-go for experimental installation on the owner's Nano.** The owner estimates 1.6.0. Hardware revision, installed software and loader are unconfirmed. Keep the player unchanged. The failure to plan for is a structurally valid application that crashes immediately after control transfers, before ordinary USB storage or the menu becomes usable.

## What has actually worked

| Evidence | Implication for this unit |
| --- | --- |
| [FiiO Nano release instructions and 1.6.0 notes](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232) describe a retail IMG staged on internal storage, SD removed, followed by safe eject and restart. The 1.6.0 change concerns power-on sequencing. The [Nano FAQ](https://www.fiio.com/newsinfo/1132454.html) describes a forced reboot for freezes. | Staging requires storage access. Neither source establishes which stage runs the updater, how to reach it after an early crash, or whether it accepts a reinstall or downgrade. A reboot can simply repeat the failure. |
| [NaniteCFW recovery](https://github.com/maaraneasi/nanitecfw/tree/e16fe09008f05988db6a93b28335959c00c35bbf#recovery) describes returning to stock code via the regular updater with a later build date. | An original retail file may be refused. The project describes a modified container and assumes the normal update path still works. The exact 1.6.0 version policy is unknown. |
| [Nano HW 1.0.0, SW 1.7.0 incident](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/recovery-lessons-2026-10-14.md) documents a boot loop. Mass storage initially worked, yet after staging a restore both application regions still held the failed build. USB Loader access eventually allowed both regions to be restored and read back. The owner confirmed the normal menu. | Strong evidence for recovery without a working application on **one Nano**. The exact successful entry sequence during failure was uncertain. The restore used redated stock code and another update appeared on restart. The final menu alone cannot identify the installed bytes. |
| [Nano 2.0.0 project](https://github.com/renatolousan/echo-nano-gapless#readme) reports USB Loader access and two identical 11 MiB stock regions on a player whose ordinary updater refused official files. | Corroborates a separate path. Updater refusal differs from a crash before application startup. Neither two copies nor USB ID `2207:262d` establishes automatic rollback, immutable ROM access or loader identity. |

## Boot model to test offline

The [factory loader audit](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/factory-loader-analysis.md) reports a USB upgrade decision before application launch in a [community-hosted 1.4.0 factory package](https://github.com/BlackVllad/ECHO-Firmware-Tool#firmware-files-reference). Its service provenance and equivalence to the owner's loader remain unverified. The audit describes matching two 512-byte headers, loading startup code and data, and clearing BSS. A failed load may lead to a second attempt. A successful transfer followed by a crash may never return to that decision. No verified fallback was found for an unavailable loader.

The [board emulator](../board/README.md#synthetic-handoff) supplies a stack and Thumb entry to one core. The [retail measurements](standalone.md#direct-comparison-of-nano-releases) support testing that hypothesis. They leave open which core starts, vector routing, live RAM, peripheral state, watchdog behavior and when loader memory becomes reusable. In particular, the audited factory loader relocates to `0x0304a000` with initial SP `0x03090000`. Check the entire live loader footprint and stack against the ELF before trusting any board allocation.

For a future host model, separate rejection before transfer, a crash after transfer with both copies identical, and an independent service decision before either load. Record the last reachable stage for each case. Keep unknown reset and retry transitions explicit. A passing emulator marker establishes only the modeled execution.

## Offline verification

From the repository root, use Python 3.11+ with the standard library. Supply one already extracted local IMG on the host. Keep firmware outside the workspace and off the player.

```sh
python3 -B -m unittest discover -s board/recovery -v
python3 -B board/recovery/stock.py /path/to/NANOV160.IMG
```

| FiiO archive | Member | SHA-256 of whole IMG | Header copy offset |
| --- | --- | --- | --- |
| [1.6.0](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) | NANOV160.IMG | `a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730` | `0xa58000` |
| [3.0.0](https://fiio-firmware.fiio.net/ECHO%20NANO/ECHO%20NANO%20V3.0.0.zip) | NANOV300.IMG | `5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780` | `0xa5c000` |

Both archive members were checked in memory against [the reader](../board/recovery/stock.py). These are locally measured fingerprints. Each IMG is 11,534,340 bytes including the four-byte trailer. The reader checks the [container layout](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/tools/rknano_fw.py), mirrored header, 91 module code/data source bounds and module 0 prefix. It requires a whole-file SHA-256 match and consistent release fields, regardless of filename. Exit 0 identifies an exact known retail file. Any other result is a refusal, including an unknown genuine release. The digest covers the trailer without separately interpreting its CRC. A match cannot authenticate the publisher, identify a connected unit, establish service compatibility or predict boot success.

## Evidence needed to revisit the decision

1. **Minimal owner information.** Use existing notes or a cropped About photo showing exact model, HW revision if displayed and full SW version. Include any known prior custom or service installation. Leave unknown fields unknown. No serial, device dump, connection or mode change is needed.
2. **Check records only.** Seek FiiO documentation matching that revision and software lineage for application-independent entry and safe exit, compatible restore media and its provenance, version restrictions, affected storage and data loss. Distinguish application restoration from loader replacement. Stop at any mismatch. No such 1.6.0 recovery demonstration was located in the sources above.
3. **Require evidence of actual recovery.** Look for a repeatable service record or matching spare-unit demonstration with the application already unable to start, ordinary storage unavailable, and no pending retail update. Require independent entry, identified loader and media, preservation of the loader, verification of restored contents, and repeated cold boots to the expected stock version. A healthy-unit enumeration alone leaves this gate open. Do not induce a failure on the owner's device. If the evidence remains incomplete, continue offline only.
