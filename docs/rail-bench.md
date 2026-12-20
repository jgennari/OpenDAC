# One-shot GPIO1.4 supply experiment

> The separate analog and amp build commands below are historical. [Active builds](build-map.md)

The owner accepted the risk of a bounded, unloaded experiment on HW 1.0.0. The [production rail policy](rails-policy.md) stays in place. This separate bench image assumes GPIO1.4 controls an external supply based on [stock startup](stock-rails.md) and the [2066 photo](board-evidence.md#owner-photos-and-negative-supply-candidate). It has no rail voltage or impedance feedback. A successful result establishes only digital behavior. The test cannot detect a disconnected supply, a wrong voltage or a short transient.

## Boundaries

- Use the same single USB Nano with headphones, speakers and other loads disconnected. Close other HID clients. A high-impedance capture at the jack can reveal transients but cannot measure VCP_FILT±.
- Installation boots the existing muted digital self-test. Only the separate opcode 08 with command 1 and exact token `EchoLab Rail` requests the experiment. It is accepted once per boot from a clean startup before ordinary muted runs. Both successful and failed attempts consume the opportunity. The host must never automatically retry a missing reply.
- With GPIO1.4 low and GPIO2.2 high, check codec identity, reset state and manual mute readback. Stage Class H 1F and low gain 10 with power FE and PCM control AB. Keep the headphone stage down. No I²S samples are sent during this command.
- Raise GPIO1.4 once, verify the pads, repeat and verify the mode write and read back FE/AB/1F/10. Drop GPIO1.4 before GPIO2.2, then release both. This differs from the recorded stock USB exit, which dropped GPIO2.2 first. Keeping the codec awake during supply removal avoids intentionally resetting it while the external drive might still be present. The final interval is open-loop. The [Cirrus sequence](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=36) assumes high impedance before mode exit. No explicit mode-clear write is issued.
- Firmware handles ordinary bus or readback failures locally. A core hang, loss of board power or reset can interrupt cleanup. On failure or communication loss, stop and inspect status. Avoid retrying, flashing or resetting into an ambiguous electrical state.

## Commands

`./scripts/deploy.sh check-rail` performs offline build, emulation and packaging. `./scripts/deploy.sh install-rail` also updates the primary with full slot verification and checks boot health. Neither sends the one-shot command.

`target/debug/echolab-sim --live-rail-status` reads the state. Only `--live-rail-once` requests the transition. The reply echoes the sequence with opcode 88 hex, state and error. States are 0 idle, 1 queued, 2 running, 4 completed and 5 failed. For an ambiguous timeout use status only. A reset clears this RAM latch.

## Owner Nano result, 2026-12-17

With the jack empty, a single host Start returned state 4, error 0. A separate status read returned the same result. Live uptime advanced from 10757 to 12384 ms, with DAC ID 43 13 10, checksum 29c66f8a and flags zero before and after. These host timestamps include the follow-up delay. They do not measure the GPIO pulse.

Completion requires firmware to observe both pins high with the register checks passing, then GPIO1.4 low while GPIO2.2 remains high, then both pads low and latches and directions released. The minimum NOP counts between mode readback and rise, rise and active check, and fall and GPIO2.2 release are 524288, 1048576 and 1048576. At nominal 48 MHz these correspond to 10.92, 21.85 and 21.85 ms. The power register remained FE on readback, with no headphone power writes. No physical scope data was collected on this attempt.

Primary SHA-256 `43da494e14ba55997cb9681b4ba985af52312101dcfd9298326966b1c451bef4`, 29900 RX bytes. The stock secondary was unchanged. Local evidence is in `target/install-rail.log` and `target/deploy/slots-5qcwjujj/rail.log`. The emulator also checked rejection of malformed and duplicate starts and cleanup after a failed high-pad sample.

## Separate muted headphone experiment

`live-amp` is a separate opt-in bench build with no ordinary sustained playback, wake snapshot or supply-only command. Installation (`./scripts/deploy.sh install-amp`) checks boot and slot readbacks only. Use `check-amp` for offline emulation. On the high-impedance scope bench, `--live-amp-status` reads the latch and `--live-amp-once` requests one unloaded cycle via opcode 09 and token `EchoLab Amps`. The host waits 750 ms after queue acknowledgment before polling. Execution and shutdown are autonomous and synchronous. USB can be temporarily busy. The wrapping timer may undercount elapsed time during a long operation.

The firmware repeats the supply prefix, waits another 15000 delay blocks (80 ms of NOPs at nominal 48 MHz), rechecks both pins, configures the receiver and starts I²S with only zero words. It checks both volumes at 78, mute AB, low gain 10, Class H 1F, power B6 and clock status before the guarded A6 request. It allows 12 ms nominal for headphone startup and restores the temporary settings. Shutdown holds mute for at least 150 ms nominal, discards stale PDN_DONE and requires a clean baseline, requests B6, waits at least 8 ms nominal and looks for a new PDN_DONE before F6. Vendor register 080046 returns to 20. The receiver returns to FE before the pin cleanup. [Cirrus power-down sequence](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=67)

After a possible A6 write an error triggers bounded best-effort shutdown. A TX fault can lead to bus access without FIFO service. A persistent bus fault can prevent confirmation of power-down. The pins are still released on return. This trades the risk of a shutdown with unknown codec state against leaving the supply enabled indefinitely. The board has no verified independent output isolation in this test. This exception applies only to the owner's unloaded bench experiment.

### First physical amplifier run

HW 1.0.0, 2026-12-17, primary `f522ab76a5c7e553de48eb65c0aa1c3f131c03199e629c8d54ed735864335477`. The single unloaded Start and follow-up status both returned **state 5, error 41**. That code was reachable only in shutdown, after the acknowledged A6 write, power and mute readbacks, startup wait and clock and receiver checks. It covered multiple readback, interrupt and timeout checks. The failing step and emergency shutdown result cannot be recovered from that image. The GPIO cleanup check did not report an error. Live remained responsive with clear health flags. The scope did not trigger at 500 mV and the owner subsequently reported a stable near-zero baseline. There is no transient capture. No unmuted audio was requested. See `target/install-amp.log` and `target/deploy/slots-u1g6u0xo/amp.log`.

### Detailed shutdown codes

The follow-up build reserves 41 for the earlier image. Byte 6 of the failed amp reply carries the triggering register byte for the following codes. The host reports it as `observed` in decimal. Bit 7 of the error marks an additional receiver cleanup failure when preserving a primary error. Strip it before looking up the base code. GPIO cleanup failure 9 still takes precedence. An acknowledged codec write or clear digital status gives no physical isolation guarantee.

| Base code | Failed check |
| --- | --- |
| 42, 43 | Mute AB or interrupt mask E6 write readback |
| 44, 45 | Clock fault during status discard or baseline |
| 46 | PDN_DONE already set on second baseline sample |
| 47, 48 | Lost mute AB or power A6 before power-down |
| 49 | Power B6 readback immediately after request |
| 50 | Clock fault while polling PDN_DONE |
| 51 | No completion after 101 status reads |
| 52, 53, 54 | B6 after completion, F6 after ASP shutdown, or mask restoration E7 |

The ARM emulator exercises normal completion, an injected post-power receiver fault, stale PDN_DONE with successful emergency cleanup, and permanent missing PDN_DONE across both the normal and emergency polls. The last case must yield 179, omit unconfirmed F6, pad, source and FE writes, and still attempt pin cleanup. See [the verifier](../board/hello/live_amp_verify.py).

### Second physical amplifier run

After the owner confirmed a stable near-zero baseline and authorized one further muted cycle, the detailed build ran once with a continuously running scope. It returned **state 5, error 179, observed 16**. A status-only follow-up agreed. The owner saw no visible excursion. There is no calibrated trace or numerical transient limit. No tone was attempted.

- Base code 51 means the firmware verified A6 with both mutes set, read back E6 on the interrupt mask, saw a clear PDN_DONE baseline, requested and read back B6, waited the guard and exhausted 101 status reads without seeing bit 0. Only the last normal read is retained. It was 0x10 (XTAL ready). A requested PDN_HP bit and a completed internal transition are distinct. [Cirrus §7.6.1](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=134)
- Bit 7 means receiver cleanup also failed verification. The emergency path attempted shutdown. Its individual samples were not saved, so this result cannot distinguish a second timeout from a cleanup transfer or readback failure. The normal F6/FE sequence did not complete. GPIO release checks passed. Pin levels alone cannot prove internal power-down or high impedance.
- Live uptime advanced from 24993 to 26691 ms. The boot DAC ID, framebuffer checksum and zero health flags persisted. Health reports the startup proof and cannot clear or supersede the amp fault. That build latched the failure until reset. Do not retry or unmute. The production isolation and supply checks remain unresolved.

Primary SHA-256 `33716eab2a44a15836f38a46cfb2de6066d2c177b7ae5ad1574f4ee3e58fd305`, 30636 RX bytes, emulated stack watermark 2980/4096. Both installs verified the unchanged stock secondary. Local evidence is in `target/install-amp-detail.log` and `target/deploy/slots-n8_3zbj8/amp.log`.

The [stock exit record](usb-capture.md#hw-100-status-result) also samples 0x10, but takes only two samples around a different sequence. It cannot establish whether stock sees a completion event. The next discriminating evidence would be a synchronized passive stock capture of the power write, mask, status reads, clock activity, RESET and external supply removal, or a vendor explanation of PDN_DONE under this external supply configuration. Preserve the pin-mapping work in [board evidence](board-evidence.md). A quiet jack does not justify ignoring the timeout.

### Shutdown comparison and late completion replay

The active stock 1.6.0 player-to-USB path has **no PDN_DONE test**. The two 0x10 samples in the [saved exit](usb-capture.md#hw-100-status-result) came from added instrumentation. The first preceded the HP request. The second followed the write to the read-only status address. There was no sample in between. The evidence cannot show whether stock received completion.

| Phase | Stock M33+2f9a → M0+3e5e | Live amp experiment |
| --- | --- | --- |
| Before HP down | M0+3e64 writes mask 00 | Pop-free setup, PCM mute AB, nominal 150 ms minimum, mask E6 and clear baseline |
| Request | M0+3e6c writes full byte 10 | A6 → B6 changes only PDN_HP and verifies readback |
| Status | M0+3e76 writes FF to F0000, no read or delay in this helper | Guard, then up to 101 status reads while feeding zero PCM |
| ASP shutdown | M0+3e82 writes 40, which also clears PDN_HP if accepted | F6 only after completion and B6 verification |
| Later operations | M33+2fa2 dispatches stream stop. The conditional wait at M33+1d2c checks DMA channel 5. GPIO2.2 fell before GPIO1.4 in the recorded exit. | TX remains active during the normal poll. GPIO1.4 falls first after the attempt. |

The difference between 10 and B6 is A6. Stock also requests power for XSP, DSDIF, PLL and CLKOUT by clearing their power-down bits. No single extra control has been established as the cause. The later GPIO order cannot explain a timeout that already happened. The [Cirrus interrupt description](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=57) says mask bits control INT assertion and status events latch until read and cleared. Neither the mask difference nor a missed short pulse during the guard is a strong explanation. There is no competing Status 1 reader in this routine. [Cirrus §4.1](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=30) requires completion before powering down ASP.

**Recovery defect reproduced offline.** In the exact installed ELF, emergency shutdown following timeout waited through a second mute interval, discarded a Status 1 sample, established a second baseline and wrote B6 again. An event arriving after the last normal poll could be consumed by that discarded read. A second B6 does not produce a new 0→1 transition on PDN_HP. Two synthetic histories on the archived image produced the identical physical result (5, 179, 0x10), one with no completion and one with 0x11 on the discarded read. This explains a diagnostic ambiguity after timeout. It does not explain the initial timeout or establish a late event on hardware.

The revised source preserves the original verified B6 request on timeout and checks the first recovery sample for completion. It keeps the secondary wait with TX service. A late event with verified B6, F6 and subsequent cleanup leaves the original failure latched as (5, 51, 0x10). No completion still gives (5, 179, 0x10). Other cleanup failures can still set bit 7. No automatic retry or unmute follows either result. The [third physical run](#third-physical-amplifier-run) used this revision.

Reproduce offline from the repository root. The final command uses the local copy of the installed ELF (SHA-256 `7e725a0882ecceffd0975ef6791e6ef47122e05ec9e2e860f488e8229e51f830`).

```sh
./scripts/compare-codec.sh --matrix
./scripts/live-rx-verify.sh --amp
target/board-venv/bin/python -B board/hello/live_amp_verify.py --legacy-timeout \
  target/deploy/slots-n8_3zbj8/amp.elf \
  target/live-amp-verify/release/menu target/live-amp-verify/release/hello
```

For a future instrumented capture, retain the first and last status, the timestamp of any late event and ASP Status 2 before stopping TX. Verify clock activity and external supply behavior during the request. The last 0x10 alone cannot verify continuous LRCK or BCLK. A future comparison should distinguish onset of the event from how a driver handles it.

### Third physical amplifier run

On HW 1.0.0, 2026-12-17, the revised recovery logic ran once with the scope attached. Both the command result and a separate status query returned state 5, error 179, observed 0x10. The owner missed the capture. There is no waveform evidence from this attempt. Live remained responsive with startup flags zero and uptime advancing from 21949 to 23738 ms.

The normal 101 reads again found no completion. Preserving late events did not produce verified cleanup. This rules out the old discarded read as the sole explanation for this run. A failed emergency transfer, power readback or subsequent cleanup could still conceal a late event. The 0x10 byte is the last normal poll, not a summary of the subsequent recovery reads.

Primary SHA-256 `76b91b6a49289a833eee6432b74db76a8e386b19fce94b19f6d5931eae224010`, 30668 RX bytes. Both slots verified, stock secondary unchanged. Local evidence is in `target/install-amp-late.log` and `target/deploy/slots-llk8ty6k/`.

### Fourth physical amplifier run

The owner requested a repeat to capture the jack. Both slots matched the third run byte for byte on readback. No flash writes were made. The first Loader reset returned to Loader and the second restored Live with the test idle. After the owner confirmed continuous recording, one Start and a separate status read each returned **state 5, error 179, observed 0x10**. Live reported uptime 17058 ms, startup DAC ID 43 13 10 and flags zero. The owner observed no visible change. No calibrated peak or DC limit was recorded. The diagnostic remains latched. Local evidence is in `target/amp-repeat-reset.log` and `target/deploy/repeat-7sjaka2i/amp.log`.

Both revised runs reproduced the normal timeout and unverified cleanup. Before considering more cycles, separate recovery poll outcomes, B6 and F6 verification and final receiver cleanup in telemetry. A single error bit cannot distinguish these cases. No tone was attempted.

### Recovery telemetry

For a failed op09 with emergency shutdown, byte 7 of the reply identifies the new record. The original error and observed byte remain unchanged. Old images, idle, queued and completed replies carry zeros in this region. Status queries read the retained record without waking the DAC. The diagnostic makes one additional read of Interrupt Status 2 after the recovery poll. If the baseline fails and polling is skipped, both Status 2 fields stay zero. It never retries Start.

| Reply byte | Meaning |
| --- | --- |
| 7 | Recovery record version 1 |
| 8 | Outcome in the table below |
| 9 | Successful Status 1 samples in the recovery poll only, up to 101 |
| 10–12 | First sample, last sample and bitwise OR of all recovery samples |
| 13–14 | Power register readbacks for B6 and F6, when reached and readable |
| 15 | Receiver cleanup code, 0 or 26 |
| 16–17 | Status 2 sample and read-failure flag |

| Outcome | Interpretation |
| --- | --- |
| 1 | Recovery baseline failed |
| 2 | No completion in the recovery window |
| 3, 4 | Status 1 read error or clock fault |
| 5, 6 | B6 read error or mismatch |
| 7, 8 | F6 read error or mismatch |
| 9 | F6 readback confirmed |

Use the count and outcome to distinguish missing samples from observed zeros. Receiver cleanup code 26 includes the case where F6 could not be confirmed and the firmware deliberately skipped pad, source and FE writes. It does not necessarily indicate another bus fault. The Status 2 sample is diagnostic and does not change the decision to proceed with cleanup. Bits 7 through 3 indicate ASP overload, frame error, late frame, early frame and missing LRCK respectively. An all-clear byte is not a measurement of the physical clocks. [Cirrus §§7.6.1–2](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=134)

### Fifth physical amplifier run

On 2026-12-17 the HW 1.0.0 Nano ran one unloaded cycle with continuous scope recording. The owner observed no visible change. Both the command response and a status-only query reported the same retained result. Live remained responsive with startup ID 43 13 10 and clear startup flags. The failure stays latched. No tone was attempted.

| Evidence | Result |
| --- | --- |
| Primary failure | 179 = timeout 51 with cleanup bit 7. Normal poll exhausted 101 reads. Final Status 1 was 0x10. |
| Recovery version 1 | Result 2, another 101 successful status samples. First, last and bitwise OR were all 0x10. No sample contained PDN_DONE or an XTAL or PLL error. |
| ASP status | Status 2 read succeeded, value 0. No interface fault was reported at the end of recovery. |
| Power checks | B6 had already been acknowledged and verified before normal polling. Both *recovery* power fields are unavailable. Firmware skipped the B6 recheck and the F6 write because completion never arrived. |
| Receiver cleanup | Code 26 follows directly from the unconfirmed ASP power-down. It supplies no evidence of a separate transfer failure. The diagnostic still attempted mask restoration, mute verification and GPIO release. |

The old discarded status read, a late power readback mismatch and a failed Status 2 read cannot account for this result. The firmware never observed completion during either window. It cannot tell whether a later event occurred after polling stopped. The recovery OR does not prove every sample was 0x10. Zero samples would produce the same aggregate.

At the assumed 48 MHz, the programmed waits and I²C bit delays alone account for over 490 ms from the verified B6 request through the last recovery read. The lower-bound calculation uses 1500 guard blocks, 28125 recovery blocks, 200 intervals of 188 blocks and 202 reads of 63 SCL cycles with two blocks per cycle. Each block contains 256 NOPs. This is an instruction estimate, not calibrated time. The next useful discriminator is independent evidence of the external supplies and codec clocks during shutdown or vendor guidance on the completion condition. Repeating the same test at the jack cannot establish either.

The installed primary SHA-256 is `310ccc9c37d52e90d4294f2ac068b2fc4ea66ab93e08defa363c923e71910f5b`. The stock secondary matched its saved digest. Local evidence is in `target/install-amp-recovery.log` and `target/deploy/slots-5m6mrisd/{amp.log,amp.elf}`. The offline timeout case now matches this report with a clear Status 2 sample. Other cases retain nonzero Status 2 coverage.

### Clock timing and amplifier startup revision

The fifth image immediately selected the clock register for readback after switching its source. [DS1155F2 Table 3-21, note 6](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=27) requires at least 150 µs between the write STOP and the next transaction. The revised receiver waits 32 blocks of 256 NOPs (170.7 µs nominal at 48 MHz) in both directions. Only the switch to XTAL preceded the fifth timeout. The return to RCO was skipped on that fault.

The one-shot amplifier path now applies the temporary 080032 setting before enabling ASP, per [Example 5-5](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=66). The stock sequence applies it after ASP. Both settings are restored on an early exit before TX. The emulator checks both clock gaps and the order of the power writes. These changes test the combined documented sequence. A successful cycle alone cannot attribute the result to one change.

Recovery no longer retries a failed Status 1 transfer. A failed STOP could otherwise consume a sticky bit and replace the failure with the next sample. On a second timeout the firmware captures one further power readback in byte 13 while still servicing silent TX. A value of B6 shows the request persisted. Zero is inconclusive because the field also stays zero on read failure. Timeout still latches failure and forbids F6.

The [Echo Mini field report](https://github.com/berettavexee/echo-mini-newfw/blob/b9791782679c6eed6b7c1a6ddbb3d9e072e6c8aa/ETUDE.md#L3723-L3725) describes the same B6 and Status 1 value 10 after polling for up to one second with I²S running or stopped. Its fixed-delay workaround is evidence from different hardware. [Cirrus §4.1](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=30) requires completion before ASP shutdown. The Nano diagnostic keeps that check.

The verified image uses 31,028 RX bytes and touched 2,980 of 4,096 stack bytes in emulation. Primary SHA-256 `83c206cb886e1f415726ccbcc58103703ebaf58dd96ddc1e531d86224d3414ae`. The stock secondary matched its saved hash. Startup returned ID 43 13 10, flags zero and idle op09. Local artifacts are `target/install-amp-clock.log` and `target/deploy/slots-giw0df8j/amp.elf`.

### Sixth physical amplifier run

On 2026-12-17 the revised image above ran once on the HW 1.0.0 Nano. The owner saw no visible change on the jack scope. No numeric peak or offset was measured. The Start result and subsequent status query matched exactly in `target/deploy/slots-giw0df8j/amp.log`. Live remained responsive with flags zero and advancing uptime.

Both 101-sample windows timed out. Recovery returned outcome 2, Status 1 first/last/OR 0x10, Status 2 read successfully as zero, and **power 0xB6 after the last poll**. This matches the initial readback after the shutdown write. It rules out a request that was still cleared at the final sample. It cannot establish the physical state of the amplifier between samples or after the request. The firmware deliberately skipped F6 and latched 179 (51 with cleanup unconfirmed, receiver code 26). There was no retry or tone.

### Question for Cirrus

On a CS43131 in external VCPFILT mode (Class H 0x1F, HP control 0x10), should PDN_DONE_INT assert if PCM manual mute stays set throughout startup and shutdown, with both channels sending zeros? We use direct 22.5792 MHz XTAL selection, 48 kHz stereo ASP slave, 32-bit slots, PCM control 0xAB, and levels 0x78. External rail voltages have yet to be measured.

We followed DS1155F2 Example 5-5 and §5.8.1, including 0x080046 = 0x21, the 150 ms mute guard, mask 1 = 0xE6 and a clear completion baseline. ASP clocks are requested throughout. Power reads 0xA6 before shutdown and 0xB6 both immediately after the request and after two polling windows. No PDN_DONE was seen in 202 reads. Status 1 ended at 0x10 and Status 2 at zero. We withheld the 0xF6 write per §4.1.

A subsequent test reproduced this timeout after a 250 ms nominal PCM burst with manual mute cleared, visible jack activity and verified remute. Is there a silicon revision dependency, additional prerequisite or erratum? If completion can be absent in this mode, what supported observation or sequence permits shutting down ASP and external supplies?

### One-shot scope tone

This separate owner-authorized experiment accepts the unresolved shutdown risk on the unloaded Nano. Stock 1.6.0 enters USB without polling for PDN_DONE. The six muted trials did not establish analog shutdown. Normal firmware and the muted op09 image cannot request this tone. Keep headphones, speakers and other loads disconnected. Use only the existing high-impedance scope connection. The software cannot measure the external supplies or guarantee isolation on reset, a hang or a failed bus.

`./scripts/deploy.sh check-tone` builds and emulates offline. `install-tone` also installs and verifies both slots, with only the muted digital proof at boot. `target/debug/echolab-sim --live-tone-status` queries the latch. Only `--live-tone-once` sends Start (opcode 0x0A, command 1, token `EchoLab 18dB` for the current two-second image, `EchoLab 2sec` for the archived −30 dB two-second image, `EchoLab Tone` for the archived 250 ms image). Wait for the operator's recording cue. If a response is missing, use status only. Never retry Start.

The image uses the revised clock and amplifier sequence. After muted A6 it sets and reads back 0x24 on both channels (−18 dB, previously 0x3C for −30 dB), checks low gain, external mode, power, manual mute, XTAL and receiver status, then requests stock PCM control AC. Only a verified AC permits the burst. The stereo words are identical, so this test cannot distinguish swapped channels. The 48-sample period repeats for 96,000 frames (12,000 in the first trial) at nominal 48 kHz with 512-frame linear fades and peak 2^29 in signed 32-bit slots. At 1 V RMS full scale the ideal steady output is 31.5 mV RMS or 89.0 mV peak-to-peak (previously 7.9 mV RMS or 22.4 mV peak-to-peak). See [Cirrus §§7.5.1–5](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=127).

The normal path queues at least 16 silent stereo frames, requests AB, checks mute and ASP status and restores 0x78 levels. An error during unmute or the bounded TX loop also triggers a best-effort immediate mute followed by emergency shutdown. The original completion requirement remains in force. A timeout with error 179 still means unverified shutdown. It can follow a completed tone. Judge the waveform separately using the [scope procedure](measure-tone.md).

### First independent scope burst

On 2026-12-17 the owner authorized one live-tone trial on the HW 1.0.0 Nano with only the high-impedance scope on the jack. The owner saw a burst and return to baseline. The capture establishes a response at the connector. Channel, shape, frequency, amplitude, duration, transients and residual DC remain unmeasured. The programmed values above are targets.

The device reached the normal shutdown poll. This path requires successful AC readback, completed stereo FIFO feed and zero tail, verified AB remute, clear receiver status, restored levels, and a verified B6 request. The same error 179 recurred. The recovery window had 101 reads with first, last and OR 0x10, clear Status 2 and final B6. F6 was withheld. The retained record matched twice and Live uptime advanced from 15336 to 29320 ms with flags zero. No retry. This rules out continuous manual mute or an all-zero TX stream as necessary conditions for the observed timeout. A quiet jack does not establish internal power-down.

Primary SHA-256 `0f8c1b9873ad41d3b0bc17fd37873ef9fed73db9ef9f471dcf6d2d672aa11ef1`, verified stock secondary. Local evidence in `target/install-tone.log` and `target/deploy/slots-tfyd48da/{tone.elf,tone.log}`. The offline emulator checked every stereo sample, the silent tail, failed unmute readback, duplicate rejection and timeout behavior. RX 31820 bytes, stack watermark 2972 of 4096 bytes.

### Two-second scope trial

On 2026-12-17 the owner authorized one 96,000-frame burst on the same Nano. The target frequency, gain, fades and shutdown sequence were unchanged. The new host waits 3.5 seconds before the first status poll. The emulator verified both stereo words for every frame, a silent tail, rejection of the earlier token and remute on an unconfirmed unmute. All 17 host hardware protocol tests passed.

The Start response and subsequent status read matched. The normal path completed the FIFO feed and verified remute before shutdown timed out with error 179. The recovery window returned 101 samples with first, last and OR 0x10, clear Status 2 and final B6. F6 was withheld. Live responded with ID 43 13 10 and flags zero. No retry.

Verified primary SHA-256 `056effe7e4f08b100e8e215691ad743fc374992b5e8f189913e0e45551410475`. Stock secondary unchanged. Local evidence in `target/install-tone-2s.log` and `target/deploy/slots-t4639p2j/{tone.elf,tone.log}`.

At the owner's request the Nano rebooted through Loader without a firmware rewrite. After clean startup, idle status and a fresh recording cue, the owner observed a steady burst and return to baseline on the second two-second trial. No quantitative scope readings or channel identification were supplied. The retained shutdown result matched the first two-second run exactly. Live uptime advanced from 14612 to 23807 ms with clear flags. The fault remains latched. See `target/deploy/slots-t4639p2j/tone-repeat.log`.

### Higher-level scope trial

After the owner reported idle triggering at +7 mV, one authorized two-second test used −18 dB on each PCM channel with unchanged low analog gain, 512-frame fades and 1 kHz stimulus. The scope was armed at +25 mV and 20 mV/div. The earlier token was rejected in emulation. The 17 host protocol tests passed.

The firmware reached the shutdown poll after verified remute and level restoration. Start and status reported error 179, recovery count 101 with first, last and OR 0x10, Status 2 zero and final B6. F6 stayed withheld. No repeat. Verified primary SHA-256 `4c7a873a6bb9955521ffac657e115757db9e5667c356021ca938b50a8fdb81a9`, stock secondary unchanged. Local records in `target/install-tone-18db.log` and `target/deploy/slots-rydsexfr/{tone.elf,tone.log}`.

The owner requested one repeat after a Loader reboot without reflashing. Startup was clean and the latch idle. After a new scope cue the repeat reached remute and returned the same shutdown fault. Live was responsive with flags zero. See `target/deploy/slots-rydsexfr/tone-repeat.log`.

### Capture A scope readings

The owner supplied a CH1 photograph after the higher-level repeat. The scope displayed 1.001 kHz, 31.5 mV RMS, 92 mV peak-to-peak, +46 and −46 mV extrema and a −88 µV average. DC coupling, 1×, 200 µs/div, 25 MS/s, 14-bit acquisition, BW 165K and Normal trigger with HF2 were visible. The vertical scale label is cropped. Five horizontal divisions per cycle agree with 1 kHz. The trace is smooth with no obvious clipping. The RMS reading matches the 31.5 mV prediction to displayed precision. Peak-to-peak is about 3% above the ideal 89 mV.

The photo covers about 2 ms on one scope input. It does not establish left/right identity, distortion, idle DC, startup or shutdown transients, or internal power-down. The trace spans about 1.8 vertical divisions, consistent with 50 mV/div at the displayed 92 mV peak-to-peak. Confirm the actual scale before using grid height for amplitude.

### Capture B scope trial

After a Loader reboot and clean idle check, the owner confirmed a rolling high-impedance scope capture at 500 ms/div. One two-second tone was sent at −18 dB. Firmware confirmed remute before the same shutdown timeout. Start and status agreed on error 179, recovery count 101, first/last/OR 0x10, clear Status 2 and final B6. F6 stayed withheld. Live responded with flags zero. Local log in `target/deploy/slots-rydsexfr/capture-b.log`. The owner saw no obvious spikes during the live sweep. The burst crossed a screen boundary and only the second screen was captured. The complete onset and shutdown remain unverified.

### Capture B full burst

The repeat photograph shows CH1 at 1 s/div, 100 mV/div, DC, 1×, 20 MHz bandwidth, 5 kSa/s and 8-bit acquisition. About five seconds of baseline precede a roughly two-division burst. The envelope is steady and about one vertical division tall, broadly consistent with Capture A. The trace returns to the same visible baseline for over two seconds. Neither edge shows an obvious excursion beyond the tone envelope. At 200 µs per sample and this display scale, short spikes, the precise fade shape and small DC shifts remain unresolved.

The repeat log `target/deploy/slots-rydsexfr/capture-b-repeat.log` confirms remute followed by error 179, recovery timeout with final B6, Status 2 clear and no F6 write. The observed return to baseline on CH1 does not establish amplifier shutdown or the state of the other channel.
