# Nano USB modes

The `live-player` firmware offers **USB** on Home. Use the wheel to highlight a mode, then click to select it. Hold the wheel for Back or press and release Play to return to Live Control. Each change briefly disconnects the device so the host can enumerate the selected interface. Live Control is the boot default.

| Mode | Host interface | What the Nano does |
| --- | --- | --- |
| Live Control | OpenDAC Live vendor HID | Serves the Live controller, display mirror, and software Loader command. Local playback remains available. |
| USB DAC | Echo Nano DAC, USB Audio Class 1.0 | Receives stereo PCM16 at 48 kHz through an adaptive isochronous OUT endpoint. The host selects the audio output and starts playback. |
| USB File | Echo Nano File, USB Mass Storage | Exposes the microSD as one read-only disk. Reads are passed to the SD controller as sector reads. |

Selecting DAC or File releases the local player and closes its SD session. The DAC waits for an active streaming alternate setting and buffered host PCM before opening the output. On entry, USB DAC inherits the current player gain, including any reduction from Volume Limit. It uses the same guarded DAC startup and mute sequence. Initial host packets can be dropped while the codec powers up. The stereo queue compensates for small differences between the USB and I²S clocks. Stopping the stream, suspension, cable removal or leaving the mode silences output. Leaving File disconnects the USB disk and releases the SD controller. Eject the volume on the host before leaving File or removing the card. If the Nano shows an error after starting without a card, insert one and re-enter File to open it.

Loader recovery is still available through the Live Control command and the Nano's physical Loader entry. The alternate modes use USB class requests and must be exited before sending the Live command. See [Loader return and recovery](usb-loader-return.md).

![USB menu, mode choices, hardware status examples and local previews](screens/usb-modes.png)

## Verification

The host tests cover descriptor lengths, PCM queue behavior and SCSI command parsing. The linked ARM replay exercises Live-to-DAC re-enumeration, UAC alternate settings, stereo USB PCM in the I²S slots, codec remute, SD block transfer through BOT, write protection, BOT reset recovery, and physical return to Live. The model substitutes for the Nano PHY, codec and SD hardware. Physical host enumeration, audio timing and host OS interoperability remain unverified.

```sh
cargo test --offline --locked -p echolab-board \
    --features live-player --test usb_personalities
target/board-venv/bin/python -B board/hello/live_usb_modes_verify.py /path/to/menu.elf
```

The DAC interface follows [USB Audio Class 1.0](https://www.usb.org/sites/default/files/audio10.pdf). The polled DWC2 OUT recovery follows the global OUT NAK and endpoint disable sequence documented in the [Linux DWC2 peripheral driver](https://kernel.googlesource.com/pub/scm/linux/kernel/git/bpf/bpf/+/d1f854ac240ea3928a99294390048e9b2aa6fa0e/drivers/usb/dwc2/gadget.c).
