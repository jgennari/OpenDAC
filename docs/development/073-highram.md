# Nano catalog and PEQ high RAM

The extension image reserves `0x0103f000..0x0105f000` for runtime data.
The catalog owns the first 122,112 bytes. The foreground PEQ library and
its auxiliary FAT state own the final 8,960 bytes. The CAL execution copy
ends below the catalog. The immutable CAL source and Core A extension
occupy the adjacent slots in the SYSRAM0 companion module. The upper 4 KiB
of HIGHRAM1 remains a guard.

A fresh foreground slot starts without an owner for either range. After
the existing startup RX and scratch proof, the slot checks the linker
bounds and admits only the settled idle Loader clock profile, accessible
PMU and GRF, powered and clocked SRAM paths, asserted CAL reset and
retired audio. The probe leaves clocks, resets and response timing as
inherited. It inverts one word at a time and checks its readback, nearby
word-address lines, the other high RAM pages and the immutable companion
pages. Page probes cover the first and last word of each catalog page.
The probe restores and verifies each word before proceeding. The guard
and CAL ranges are read-only witnesses.

Both owners can attach only after the proof succeeds. A refusal is
latched for the boot. Files can use the directory scanner and PEQ storage
requests return an unavailable error. Alias or readback failures also
block local playback because it can stage CAL in the suspect bank. A
probe refusal does not block USB Control or the existing Loader request.

The owners survive SD remounts and USB File and DAC sessions. The USB
overlay is in SYSRAM0, and checked storage retirement precedes handoff.
Native playback uses the existing verified clock and response timing
transitions. Once a native path quarantines its hardware during startup
or retirement, the slot drops its high RAM references from SYSRAM without
accessing their contents. A warm reset creates fresh owners only after
repeating the proof. Retained arena bytes never substitute for startup
initialization.

## Physical validation

Use the supervised bench procedure on an integrated, verified candidate.
Keep the audio jack empty and use one USB Control client. [Bench deployment](../deploy.md) · [Player qualification](../verification/player-qualification.md)

1. Exercise USB Loader boot, battery cold boot and warm restart. Record time
   to Home and USB Control, crash status, and PSP and MSP watermarks. After
   mounting a small card, use CAT1 to verify the ownership byte and check the
   populated count against the fixture. Repeat after a warm restart with the
   same card. [CAT1 fields](060-catproof.md)
2. Import and reopen a known PEQ file. Start and stop local playback with
   the profile enabled. Verify PCM1, PRF1 when available, CAL retirement
   and catalog ownership. Repeat at the highest supported CAL playback rate
   under concurrent browsing, then check ownership again at idle.
3. From an idle Player, enter and leave USB File and USB DAC in succession.
   Then remount, browse and reload the PEQ preset. Check that USB File can
   enumerate storage and USB DAC can stream digitally. Exercise the stock
   Loader request after retirement.
4. Exercise gate, power and alias refusals in the host fault model before any
   hardware trial. If a supervised hardware boot naturally refuses the
   handoff, record the boot path, CAT1, Files fallback, PEQ unavailable
   response and Loader entry. Keep the capture directory private.

The host model verifies the sampled address patterns and refusal ordering.
Physical bus accessibility and timing, arbitrary address decoder faults
outside the sampled patterns, and analog output remain unmeasured.
