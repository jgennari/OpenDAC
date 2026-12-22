# v0.5.2 local review

## Visual fixes

The later Nano gesture revision replaces STOP with BACK in both music hold previews. The original study frames remain fixtures for the standalone layout. The linked Nano test compares the updated preview with the library Back label.

The [interface study](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/) supplies a working 128 × 32 renderer in [app.js](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/app.js). Use its proposal frames. The left column shows v0.5.0. The [v0.5.1 plan](interface-v051.md) covered behavior and legibility but left several pixel decisions open. Our [renderer](../../src/ui/display.rs) and [frame tests](../../sim/tests/nano_endurance.rs) can agree with each other while diverging from the proposal.

### First pass — five supplied frames

| Reference | Current gap | Update and check |
| --- | --- | --- |
| Home → Player | PLAYER and its subtitle use the same scale. A full-width rule separates the heading from the card. | Use the study’s five-pixel caption font for OPENDAC and the subtitle. Run the rule between heading and pager at y=2. Use a 5×5 selected square and short dashes. Double the caption font for PLAYER at (24,9), place the subtitle at (24,24), align the large note and right chevron. Apply to all Home and Library cards, including the album disc. |
| Albums → Late Trains | The dotted divider and unpadded count change the proportions. | Fit the parent, inline rule and right-aligned 02/04 into five pixels. Omit unknown totals. Match the record glyph and nine-pixel highlight with one-pixel corner cutouts. Keep three rows and x=13 text. |
| Late Trains → Midnight Train | The note and lettering differ from the study. The highlighted row has square corners. | Use the study’s seven-pixel body glyphs, note and spacing. Verify 02/12 with Midnight Train centered. Keep the single-row viewport shift, visible version suffixes and smooth pan. Check top and bottom focus too. |
| After the Last Ferry selected while Midnight Train plays | The small active symbol is hard to distinguish. Progress occupies a second line below the heading. | Show 03/12, keep the full play glyph on Midnight Train and invert only After the Last Ferry. Put the playhead in the header rule. Check pause, offscreen playback and return to the queue. |
| STOP hold over Now Playing | Four thin ticks appear at the far right. Two continuous meter strips compete with the timeline. | Replace only the top seven pixels with a small STOP caption and ten segments starting at x=47, with unfilled dashes and filled blocks. Keep Joy Bell, stacked meters, playhead, 1:05, FLAC 16 and 3:32 visible. Check release before 550 ms and one stop at the threshold. |

### Remaining states in the study

- **Now Playing.** Move play/pause from the artist line to (2,0). Start the title at x=13 and the compact artist at (13,10). Stack the [real PCM peaks](052-meters.md) as two 12-segment rows at x=91, y=9 and 13. Hide on pause. Give the timeline a distinct thumb at y=20, with a dotted track for unknown duration. Center the smaller format between larger clocks.
- **Volume.** Replace the artist and meters together. Right-align the value, show MAX 50% for a 50% cap and use a mute icon at zero. Preserve the absolute bar, cap tick, clocks and 1.2-second restoration.
- **Shared controls.** Reuse the hold strip for Back and Cancel. Compare Sine Tone’s large frequency, small step and rocker hint, missing-card and retry notices with no unavailable chevron, and USB File’s eject-then-hold instructions. Keep the real device’s recovery semantics.
- **Acceptance.** Freeze the study and simulator at identical metadata, focus, progress, peak values and hold time. Save paired one-bit frames for all five cases plus normal playback, pause, volume and recovery. Review at native size and integer zoom, compare changed pixels and document deliberate deviations before accepting new test images. Check motion, legibility and uninterrupted playback separately on the Nano.

## FLAC compatibility

The original 44.1 kHz, stereo 24-bit Shrike passed reference FLAC verification. On the Nano, direct selection, switching tracks and rocker navigation all failed with fault 21 at 10,560 credited frames. The linked simulator reproduced it using the source share copy. The [decoder](../../board/src/flac.rs) completed 16,384 frames before the fifth FLAC frame requested linear predictors of orders 30 and 29. The previous decoder limited predictors to order 12. Buffering explains why credited playback and decoded frame counts differ.

- Support legal predictor orders through 32. Review coefficient storage, warm-up samples, input lookahead, arithmetic bounds, stack usage and decode time. Retain malformed input checks.
- Add synthetic high-order stereo fixtures, including order 32 and truncated input. Keep the recording private. Compare decoded PCM with a reference through EOF. A lossless order-8 re-encode already matched all 13,180,608 frames in the host decoder.
- Replay the original from stopped, via rocker and via browser during playback in the linked simulator and on the Nano. Require clean EOF, no underruns and responsive Stop with meters enabled. These are digital checks.

## Frame comparisons

Run `cargo test -p opendac --lib display::parity`. Each [reference](../../src/ui/display/reference) contains the study’s packed framebuffer, 16 bytes per row with the leftmost pixel in the high bit. Capture the outputs of `studies()` in the linked script before canvas scaling. Exclude the alternate four-row experiment. For the supplied hold screenshot also capture `holdPreview(now({levels:[9,7]}),"STOP",.62)`. The comparison counts all 4,096 bits including blank pixels. Live metadata, clock and digital peaks vary, so tests supply the study's inputs. Keep the faster local scroll cadence and check motion separately.

### Local implementation

The [cards and notices](052-cards.md) and listening renderer use the study fonts and glyphs. The host comparisons cover 18 frames, including all 11 proposal examples. Playback services DMA between layout stages and defers new layouts while SD has a pending sector. This protects full-catalog browsing during WAV playback. The [FLAC change](052-lpc.md) passed the original file through all 13,180,608 frames on the linked simulator with status 4 and zero fault or underrun. This establishes digital playback only.

### Nano digital check

On 2026-12-22 the verified local build `5e48ea0` matched all 18 host reference frames pixel for pixel. The linked selection test sampled only complete old and new frames. On HW 1.0.0 the USB framebuffer matched Player, Folders and Albums exactly. The USB mirror cannot show the physical panel during a bank switch.

With the jack empty, direct start and rocker navigation passed the previous failure point. Selecting the original Shrike while another track played reached 13,180,608 of 13,180,608 frames without a fault or underrun. The Nano advanced automatically, then accepted Stop and returned to the original Home frame via Back. No analog output was measured.
