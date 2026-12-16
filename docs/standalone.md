# Standalone EchoLab feasibility · 2026-12-16

**Decision** — Pursue an independent Rust application on the existing Nano loader. Treat a flashable build as an open research question. Keep the device on its current firmware while investigating. The owner confirmed hardware 1.0.0 and software 1.6.0 from the About screen. We later [read both application slots](recovery.md) and identified differences from the downloadable release.

## Direct comparison of Nano releases

We downloaded the [official 1.6.0 ZIP](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) and [official 3.0.0 ZIP](https://fiio-firmware.fiio.net/ECHO%20NANO/ECHO%20NANO%20V3.0.0.zip) from [FiiO's release thread](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232). We inspected the IMG members offline using the [NaniteCFW container description](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/tools/rknano_fw.py). No vendor images are stored in this repo.

| Measurement | NANOV160.IMG | NANOV300.IMG |
|---|---|---|
| SHA-256 of uncompressed image | `a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730` | `5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780` |
| Image bytes | 11,534,340 | 11,534,340 |
| Module table entries | 91 | 91 |
| Module 0 execution base | 0x03050000 | 0x03050000 |
| Module 0 code bytes | 157,412 | 162,404 |
| First two module 0 words | 0x03004000, 0x030661A7 | 0x03004000, 0x0306795B |

The first words look like an initial stack pointer and Thumb reset vector. The loader handoff and RAM reservations still need independent verification. Only nine same-index nonempty code regions matched byte for byte (73–77, 80–82, 88). Reuse the container reader across versions. Recheck every code assumption.

Both images contain the English UTF-16LE strings **Screen Timeout** and **Screen Always On**. Check System Settings → Screen Settings → Screen Timeout on the player per [FiiO's FAQ](https://www.fiio.com/newsinfo/1132454.html). Strings alone cannot prove that the setting works. If blanking persists, record whether it follows a fixed delay or a wheel press.

### Reproduce the comparison

Run with Python 3 in a directory containing both extracted IMG files. This reads the two known releases only.

```python
from pathlib import Path
from hashlib import sha256
from struct import unpack_from

def inspect(path):
    b = Path(path).read_bytes()
    assert b[504:512] == b"RKnanoFW"
    base, count = unpack_from("<II", b, 512)
    print(path, len(b), sha256(b).hexdigest(), count)
    code = []
    for i in range(count):
        load, addr, size = unpack_from("<III", b, 520 + 32*i)
        start = load - base + 512
        if size:
            assert 0 <= start <= len(b) - size
        code.append(b[start:start+size])
        if i == 0:
            print(hex(addr), size, *map(hex, unpack_from("<II", code[0])))
    for label in ("Screen Timeout", "Screen Always On"):
        print(label, label.encode("utf-16le") in b)
    return code

a, b = map(inspect, ("NANOV160.IMG", "NANOV300.IMG"))
print([i for i, (x, y) in enumerate(zip(a, b)) if x and x == y])
```

## What transfers to the Nano

- **Silicon.** [FiiO](https://www.fiio.com/ECHONANO_parameters) identifies the RK NanoD. The [Rockchip datasheet](https://rockchip.fr/RKNanoD%20datasheet%20V1.8.pdf) and [technical reference manual](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf) document two Cortex-M3 cores, mailboxes, interrupts, clocks, power, GPIO, DMA and I²S. SRAM is split across system (576 KiB), calculation (384 KiB) and PMU (64 KiB) domains. Avoid assuming one contiguous heap. Confirm the chip package and actual memory available at handoff.
- **Rust.** Both cores fit [thumbv7m-none-eabi](https://doc.rust-lang.org/rustc/platform-support/thumbv7m-none-eabi.html). Start with one core, no heap and a small board-specific register layer. No ready-made NanoD Rust HAL surfaced. [Fireduino](https://github.com/T-Firefly/Fireduino-SDK) and the [MP3 SDK mirror](https://github.com/EACHAN-YIN/RKNanoD_MP3_V1.3_20161102) are reference leads. Check provenance and licenses before reusing code.
- **Standalone precedent.** [echo-mini-newfw](https://github.com/berettavexee/echo-mini-newfw) reports independent firmware and decoders on the 8 GB Mini, with an [engineering study](https://github.com/berettavexee/echo-mini-newfw/blob/HEAD/ETUDE.md) and emulator. [Gnarlyr](https://github.com/0xdoublesharp/gnarlyr) targets the full-size Echo. Study their startup, drivers and tests. Neither provides a Nano image.
- **Nano execution.** [NaniteCFW](https://github.com/maaraneasi/nanitecfw) demonstrates device-tested custom code inside stock builds. Its 1.7.0 and 3.0.0 work does not establish independent startup on 1.6.0. A modified stock build is optional as a diagnostic tool.

## Board evidence and open questions

| Area | Evidence | Next check |
|---|---|---|
| OLED | [Nano UI project](https://github.com/placeholdertex/snowsky-echo-nano-firmware-mods) and [asset editor](https://github.com/ma2-ma2/echo-nano-cfw-generator) support a 128×32 canvas, 512 bytes at one bit per pixel. | Use that geometry in simulation. Identify controller, bus and reset before selecting a driver. |
| Wheel | [3.0.0 patch notes in source](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/patches/power_idle.patch) identify rotation on GPIO2.14/15 sampled every 400 µs. | Verify against 1.6.0. Trace click separately, including any hardware power hold. Log rotations and menu transitions to distinguish dropped steps from a navigation bug. |
| Audio | One [CS43131](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf). [Linux codec driver](https://github.com/torvalds/linux/blob/master/sound/soc/codecs/cs43130.c) provides a register reference. | Establish clock source, serial audio and control buses, reset, mute and possible external amplifier. Keep output muted through startup. |
| Power | FiiO rates seven hours with display and EQ off, local MP3, high gain, volume 52 and 32 Ω load. Firmware 1.6.0 changed startup sequencing. | Identify battery sensing, rail control and charging behavior. Compare identical playback with screen off, dim and on using a test load. No battery gain has been measured here. |

No verified Nano schematic or PCB teardown surfaced. Board wiring remains the largest driver uncertainty.

## Boot and recovery decision

Working model — Boot ROM → existing loader → resident program and overlays. The [Nano gapless project](https://github.com/renatolousan/echo-nano-gapless) reports USB Loader access and two firmware slots on 2.0.0. [NaniteCFW recovery](https://github.com/maaraneasi/nanitecfw#recovery) uses a newer-dated stock build via the normal updater. Two slots do not guarantee fallback after a valid image crashes.

A [community service-tool mirror](https://github.com/BlackVllad/ECHO-Firmware-Tool) lists a Nano 1.4.0 service image. Reports include [successful recovery](https://www.reddit.com/r/FiiO/comments/1yj84c6/echo_nano_completely_dead_after_official_v300/) and [loss of USB enumeration](https://www.reddit.com/r/snowsky/comments/1ylbufq/help_pls_snowsky_echo_nano_completely_bricked/). These reports cannot establish a repeatable recovery route on this unit. A normal retail update and a service restore are separate procedures.

1. **Offline now.** Model loader handoff, reserved RAM, watchdog and core state. Build a minimal Rust entry point in an emulator with explicit assumptions and a verifiable RAM marker. Develop the 128×32 menu simulator in parallel.
2. **Before any experimental flash.** Confirm exact unit and version. Establish model-matched restore media and a recovery path that works without a running application, ideally demonstrated on a spare matching unit. Keep the loader intact. Pause device testing if this cannot be established.
3. **First board milestones.** Display a static pattern, capture wheel and click events, then validate muted audio clocks and DMA. Measure a low-level 1 kHz tone on a test load before adding noise and sweeps. WAV playback from microSD can follow once storage works.

The first useful instrument can synthesize samples without a filesystem, compressed codecs or a second-core decoder.
