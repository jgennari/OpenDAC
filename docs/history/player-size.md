# Native player size probe

> These measurements used the retired synthetic player-size build. [Active builds](../build-map.md)

Run `./scripts/player-size.sh` with the `thumbv7m-none-eabi` target and
`llvm-tools` component already installed. It builds offline with the workspace
lockfile, `opt-level=z`, fat LTO, one codegen unit and aborting panics. The five
ELFs, link maps, section listings and symbol listings are in `target/player-size`.

## Linked image

Measured in bytes with rustc 1.96.0. Image is the loadable RX span
including the two vector words, alignment and unwind index. Each stage uses
the same entry point and links the reachable paths for that stage. The
differences include LTO effects and changes in the caller.

| Stage and linked paths | Image | Added | Above baseline | BSS |
| --- | ---: | ---: | ---: | ---: |
| Baseline entry and spin loop | 40 | 0 | 0 | 0 |
| SD initialization and one sector read | 2,428 | 2,388 | 2,388 | 0 |
| FAT32 mount and directory iteration through SD | 5,628 | 3,200 | 5,588 | 0 |
| Library root scan, sorting and selected title | 10,592 | 4,964 | 10,552 | 916 |
| Library commands, WAV open and refill, PCM expansion and I²S queue service | 16,068 | 5,476 | 16,028 | 10,516 |

The SD host and DMA sink use opaque inputs and outputs to keep the linked
paths reachable. The ELF is a link-only measurement. Its scope ends at those
two interfaces and excludes display rendering, physical input, controller
drivers, codec setup, USB and Loader integration.

The [menu builds](menu.md#reproduce-offline) use 16 KiB legacy and 32 KiB Live
RX windows with a 1 KiB vector table. Substituting that table for the probe's
8 bytes gives a **17,084-byte** full-stage span, **700 bytes over 16 KiB** and
**15,684 bytes under 32 KiB**. Those gaps compare the probe alone with the
window sizes. Integrated menu size requires a fresh link with shared code and
the missing firmware paths.

## RAM

The full stage's **10,516 bytes of BSS** consist of `Library` (916 bytes),
two expanded stereo slot blocks (7,680 bytes total), and one PCM16 refill
block (1,920 bytes). At the probe's synthetic addresses, BSS ends at
`0x03002914`, leaving **1,772 bytes** before the reference stack floor at
`0x03003000`. The stack window is 4 KiB.

The FAT volume's 512-byte sector cache, SD receive staging sector and WAV
decode scratch (512 bytes each) are local to the probe, along with mount-time
storage and the card, UI, cursor and queue state. They are outside the BSS
figures. The RAM gap describes address space before the stack floor. Peak
stack use and hardware RAM availability remain unmeasured.
