import CoreAudio
import Foundation
import IOKit
import Synchronization

private let product = "Echo Nano DAC"
private let manufacturer = "OpenDAC"
private let vendorID = 0x1209
private let productID = 0x0001
private let revision = 0x0102
private let rate = 48_000
private let peakDBFS = -52.0
private let usage = "usb-dac-stream --list | --self-test | --seconds N --uid DEVICE_UID"

private struct Failure: Error {
    let code: String
    let message: String
    let status: OSStatus?

    init(_ code: String, _ message: String, _ status: OSStatus? = nil) {
        self.code = code
        self.message = message
        self.status = status
    }
}

private enum Command {
    case list, selfTest, stream(Int, String)

    init(_ args: [String]) throws {
        switch args {
        case ["--list"]: self = .list
        case ["--self-test"]: self = .selfTest
        default:
            guard args.count == 4 else { throw Failure("usage", usage) }
            var duration: Int?
            var uid: String?
            for index in [0, 2] {
                let value = args[index + 1]
                switch args[index] {
                case "--seconds":
                    guard !value.isEmpty, value.utf8.allSatisfy({ (48...57).contains($0) }),
                          let seconds = Int(value), (1...3600).contains(seconds)
                    else { throw Failure("usage", "--seconds must be an integer from 1 through 3600") }
                    duration = seconds
                case "--uid":
                    guard !value.isEmpty, !value.hasPrefix("--") else {
                        throw Failure("usage", "--uid requires a Core Audio device UID")
                    }
                    uid = value
                default: throw Failure("usage", usage)
                }
            }
            guard let duration, let uid else { throw Failure("usage", usage) }
            self = .stream(duration, uid)
        }
    }
}

private func propertyAddress(
    _ selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal
) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
}

private func checkHAL(_ status: OSStatus, _ operation: String) throws {
    guard status == noErr else { throw Failure("core_audio", operation, status) }
}

private func readProperty<T>(
    _ object: AudioObjectID, _ address: AudioObjectPropertyAddress, into value: inout T
) throws {
    var address = address
    let expected = UInt32(MemoryLayout<T>.size)
    var size = expected
    let status = withUnsafeMutableBytes(of: &value) { bytes in
        AudioObjectGetPropertyData(object, &address, 0, nil, &size, bytes.baseAddress!)
    }
    try checkHAL(status, "Read HAL property \(address.mSelector) on object \(object)")
    guard size == expected else { throw Failure("unsupported_format", "Unexpected HAL property size") }
}

private func readString(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) throws -> String {
    var value: Unmanaged<CFString>?
    try readProperty(object, propertyAddress(selector), into: &value)
    guard let value else { throw Failure("missing_identity", "Missing HAL string property \(selector)") }
    return value.takeRetainedValue() as String
}

private func readIDs(
    _ object: AudioObjectID, _ original: AudioObjectPropertyAddress
) throws -> [AudioObjectID] {
    var address = original
    var size: UInt32 = 0
    try checkHAL(AudioObjectGetPropertyDataSize(object, &address, 0, nil, &size), "Read HAL list size")
    let stride = UInt32(MemoryLayout<AudioObjectID>.stride)
    guard size % stride == 0 else { throw Failure("unsupported_format", "Invalid HAL list size") }
    guard size != 0 else { return [] }
    var ids = [AudioObjectID](repeating: 0, count: Int(size / stride))
    let capacity = size
    let status = ids.withUnsafeMutableBufferPointer { buffer in
        AudioObjectGetPropertyData(object, &address, 0, nil, &size, buffer.baseAddress!)
    }
    try checkHAL(status, "Read HAL object list")
    guard size <= capacity, size % stride == 0 else {
        throw Failure("unsupported_format", "Invalid HAL object list")
    }
    return Array(ids.prefix(Int(size / stride)))
}

private struct HALDevice {
    let id: AudioObjectID
    let uid: String
}

private func halCandidates() throws -> [HALDevice] {
    let devices = try readIDs(AudioObjectID(kAudioObjectSystemObject), propertyAddress(kAudioHardwarePropertyDevices))
    return try devices.compactMap { id in
        var transport: UInt32 = 0
        try readProperty(id, propertyAddress(kAudioDevicePropertyTransportType), into: &transport)
        guard transport == kAudioDeviceTransportTypeUSB,
              try readString(id, kAudioObjectPropertyName) == product,
              try readString(id, kAudioObjectPropertyManufacturer) == manufacturer else { return nil }
        let uid = try readString(id, kAudioDevicePropertyDeviceUID)
        guard !uid.isEmpty else { throw Failure("missing_identity", "Nano HAL UID is empty") }
        return HALDevice(id: id, uid: uid)
    }
}

private func usbNumber(_ entry: io_registry_entry_t, _ key: String) -> Int? {
    (IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?
        .takeRetainedValue() as? NSNumber)?.intValue
}

private func usbString(_ entry: io_registry_entry_t, _ keys: [String]) -> String? {
    for key in keys {
        if let value = IORegistryEntryCreateCFProperty(entry, key as CFString, kCFAllocatorDefault, 0)?
            .takeRetainedValue() as? String {
            return value
        }
    }
    return nil
}

private func usbCandidates() throws -> [UInt64] {
    var iterator: io_iterator_t = 0
    let result = IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOUSBHostDevice"), &iterator)
    guard result == KERN_SUCCESS else { throw Failure("io_registry", "Enumerate physical USB devices", result) }
    defer { IOObjectRelease(iterator) }
    var matches: [UInt64] = []
    while true {
        let entry = IOIteratorNext(iterator)
        if entry == 0 { break }
        defer { IOObjectRelease(entry) }
        guard usbNumber(entry, "idVendor") == vendorID, usbNumber(entry, "idProduct") == productID,
              usbNumber(entry, "bcdDevice") == revision,
              usbString(entry, ["USB Product Name", "kUSBProductString"]) == product,
              usbString(entry, ["USB Vendor Name", "kUSBVendorString"]) == manufacturer else { continue }
        var id: UInt64 = 0
        let result = IORegistryEntryGetRegistryEntryID(entry, &id)
        guard result == KERN_SUCCESS else { throw Failure("io_registry", "Read Nano USB registry ID", result) }
        matches.append(id)
    }
    guard IOIteratorIsValid(iterator) != 0 else { throw Failure("io_registry", "USB list changed during enumeration") }
    return matches
}

private func uniqueDevice(_ hal: [HALDevice], _ usb: [UInt64], uid: String) throws -> (HALDevice, UInt64) {
    guard hal.count <= 1, usb.count <= 1 else {
        throw Failure("ambiguous_identity", "More than one Echo Nano DAC matches the HAL or USB identity")
    }
    guard let device = hal.first, let registryID = usb.first, device.uid == uid else {
        throw Failure("missing_identity", "Expected one physical Echo Nano DAC with the supplied HAL UID")
    }
    return (device, registryID)
}

private func validateConnection(_ device: HALDevice, _ registryID: UInt64) throws {
    let entry = IOServiceGetMatchingService(kIOMainPortDefault, IORegistryEntryIDMatching(registryID))
    guard entry != 0 else { throw Failure("disconnected", "The selected physical Nano disconnected") }
    IOObjectRelease(entry)
    var alive: UInt32 = 0
    do {
        try readProperty(device.id, propertyAddress(kAudioDevicePropertyDeviceIsAlive), into: &alive)
        guard alive != 0, try readString(device.id, kAudioDevicePropertyDeviceUID) == device.uid else {
            throw Failure("disconnected", "The selected HAL device is no longer alive or changed identity")
        }
    } catch let failure as Failure where failure.code == "core_audio" {
        throw Failure("disconnected", "The selected HAL device became unavailable", failure.status)
    }
}

private func acceptsVirtualFormat(_ format: AudioStreamBasicDescription) -> Bool {
    format.mSampleRate == Double(rate) && format.mFormatID == kAudioFormatLinearPCM
        && format.mFormatFlags & ~kAudioFormatFlagIsNonMixable == kAudioFormatFlagsNativeFloatPacked
        && format.mChannelsPerFrame == 2 && format.mBitsPerChannel == 32
        && format.mFramesPerPacket == 1 && format.mBytesPerFrame == 8 && format.mBytesPerPacket == 8
}

private func outputStream(_ device: HALDevice) throws -> AudioStreamID {
    var nominalRate: Float64 = 0
    try readProperty(device.id, propertyAddress(kAudioDevicePropertyNominalSampleRate), into: &nominalRate)
    let streams = try readIDs(device.id, propertyAddress(kAudioDevicePropertyStreams, scope: kAudioObjectPropertyScopeOutput))
    guard nominalRate == Double(rate), streams.count == 1 else {
        throw Failure("unsupported_format", "Expected one output stream on a device already at 48 kHz")
    }
    var format = AudioStreamBasicDescription()
    try readProperty(streams[0], propertyAddress(kAudioStreamPropertyVirtualFormat), into: &format)
    guard acceptsVirtualFormat(format) else {
        throw Failure("unsupported_format", "Expected a 48 kHz stereo, interleaved native Float32 HAL stream")
    }
    return streams[0]
}

@available(macOS 15.0, *)
private final class Tone {
    let targetFrames: Int
    let table: [Float]
    let framesWritten = Atomic<Int>(0)
    let callbacks = Atomic<Int>(0)
    let firstHostTime = Atomic<UInt64>(0)
    let endHostTime = Atomic<UInt64>(0)
    let formatChanged = Atomic<Bool>(false)
    let invalidBuffer = Atomic<Bool>(false)
    let invalidTime = Atomic<Bool>(false)
    let nanosecondsPerSecond: UInt64 = 1_000_000_000
    private let fadeFrames = 240

    init(seconds: Int) {
        targetFrames = seconds * rate
        let amplitude = pow(10.0, peakDBFS / 20)
        table = (0..<rate).flatMap { frame -> [Float] in
            let phase = 2 * Double.pi * Double(frame) / Double(rate)
            return [Float(amplitude * sin(997 * phase)), Float(amplitude * sin(1009 * phase))]
        }
    }

    // HAL already zeroes the output. This writes only the active prefix, leaving any tail silent.
    func fill(_ samples: UnsafeMutablePointer<Float>, capacity: Int, at start: Int) -> Int {
        let count = min(capacity, targetFrames - start)
        for index in 0..<count {
            let frame = start + index
            let envelope = Float(min(fadeFrames, frame, targetFrames - 1 - frame)) / Float(fadeFrames)
            let offset = (frame % rate) * 2
            samples[2 * index] = table[offset] * envelope
            samples[2 * index + 1] = table[offset + 1] * envelope
        }
        return count
    }

    func render(_ output: UnsafeMutablePointer<AudioBufferList>, time: AudioTimeStamp) {
        guard !formatChanged.load(ordering: .acquiring), !invalidBuffer.load(ordering: .relaxed),
              !invalidTime.load(ordering: .relaxed) else { return }
        let start = framesWritten.load(ordering: .relaxed)
        guard start < targetFrames else { return }
        guard output.pointee.mNumberBuffers == 1 else {
            invalidBuffer.store(true, ordering: .releasing)
            return
        }
        let buffer = output.pointee.mBuffers
        let bytes = Int(buffer.mDataByteSize)
        guard buffer.mNumberChannels == 2,
              bytes > 0, bytes % 8 == 0, let data = buffer.mData else {
            invalidBuffer.store(true, ordering: .releasing)
            return
        }
        guard time.mFlags.contains(.hostTimeValid), time.mHostTime != 0 else {
            invalidTime.store(true, ordering: .releasing)
            return
        }
        let count = fill(data.assumingMemoryBound(to: Float.self), capacity: bytes / 8, at: start)
        if start == 0 { firstHostTime.store(time.mHostTime, ordering: .relaxed) }
        let span = (UInt64(count) * nanosecondsPerSecond + UInt64(rate - 1)) / UInt64(rate)
        endHostTime.store(time.mHostTime + AudioConvertNanosToHostTime(span), ordering: .relaxed)
        _ = callbacks.wrappingAdd(1, ordering: .relaxed)
        framesWritten.store(start + count, ordering: .releasing)
    }
}

private func milliseconds(_ ticks: UInt64) -> Double {
    Double(AudioConvertHostTimeToNanos(ticks)) / 1_000_000
}

@available(macOS 15.0, *)
private func stream(seconds: Int, uid: String, report: inout [String: Any]) throws {
    report["uid"] = uid
    report["seconds_requested"] = seconds
    report["frames_requested"] = seconds * rate
    report["frames_rendered"] = 0
    report["render_callbacks"] = 0
    report["sample_rate_hz"] = rate
    report["peak_dbfs"] = peakDBFS
    let (device, registryID) = try uniqueDevice(halCandidates(), usbCandidates(), uid: uid)
    report["usb_registry_id"] = String(registryID)
    let streamID = try outputStream(device)
    let tone = Tone(seconds: seconds)
    let context = Unmanaged.passRetained(tone)
    var listeners: [(AudioObjectID, AudioObjectPropertyAddress)] = []
    var ioProc: AudioDeviceIOProcID?
    var started = false
    var startTime: UInt64?
    var failure: Error?

    let listener: AudioObjectPropertyListenerProc = { _, _, _, context in
        if let context {
            Unmanaged<Tone>.fromOpaque(context).takeUnretainedValue().formatChanged.store(true, ordering: .releasing)
        }
        return noErr
    }

    do {
        for (object, selector) in [
            (device.id, kAudioDevicePropertyNominalSampleRate),
            (streamID, kAudioStreamPropertyVirtualFormat),
        ] {
            var address = propertyAddress(selector)
            try checkHAL(AudioObjectAddPropertyListener(object, &address, listener, context.toOpaque()),
                         "Watch the selected HAL format")
            listeners.append((object, address))
        }
        try checkHAL(AudioDeviceCreateIOProcID(device.id, { _, _, _, _, output, time, context in
            if let context {
                Unmanaged<Tone>.fromOpaque(context).takeUnretainedValue().render(output, time: time.pointee)
            }
            return noErr
        }, context.toOpaque(), &ioProc), "Register output on the selected HAL device")
        guard let ioProc else { throw Failure("core_audio", "HAL returned no output callback ID") }
        try validateConnection(device, registryID)
        guard try outputStream(device) == streamID, !tone.formatChanged.load(ordering: .acquiring) else {
            throw Failure("unsupported_format", "Selected HAL output changed before playback")
        }
        let begin = AudioGetCurrentHostTime()
        startTime = begin
        try checkHAL(AudioDeviceStart(device.id, ioProc), "Start the selected HAL device")
        started = true

        var progressAt = begin
        var previousFrames = 0
        while true {
            try validateConnection(device, registryID)
            if tone.formatChanged.load(ordering: .acquiring) || tone.invalidBuffer.load(ordering: .acquiring) {
                throw Failure("unsupported_format", "Selected HAL format or callback buffer changed")
            }
            if tone.invalidTime.load(ordering: .acquiring) {
                throw Failure("invalid_timing", "Selected HAL callback has no output host timestamp")
            }
            let now = AudioGetCurrentHostTime()
            let frames = tone.framesWritten.load(ordering: .acquiring)
            if frames == tone.targetFrames, now >= tone.endHostTime.load(ordering: .relaxed) { break }
            if frames != previousFrames {
                previousFrames = frames
                progressAt = now
            }
            guard milliseconds(now - progressAt) < 3_000,
                  milliseconds(now - begin) < Double(seconds + 5) * 1_000 else {
                throw Failure("timeout", "Selected HAL device stalled or exceeded the playback deadline")
            }
            Thread.sleep(forTimeInterval: 0.05)
        }
    } catch {
        failure = error
        do {
            try validateConnection(device, registryID)
        } catch {
            failure = error
        }
    }

    // If HAL won't detach a callback, keep its context alive until process exit.
    var cleanupStatus: OSStatus = noErr
    func recordCleanup(_ status: OSStatus) {
        if cleanupStatus == noErr { cleanupStatus = status }
    }
    if let ioProc {
        if started { recordCleanup(AudioDeviceStop(device.id, ioProc)) }
        recordCleanup(AudioDeviceDestroyIOProcID(device.id, ioProc))
    }
    for (object, var address) in listeners.reversed() {
        recordCleanup(AudioObjectRemovePropertyListener(object, &address, listener, context.toOpaque()))
    }
    if cleanupStatus == noErr {
        context.release()
    } else {
        report["cleanup_os_status"] = cleanupStatus
    }
    report["frames_rendered"] = tone.framesWritten.load(ordering: .acquiring)
    report["render_callbacks"] = tone.callbacks.load(ordering: .relaxed)
    let first = tone.firstHostTime.load(ordering: .relaxed)
    let end = tone.endHostTime.load(ordering: .relaxed)
    if first != 0, end >= first {
        report["scheduled_output_ms"] = milliseconds(end - first)
        if let startTime, first >= startTime {
            report["first_output_after_start_ms"] = milliseconds(first - startTime)
        }
    }
    if let startTime { report["elapsed_ms"] = milliseconds(AudioGetCurrentHostTime() - startTime) }
    if let failure { throw failure }
    try validateConnection(device, registryID)
    try checkHAL(cleanupStatus, "Stop and remove the selected HAL output callback")
    guard !tone.formatChanged.load(ordering: .acquiring) else {
        throw Failure("unsupported_format", "Selected HAL format changed during shutdown")
    }
}

@available(macOS 15.0, *)
private func selfTest() throws -> [String: Any] {
    func require(_ condition: Bool, _ message: String) throws {
        guard condition else { throw Failure("self_test", message) }
    }

    for seconds in [1, 3600] {
        guard case .stream(seconds, "test-uid") = try Command(["--uid", "test-uid", "--seconds", String(seconds)])
        else { throw Failure("self_test", "CLI rejected a duration boundary") }
    }
    for input in ["0", "3601", "-1", "1.5", "999999999999999999999999", ""] {
        try require((try? Command(["--seconds", input, "--uid", "test-uid"])) == nil, "CLI accepted invalid duration")
    }
    try require((try? Command(["--seconds", "1"])) == nil, "CLI accepted an omitted UID")
    let fake = HALDevice(id: 1, uid: "test-uid")
    let selected = try uniqueDevice([fake], [2], uid: fake.uid)
    try require(selected.0.id == fake.id && selected.1 == 2, "Explicit identity selection failed")
    try require((try? uniqueDevice([fake], [2], uid: "wrong")) == nil, "Accepted the wrong UID")
    try require((try? uniqueDevice([fake], [], uid: fake.uid)) == nil, "Accepted missing physical identity")
    try require((try? uniqueDevice([fake], [2, 3], uid: fake.uid)) == nil, "Accepted ambiguous physical identity")
    try require((try? uniqueDevice([fake, fake], [2], uid: fake.uid)) == nil, "Accepted ambiguous HAL identity")

    var format = AudioStreamBasicDescription(
        mSampleRate: Double(rate), mFormatID: kAudioFormatLinearPCM, mFormatFlags: kAudioFormatFlagsNativeFloatPacked,
        mBytesPerPacket: 8, mFramesPerPacket: 1, mBytesPerFrame: 8, mChannelsPerFrame: 2,
        mBitsPerChannel: 32, mReserved: 0)
    try require(acceptsVirtualFormat(format), "Rejected the supported format")
    format.mSampleRate = 44_100
    try require(!acceptsVirtualFormat(format), "Accepted the wrong rate")
    format.mSampleRate = Double(rate)
    format.mFormatFlags |= kAudioFormatFlagIsNonInterleaved
    try require(!acceptsVirtualFormat(format), "Accepted planar audio")

    let tone = Tone(seconds: 1)
    let capacity = 257
    var samples = [Float](repeating: 0, count: capacity * 2)
    var peak: Float = 0
    var channelDifference = false
    let initialHostTime = AudioConvertNanosToHostTime(1_000_000_000)
    for start in stride(from: 0, to: rate, by: capacity) {
        let count = min(capacity, rate - start)
        samples.withUnsafeMutableBufferPointer { buffer in
            for index in buffer.indices { buffer[index] = 0 }
            var output = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(
                mNumberChannels: 2, mDataByteSize: UInt32(capacity * 8), mData: buffer.baseAddress))
            var time = AudioTimeStamp()
            time.mFlags = .hostTimeValid
            time.mHostTime = initialHostTime + AudioConvertNanosToHostTime(UInt64(start) * 1_000_000_000 / UInt64(rate))
            tone.render(&output, time: time)
        }
        try require(tone.framesWritten.load(ordering: .acquiring) == start + count, "Wrong callback frame count")
        for frame in 0..<count {
            let left = samples[2 * frame]
            let right = samples[2 * frame + 1]
            let phase = 2 * Double.pi * Double(start + frame) / Double(rate)
            let scale = pow(10.0, peakDBFS / 20) * Double(min(240, start + frame, rate - 1 - start - frame)) / 240
            try require(abs(Double(left) - scale * sin(997 * phase)) < 1e-8
                        && abs(Double(right) - scale * sin(1009 * phase)) < 1e-8, "Wrong sine sample across callback boundary")
            peak = max(peak, abs(left), abs(right))
            channelDifference = channelDifference || left != right
        }
        if start == 0 {
            try require(samples[0] == 0 && samples[1] == 0, "First stereo frame should be silent")
        }
        if start + count == rate {
            try require(samples[(count * 2 - 2)...].allSatisfy { $0 == 0 }, "Final frame and buffer tail should be silent")
        }
    }
    try require(peak > 0 && Double(peak) <= pow(10, -50.0 / 20) && channelDifference, "Invalid stereo sine level")
    let end = tone.endHostTime.load(ordering: .relaxed)
    try require(abs(milliseconds(end - initialHostTime) - 1000) < 0.01, "Wrong scheduled output duration")

    let invalidLayout = Tone(seconds: 1)
    var output = AudioBufferList(mNumberBuffers: 0, mBuffers: AudioBuffer())
    invalidLayout.render(&output, time: AudioTimeStamp())
    try require(invalidLayout.invalidBuffer.load(ordering: .acquiring)
                && invalidLayout.framesWritten.load(ordering: .acquiring) == 0, "Accepted an invalid output buffer")
    let invalidTime = Tone(seconds: 1)
    samples.withUnsafeMutableBufferPointer { buffer in
        output = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(
            mNumberChannels: 2, mDataByteSize: UInt32(capacity * 8), mData: buffer.baseAddress))
        invalidTime.render(&output, time: AudioTimeStamp())
    }
    try require(invalidTime.invalidTime.load(ordering: .acquiring)
                && invalidTime.framesWritten.load(ordering: .acquiring) == 0, "Accepted a missing timestamp")
    return ["sample_rate_hz": rate, "frames_rendered": rate, "render_callbacks": tone.callbacks.load(ordering: .relaxed),
            "scheduled_output_ms": milliseconds(end - initialHostTime), "peak_dbfs": 20 * log10(Double(peak))]
}

private func main() -> Int32 {
    var report: [String: Any] = ["schema_version": 1]
    var exitCode: Int32 = 0
    do {
        let command = try Command(Array(CommandLine.arguments.dropFirst()))
        switch command {
        case .list:
            report["mode"] = "list"
            let hal = try halCandidates()
            let usb = try usbCandidates()
            report["hal_candidates"] = hal.map { ["uid": $0.uid, "name": product, "manufacturer": manufacturer] }
            report["usb_candidates"] = usb.map {
                ["registry_id": String($0), "name": product, "manufacturer": manufacturer,
                 "vendor_id": vendorID, "product_id": productID, "device_revision": revision] as [String: Any]
            }
            report["unique_candidate"] = hal.count == 1 && usb.count == 1
        case .selfTest:
            report["mode"] = "self-test"
            guard #available(macOS 15.0, *) else { throw Failure("unsupported_os", "Self-test requires macOS 15 or later") }
            report.merge(try selfTest()) { _, new in new }
        case let .stream(seconds, uid):
            report["mode"] = "stream"
            guard #available(macOS 15.0, *) else { throw Failure("unsupported_os", "Streaming requires macOS 15 or later") }
            try stream(seconds: seconds, uid: uid, report: &report)
        }
        report["ok"] = true
    } catch {
        let failure = error as? Failure ?? Failure("unexpected", String(describing: error))
        report["ok"] = false
        report["error"] = ["code": failure.code, "message": failure.message]
        if let status = failure.status { report["os_status"] = status }
        exitCode = failure.code == "usage" ? 2 : 1
    }
    if let data = try? JSONSerialization.data(withJSONObject: report, options: [.sortedKeys]) {
        FileHandle.standardOutput.write(data + Data([10]))
    } else {
        print(#"{"ok":false,"error":{"code":"json","message":"Could not encode diagnostics"}}"#)
        return 1
    }
    return exitCode
}

exit(main())
