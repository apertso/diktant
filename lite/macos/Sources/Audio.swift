import AVFoundation

/// Microphone capture converted to 16 kHz mono PCM16 in 20 ms frames.
final class Microphone {
    private let engine = AVAudioEngine()
    private var converter: AVAudioConverter?
    private let queue = DispatchQueue(label: "diktant.audio")
    private var pending: [Int16] = []
    private let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16000, channels: 1, interleaved: true)!

    static func requestAccess(_ done: @escaping (Bool) -> Void) {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: done(true)
        case .notDetermined: AVCaptureDevice.requestAccess(for: .audio) { ok in DispatchQueue.main.async { done(ok) } }
        default: done(false)
        }
    }

    /// frames receives 320-sample chunks on a private queue.
    func start(_ frames: @escaping ([Int16]) -> Void) throws {
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, let conv = AVAudioConverter(from: format, to: target) else {
            throw NSError(domain: "Diktant", code: 1, userInfo: [NSLocalizedDescriptionKey: "Microphone unavailable"])
        }
        converter = conv
        pending.removeAll()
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
                self.pending.append(contentsOf: samples)
                while self.pending.count >= 320 {
                    frames(Array(self.pending[0..<320]))
                    self.pending.removeFirst(320)
                }
            }
        }
        engine.prepare()
        try engine.start()
    }

    /// Stop capture; the remaining partial frame is delivered before done runs.
    func stop(_ frames: @escaping ([Int16]) -> Void, done: @escaping () -> Void) {
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        queue.async {
            if !self.pending.isEmpty { frames(self.pending); self.pending.removeAll() }
            done()
        }
    }
}
