# Split decoder on the unloaded dev Nano

HW 1.0.0, December 31, 2026. The [paired build](../development/split-board.md#integrated-measurements)
at `e1cff1a` passed both saved Loader handoffs and the four private playback
replays. The C262 Loader reported 983,040 sectors. Both complete slot
preimages matched the saved v0.2.7 primary and stock secondary. After the
primary write both full readbacks matched the candidate and unchanged
secondary. The unit returned to Live on USB power with route 2, DAC ID
`431310`, no crash and audio available. Firmware proof alone cannot
distinguish this build from other players with the same layout.

## Physical digital playback

The jack was empty. The initial 60-second operator capture observed a
48 kHz track ending at 480,000 of 480,000 frames without decoder metrics.
For the decoder run, two temporary 15-second stereo tones were written
and checked on the removable card through USB File. Both volumes were
ejected before playback. USB Control selected MP3, then automatic advance
started FLAC. A repeat 60-second capture included both endings and idle
stack queries. The same host analysis was reproduced from its private trace.

| Input | Rate | Frames credited / expected | Running worker samples |
| --- | ---: | ---: | ---: |
| MP3 | 44,100 Hz | 661,500 / 661,500 | 90 |
| FLAC | 48,000 Hz | 720,000 / 720,000 | 92 |

Across 373 samples the first fault, DMA underflow count, cleanup error and
renderer detail remained zero. The final PRF1 reported 266 µs worst decoder
poll, 4,273 µs worst SD read, 106,666 µs minimum ready audio and zero missed
deadlines. These are firmware counters for the reported session. SD01
reported MSP 0 and PSP 6,576 bytes. Zero does not prove unused stack.

**Overall qualification failed.** Both endpoint health checks reported
flags 2 because the torn-down unit lacked a healthy OLED. The DAC answered,
power remained running and unblocked, and the crash record was empty.
The USB framebuffer was usable. Frame counts do not prove sample identity
or analog output. No headphones or speakers were connected.

## Battery restart and shutdown blocker

With USB attached, the operator held the wheel for shutdown. Two PWR1
queries showed stage 3 with the blocked byte set. Audio and storage had
retired, but [display standby](../firmware/power.md#player-shutdown-over-usb-control)
failed and firmware did not reach the battery cutoff step.

The operator unplugged USB, forced a restart with the wheel and reconnected.
A new Live instance reported uptime 15,303 ms, one supply edge, a valid
detached BAT1 sample (raw 868, age 2,356 ms), the same proof, idle player,
PWR1 Running unblocked and an empty crash record. This supports startup
while detached. A forced restart can retain RAM. It does not establish
a shutdown followed by a true cold boot. Repeat with a working OLED or
independent bench power control.

After USB reattachment we repeated both SD tracks on that boot. A separate
38-second capture recorded 254 samples, including 101 running worker
samples at 44.1 kHz and 99 at 48 kHz. Both tracks reached the same exact
end counts with zero faults, underflows, cleanup errors, renderer detail
or missed deadlines. The same OLED checks failed. Offline replay matched.
Playback on battery alone remains untested.

## Cleanup

Both temporary files matched their originals before removal and were
absent afterward. The host ejected the SD disk. With no external disk
remaining, a one-second wheel hold returned File to USB Control.

The C262 Loader verified both slots before rollback. After restoring
only the primary, both complete 11 MiB readbacks matched the original
backups and the installation preimages byte for byte. The v0.2.7
primary returned to Live with the original proof, DAC ID and idle status.
This verifies a responsive application return to Loader. Early boot
failure recovery remains untested.

## v0.7.1 split-only installation

The local macOS distribution at `2810ff0` passed all 18 checks, including
both saved Loader replays and two browser launches. All 24 artifact
checksums matched. The 268,616-byte ODP1 download and the private slot
each reproduced the MP3 and FLAC reference samples in Virtual Nano.
The linked sustained FLAC replay matched 10,243,548 frames. The host
suite passed after a test-only fix at `77cde43` to exercise paired slots.

The private candidate matched the earlier playback trial byte for byte.
On the same development unit the Loader verified both full slots before
and after installing the primary. The stock secondary was unchanged.
After USB reset the player returned the split startup proof and DAC ID
with idle status and no crash record. The OLED fault remained. The split
player was left installed. This run did not repeat physical playback,
demonstrate a battery cold boot or measure analog output.
