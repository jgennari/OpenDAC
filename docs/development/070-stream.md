# Echo Nano USB DAC test stream

[The standalone Swift tool](../../scripts/usb-dac-stream.swift) renders a quiet stereo test tone directly to a selected Core Audio HAL device. It generates a 997 Hz left sine and a 1009 Hz right sine at −52 dBFS peak with 5 ms fades. Each requested second contributes exactly 48,000 stereo frames.

## Build and offline checks

Use macOS 15 or later with the Swift 6 command-line tools. Run from the repository root.

```sh
mkdir -p target/070-stream
swiftc -O -warnings-as-errors scripts/usb-dac-stream.swift -o target/070-stream/usb-dac-stream
target/070-stream/usb-dac-stream --self-test
```

The self-test exercises argument boundaries, synthetic device selection, format rejection and the same render callback used for streaming. It checks both channels across split buffers, the peak level, fade endpoints, zero tail, exact frame count, scheduled duration and malformed callback data. It uses memory buffers and host clock conversion only. It makes no HAL or USB registry queries. A successful result reports 48,000 rendered frames and approximately 1,000 scheduled milliseconds.

## Supervised use

Enter **USB DAC** mode on one OpenDAC Echo Nano. For unloaded bench use, leave the audio jack empty. Run discovery on the Mac that will stream.

```sh
target/070-stream/usb-dac-stream --list
target/070-stream/usb-dac-stream --seconds 10 --uid '<copy the exact HAL UID from --list>'
```

Discovery lists HAL and USB candidates separately. When `unique_candidate` is true, copy the sole `hal_candidates[].uid` value. The streaming command checks both lists again and requires exactly one match in each. The HAL candidate must have USB transport, the exact product and manufacturer names, and the supplied UID. The physical I/O Registry candidate must have product `Echo Nano DAC`, manufacturer `OpenDAC`, VID/PID `1209:0001`, and device revision `0102` (hex). The PID is shared by OpenDAC USB modes and other pid.codes test devices, and the DAC firmware advertises no serial string. The tool treats the HAL UID as opaque and uses uniqueness and the descriptor checks together to identify the target. Rediscover if the UID changes after reconnecting. [USB device descriptor](../../board/src/bin/player/usb/personality.rs) · [VID and PID](../../src/device_protocol.rs)

Durations are whole seconds from 1 to 3600. The device must already expose a 48 kHz output through a single interleaved stereo native Float32 HAL stream. The firmware advertises 48 kHz stereo PCM16 on USB. The Float32 requirement applies to the host callback format. The tool opens the selected HAL object directly, leaves the default device, volume and formats untouched, and has no fallback route. [USB audio configuration descriptor](../../board/src/bin/player/usb/descriptors.rs)

Each invocation writes one JSON object to standard output. Exit status is 0 on success, 2 for invalid arguments and 1 for other errors. An empty or ambiguous discovery is reported by `--list` with `unique_candidate: false`. Streaming rejects either condition. Streaming also reports disconnects, unsupported formats, missing hardware timestamps and stalls.

During streaming, `frames_requested` and `frames_rendered` count stereo frames. `render_callbacks` counts callbacks that supplied tone frames. `elapsed_ms` covers the start call through stop and cleanup, while `scheduled_output_ms` spans the first through last tone frame on the HAL host clock. `first_output_after_start_ms` is present when HAL reports a first output timestamp on or after the start call. An error may include partial counts and timings, plus an `os_status` or `cleanup_os_status` when applicable.

These diagnostics measure host rendering and scheduling. USB packet contents, firmware reception and analog output require separate measurements. The implementation was compiled and exercised offline. Discovery and playback on an actual Nano remain to be verified.
