import AVFoundation
import CoreAudio

/// An input device. The identifier stays the same after the device is reconnected.
struct AudioInput: Hashable {
    let uid: String
    let name: String
    let id: AudioDeviceID

    static func all() -> [AudioInput] {
        let system = AudioObjectID(kAudioObjectSystemObject)
        var address = property(kAudioHardwarePropertyDevices)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr, size > 0 else { return [] }
        var ids = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &ids) == noErr else { return [] }
        return ids.compactMap { id in
            var streams = property(kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput)
            var bytes: UInt32 = 0
            guard AudioObjectGetPropertyDataSize(id, &streams, 0, nil, &bytes) == noErr, bytes > 0,
                  let uid = text(id, kAudioDevicePropertyDeviceUID), let name = text(id, kAudioObjectPropertyName),
                  // AVAudioEngine creates this private device for itself.
                  !uid.hasPrefix("CADefaultDeviceAggregate") else { return nil }
            return AudioInput(uid: uid, name: name, id: id)
        }
    }

    private static func property(_ selector: AudioObjectPropertySelector,
                                 _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }

    private static func text(_ id: AudioDeviceID, _ selector: AudioObjectPropertySelector) -> String? {
        var address = property(selector)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        let status = withUnsafeMutablePointer(to: &value) { AudioObjectGetPropertyData(id, &address, 0, nil, &size, $0) }
        guard status == noErr, let value else { return nil }
        return value.takeRetainedValue() as String
    }
}

/// Microphone capture converted to 16 kHz mono PCM16 in 20 ms frames.
final class Microphone {
    private var engine: AVAudioEngine?
    private let queue = DispatchQueue(label: "diktant.audio")
    private var pending: [Int16] = []
    private var stream = UUID()
    private var received = false
    private let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true)!

    static func requestAccess(_ done: @escaping (Bool) -> Void) {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: done(true)
        case .notDetermined: AVCaptureDevice.requestAccess(for: .audio) { ok in DispatchQueue.main.async { done(ok) } }
        default: done(false)
        }
    }

    /// frames receives 320-sample chunks on a private queue. An unplugged device falls back to the system default.
    func start(device: String?, retry: Bool = true, failed: @escaping (Error) -> Void,
               _ frames: @escaping ([Int16]) -> Void) throws {
        // A new engine follows the current devices.
        let engine = AVAudioEngine()
        let input = engine.inputNode
        if let device, let found = AudioInput.all().first(where: { $0.uid == device }), let unit = input.audioUnit {
            var id = found.id
            AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0,
                                 &id, UInt32(MemoryLayout<AudioDeviceID>.size))
        }
        // After switching devices only the hardware side reports the new sample rate.
        let rate = input.inputFormat(forBus: 0).sampleRate
        let node = input.outputFormat(forBus: 0)
        guard rate > 0, node.channelCount > 0,
              let format = AVAudioFormat(commonFormat: node.commonFormat, sampleRate: rate,
                                         channels: node.channelCount, interleaved: node.isInterleaved),
              let conv = AVAudioConverter(from: format, to: target) else {
            throw NSError(domain: "Diktant", code: 1, userInfo: [NSLocalizedDescriptionKey: "Microphone unavailable"])
        }
        let id = UUID()
        queue.sync { stream = id; received = false; pending.removeAll() }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
            guard let self else { return }
            let ratio = 16000 / format.sampleRate
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 32
            guard let out = AVAudioPCMBuffer(pcmFormat: self.target, frameCapacity: capacity) else { return }
            var fed = false
            var error: NSError?
            conv.convert(to: out, error: &error) { _, status in
                if fed { status.pointee = .noDataNow; return nil }
                fed = true
                status.pointee = .haveData
                return buffer
            }
            guard error == nil, let p = out.int16ChannelData?[0] else { return }
            let samples = Array(UnsafeBufferPointer(start: p, count: Int(out.frameLength)))
            self.queue.async {
                guard self.stream == id, !samples.isEmpty else { return }
                self.received = true
                self.pending.append(contentsOf: samples)
                while self.pending.count >= 320 {
                    frames(Array(self.pending[0..<320]))
                    self.pending.removeFirst(320)
                }
            }
        }
        engine.prepare()
        do { try engine.start() }
        catch { input.removeTap(onBus: 0); throw error }
        self.engine = engine
        // A running engine can fail to deliver a first buffer after a device change.
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(300)) { [weak self, weak engine] in
            guard let self, let engine, self.engine === engine, self.queue.sync(execute: { !self.received }) else { return }
            self.stop({ _ in }, done: {})
            guard retry else { return failed(Failure("Microphone unavailable. Check the input in Settings.")) }
            do { try self.start(device: device, retry: false, failed: failed, frames) }
            catch { failed(error) }
        }
    }

    /// Stop capture; the remaining partial frame is delivered before done runs.
    func stop(_ frames: @escaping ([Int16]) -> Void, done: @escaping () -> Void) {
        guard let engine else { return done() }
        self.engine = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        queue.async {
            self.stream = UUID()
            if !self.pending.isEmpty { frames(self.pending); self.pending.removeAll() }
            done()
        }
    }
}
