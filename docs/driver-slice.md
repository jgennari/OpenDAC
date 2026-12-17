# Isolated stock codec driver slice

The slice runs Echo Nano 1.6.0 Thumb code at its original virtual addresses in Unicorn. Startup enters M0+4162. Shutdown enters M33+2F80 directly with synthetic stream and init state. The active case runs both entries in the same emulator instance, retaining the codec register model between calls.

Run from the repository root with the pinned local slot:

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B board/research/driver_slice.py \
  "$(cat target/usb/backup-path)/slot-0.bin"
```

The program validates the slot SHA-256 and reports the verified cases, mapped ranges, and service boundaries as JSON on stdout. It opens the slot read-only and creates no image or capture files.

## Loaded dependencies

The emulator copies 1,306 bytes from eight stock spans. All ranges include the start and exclude the end. The module bases are M0 at `0x03050000` and M33 at `0x03080440`.

| Module | Virtual address range | Slot offset range | Content |
| --- | --- | --- | --- |
| M0 | `0x03053e5e–0x030540c0` | `0x04dea–0x0504c` | Codec teardown and main startup |
| M0 | `0x030540e8–0x03054158` | `0x05074–0x050e4` | Teardown and startup literals |
| M0 | `0x03054158–0x030541c2` | `0x050e4–0x0514e` | Zero-gain branch and startup wrapper |
| M0 | `0x030541cc–0x030541d0` | `0x05158–0x0515c` | Startup wrapper literal |
| M0 | `0x03065518–0x0306563c` | `0x164a4–0x165c8` | Codec write and read wrappers |
| M0 | `0x03065810–0x0306581c` | `0x1679c–0x167a8` | Transport wrapper literals |
| M33 | `0x030833c0–0x0308345a` | `0x7acdc–0x7ad76` | Shutdown callback |
| M33 | `0x0308345c–0x0308346c` | `0x7ad78–0x7ad88` | Shutdown callback literals |

The slice maps 15 pages at Unicorn's 4 KiB granularity. It admits instruction execution only inside the listed code spans and at the mock entry points. It admits stock data reads from the literal spans and synthetic RAM, with stock writes limited to synthetic RAM. All writable data originates in the fixture.

| Synthetic RAM | Role |
| --- | --- |
| `0x0300426d–0x03004270` | Three bytes cleared by startup, including the failure counter at `0x0300426e` |
| `0x0300d3a8–0x0300d3aa`, `0x0300d3b1–0x0300d3b2` | Filter, gain and balance bytes |
| `0x0300d0cc–0x0300d0cd`, `0x0300d85c–0x0300d85e` | Init and stream guards |
| `0x0300d474–0x0300d478`, `0x0300d7f0–0x0300d7f2` | Callback-cleared word and overlay state |
| `0x0303ffb0–0x03040000` | Stack |

## Uncopied board services

Each of the 18 service entry points contains only a synthetic Thumb return instruction. Host hooks record arguments and supply mock results where required.

| Service | Entry offsets | Mock behavior |
| --- | --- | --- |
| I²C open, send, receive and close | M0+1C56C, +1C97C, +1CC28, +1C794 | Check setup, transaction state, selector bytes, payload size and controller arguments. Provide synthetic status bytes and register readback, or return a nonzero send result in the shutdown failure case. |
| GPIO mux, direction and latch | M0+4DF8, +8F88, +8FC2 | Record bank, pin and value. |
| Delays and logging | M0+19214, +19238, +21DF8 | Record delay arguments and return from logging without reading the format string. |
| Event dispatch | M33+20B4 | Record the `F1, 1` call and return zero. |
| Cleanup | M0+19952, +1B010, +1A41C, +973A, +9690, +218C6, +21570 | Record entry points and return zero. |

## Verification and limits

The CLI verifies ordered startup events against the [startup transcript](../board/research/trace_startup.py) across six settings cases. They cover all filter branches, both gain branches, balance extremes and two synthetic status pairs. Centered balance with zero filter and gain yields 41 codec writes, seven reads, seven delay calls and six GPIO calls.

Shutdown checks active, init-held, stream-idle and failed-transfer cases against the callback transcript in the [teardown replay](../board/research/trace_exit.py). The active callback runs four writes before dispatching `F1, 1` and requesting GPIO2.2 low. With two failed sends the CPU still requests all four writes, and the stock write wrapper suppresses the last two transfers. The test also checks mux and direction order, cleanup calls, final RAM state and clean returns with the original stack pointer. An independent comparison with the existing module-wide replays matched all six startup event lists and all four callback transcripts, including the error count.

The shutdown entry starts after USB callback selection. USB and system power-off paths are outside these ranges. The mock dispatch does not exercise the possible level mute or DMA stop. GPIO events, transfer results and delay arguments describe emulator inputs and software calls. Physical rail transitions, I²C ACK and timing, clock timing and output behavior require separate evidence.
