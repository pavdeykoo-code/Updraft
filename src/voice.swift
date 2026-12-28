// Updraft's ears: Apple's on-device speech engine (macOS 26). It doesn't need Dictation turned on.
// Reads commands on stdin; writes one line per event on stdout.
// Listening: start, stop, cancel.  R ready · L <0-1> loudness · P <text> heard so far · F <text> finished · D downloading · E <why>
//   mute <on|off>: hear nothing for now.
//   mind: while Updraft talks, listen for the user talking over it.  B they did (the voice has stopped), and what they say comes as P
//   watch, unwatch: listen for its name when there is nothing else to do.  W its name was heard, and what follows it comes as P
// Talking: wake <voice>, say <voice> <text> (as often as needed), end (that was all), hush (stop now), bye (done for now), try <voice>, tune <pitch> <speed> <tone> <echo>.
//   V <voicebox|mac|wait|quiet> what is talking now · Q everything has been said
@preconcurrency import AVFoundation
import CoreAudio
import Speech

func say(_ k: String, _ s: String = "") {
    let line = k + " " + s.replacingOccurrences(of: "\n", with: " ") + "\n"
    FileHandle.standardOutput.write(line.data(using: .utf8)!)
}

struct Oops: Error { let text: String }

/// Updraft's name, however the speech engine spells it: "up draft", "Hey, I'm draft", "K-up draft".
enum Name {
    struct Word { let s: String, seg: Int, gap: Bool, end: String.Index }
    struct Hit: Equatable { let seg: Int, count: Int } // the name ends with this many words of this part

    static let greet: Set = ["hey", "hay", "hi", "hello", "heya", "yo", "ok", "okay"]
    static let misheard: Set = ["pay", "k", "kay", "they", "here", "hear", "say", "a"] // "Hey", badly heard
    static let up: Set = ["up", "of", "off", "ab", "abd", "op", "ob", "u", "ud", "hub", "cup", "kup", "kop", "payup"]
    static let nearly: Set = ["i", "i'm", "i've", "our", "on", "um", "uh", "have", "top", "sub", "dub", "app", "cover"]
    static let draft: Set = ["draft", "drafts", "draught", "draf", "draff", "drift", "raft"]

    static func whole(_ w: String) -> Bool {
        w.range(of: "^(hey|pay|okay|kay|k)?(up|u|ab|ob|op|ub|ap|ud|sub)d{0,2}(r(aft|aff|af|aught|ift|oft|uft)|ft)s?$", options: .regularExpression) != nil
    }

    static func words(_ parts: [String]) -> [Word] {
        var out: [Word] = []
        for (n, p) in parts.enumerated() {
            var gap = true, i = p.startIndex
            while i < p.endIndex {
                let c = p[i]
                if c.isLetter || c.isNumber {
                    var j = i
                    while j < p.endIndex, p[j].isLetter || p[j].isNumber || p[j] == "'" || p[j] == "’" { j = p.index(after: j) }
                    out.append(Word(s: p[i..<j].lowercased().replacingOccurrences(of: "’", with: "'"), seg: n, gap: gap, end: j))
                    gap = false
                    i = j
                } else {
                    if ".,?!;:".contains(c) { gap = true }
                    i = p.index(after: i)
                }
            }
        }
        return out
    }

    /// How many words the name takes from here on, or none.
    static func at(_ w: [Word], _ i: Int, settled: Bool) -> Int? {
        func s(_ k: Int) -> String { i + k < w.count ? w[i + k].s : "" }
        func clear(_ k: Int) -> Int? { whole(s(k)) ? 1 : up.contains(s(k)) && draft.contains(s(k + 1)) ? 2 : nil }
        if greet.contains(s(0)) {
            if let n = clear(1) { return n + 1 }
            if nearly.contains(s(1)) && (draft.contains(s(2)) || s(2) == "drafted") { return 3 }
            if ["up", "on", "of"].contains(s(1)), ["the", "a"].contains(s(2)), draft.contains(s(3)) { return 4 }
            if s(0).hasPrefix("h"), s(1) == "draft" { return 2 }
            if s(0).hasPrefix("h"), s(1) == "a", s(2) == "draft" { return 3 }
            return nil
        }
        guard w[i].gap else { return nil }
        if misheard.contains(s(0)), let n = clear(1) { return n + 1 }
        if let n = clear(0) { return n }
        // Less clear: only when nothing else is said.
        if settled, w.count == i + 2, nearly.contains(s(0)), draft.contains(s(1)) { return 2 }
        return nil
    }

    static func find(_ parts: [String], from: Int = 0, settled: Bool) -> Hit? {
        let w = words(parts)
        for i in w.indices where w[i].seg >= from {
            guard var n = at(w, i, settled: settled) else { continue }
            while i + n < w.count, let more = at(w, i + n, settled: settled) { n += more } // said twice
            let l = w[i + n - 1]
            return Hit(seg: l.seg, count: w[...(i + n - 1)].filter { $0.seg == l.seg }.count)
        }
        return nil
    }

    /// What was said after the name.
    static func after(_ parts: [String], _ h: Hit) -> String {
        guard h.seg < parts.count else { return "" }
        let w = words(parts).filter { $0.seg == h.seg }
        let first = h.count == 0 ? parts[h.seg] : h.count <= w.count ? String(parts[h.seg][w[h.count - 1].end...]) : ""
        return String(([first] + parts[(h.seg + 1)...]).joined().drop { " .,?!;:-".contains($0) })
    }
}

/// Whether the user is talking over Updraft, or the microphone only hears Updraft itself.
enum Over {
    static let noise: Set = ["mm", "mmm", "hm", "hmm", "mhm", "uh", "um", "hum", "uhm", "ah", "oh", "huh", "ha", "haha"]
    static let halt: Set = ["stop", "wait", "hey", "no", "okay", "ok", "shush", "quiet", "enough", "pause", "hold", "actually", "nevermind"]

    /// Where the user's words begin. `seen`: words heard before it started talking; `said`: what it has been saying.
    static func find(_ parts: [String], seen: Int, said: String, headphones: Bool) -> Name.Hit? {
        let w = Name.words(parts), own = Set(Name.words([said]).map(\.s)), run = Name.words([said]).map(\.s).joined()
        guard w.count > seen else { return nil }
        func hit(_ i: Int) -> Name.Hit { Name.Hit(seg: w[i].seg, count: w[..<i].filter { $0.seg == w[i].seg }.count) }
        var odd: [Int] = []
        for i in seen..<w.count {
            if own.contains(w[i].s) || (w[i].s.count > 3 && run.contains(w[i].s)) || noise.contains(w[i].s) { continue }
            odd.append(i)
            if headphones { return hit(seen) }
            // Through speakers its own words can come back misheard, so it takes three others close together, or a "wait".
            if halt.contains(w[i].s) { return hit(i) }
            if odd.count > 2, i - odd[odd.count - 3] < 6 { return hit(odd[odd.count - 3]) }
        }
        return nil
    }
}

/// One stretch of listening by the speech engine.
final class Run: @unchecked Sendable {
    let analyzer: SpeechAnalyzer, feed: AsyncStream<AnalyzerInput>.Continuation
    var results: Task<Void, Never>?
    var kept: [String] = [], now = ""
    var hit: Name.Hit? // where its name was heard, or where the user began to talk over it
    var seen = 0 // words heard while it wasn't talking
    var length = 0.0, quiet = 0.0
    var voiced = 0.0 // silence can come back as a "Yeah", so words only count after real sound
    var before = "" // said before this run began
    init(_ a: SpeechAnalyzer, _ f: AsyncStream<AnalyzerInput>.Continuation) { analyzer = a; feed = f }
    var parts: [String] { voiced < 0.1 ? [] : now.isEmpty ? kept : kept + [now] }
    var text: String { (before + (hit.map { Name.after(parts, $0) } ?? parts.joined())).trimmingCharacters(in: .whitespaces) }
}

struct Bit: @unchecked Sendable { let sound: AVAudioPCMBuffer, level: Float; var loud = false }

/// Takes down what the user says and, when asked to, listens for its own name the rest of the time.
actor Ears {
    enum Job { case none, name, words }
    let mouth: Mouth?
    var job = Job.none
    var wanted = false // listen for the name whenever there is nothing else to do
    var muted = false
    var minded = false // in a conversation: notice the user talking over the voice
    var engine: AVAudioEngine?
    var source: Task<Void, Never>?, bits: AsyncStream<Bit>.Continuation?
    var known: (Locale, AVAudioFormat)?
    var run: Run?
    var ending: [Run] = [] // still working out the last words
    var strong = 0.0, calm = 0.0, pausing = 0.0, clear = true // a sound while it talks: how long, how long ago, and for how long it has waited
    var before: [Bit] = [], loud = 0.0, hum: Float = 0.001 // for the name: the last moment, and how noisy the room is
    var renewal: Task<Void, Never>?
    init(_ m: Mouth?) { mouth = m }

    func ready() async throws -> (Locale, AVAudioFormat) {
        if let k = known { return k }
        var found = await SpeechTranscriber.supportedLocale(equivalentTo: Locale.current)
        if found == nil { found = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US")) }
        guard let locale = found else { throw Oops(text: "Voice typing doesn't support this Mac") }
        let t = Ears.scribe(locale)
        if await AssetInventory.status(forModules: [t]) != .installed,
           let r = try await AssetInventory.assetInstallationRequest(supporting: [t]) {
            say("D")
            try await r.downloadAndInstall()
        }
        guard let f = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [t]) else { throw Oops(text: "No audio format for voice typing") }
        known = (locale, f)
        return (locale, f)
    }

    static func scribe(_ l: Locale) -> SpeechTranscriber {
        SpeechTranscriber(locale: l, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults], attributeOptions: [])
    }

    func begin() async throws -> Run {
        let (locale, _) = try await ready()
        let t = Ears.scribe(locale)
        let (stream, c) = AsyncStream<AnalyzerInput>.makeStream()
        let r = Run(SpeechAnalyzer(modules: [t], options: .init(priority: .userInitiated, modelRetention: wanted ? .processLifetime : .lingering)), c)
        r.results = Task {
            do {
                for try await x in t.results { await self.got(String(x.text.characters), x.isFinal, r) }
            } catch { if !(error is CancellationError) { await self.broke(r, error) } }
        }
        try await r.analyzer.start(inputSequence: stream)
        return r
    }

    func got(_ s: String, _ final: Bool, _ r: Run) async {
        guard r === run || (job == .name && ending.contains { $0 === r }) else { return }
        if mouth == nil { say(final ? "T" : "t", s) } // tests
        let s = s.contains { $0.isLetter || $0.isNumber } ? s : ""
        if final { r.kept.append(s); r.now = "" } else { r.now = s }
        if job == .name {
            let talking = minded && mouth?.talking == true
            if wanted, mouth?.named != true, let h = Name.find(r.parts, settled: final) {
                r.hit = h
                job = .words
                say("W")
            } else if talking, let m = mouth, let h = Over.find(r.parts, seen: r.seen, said: m.saying, headphones: Ears.headphones()) {
                m.hush()
                r.hit = h
                job = .words
                minded = false
                say("B")
            } else {
                if !talking { r.seen = Name.words(r.parts).count }
                return
            }
            if r !== run { await goOn(r) }
        } else if let h = r.hit, let better = Name.find(r.parts, from: max(0, h.seg - 1), settled: final) {
            r.hit = better
        }
        if job == .words, r.hit == nil || !r.text.isEmpty { say("P", r.text) }
    }

    /// Its name came just before a pause: whatever is said from here on belongs to it.
    func goOn(_ r: Run) async {
        if run == nil {
            guard let n = try? await begin() else { return }
            if job != .words || run != nil { return await end(n) }
            run = n
            for x in before { give(n, x) }
            before = []
        }
        if !r.text.isEmpty { run?.before = r.text + " " }
    }

    func broke(_ r: Run, _ e: Error) async {
        guard r === run else { return }
        let talking = job == .words
        await drop()
        if talking { rest(); say("E", e.localizedDescription) }
    }

    func drop() async {
        guard let r = run else { return }
        run = nil
        await end(r)
    }
    func end(_ r: Run) async {
        r.feed.finish()
        r.results?.cancel()
        await r.analyzer.cancelAndFinishNow()
    }

    /// Gets the last words out of a run without holding up what comes next.
    func settle(_ r: Run) {
        run = nil
        ending.append(r)
        r.feed.finish()
        Task {
            try? await r.analyzer.finalizeAndFinishThroughEndOfInput()
            await r.results?.value
            ending.removeAll { $0 === r }
        }
    }

    // ---- the microphone ----
    func open() async throws {
        if source != nil { return }
        let (_, f) = try await ready()
        let (stream, c) = AsyncStream<Bit>.makeStream(bufferingPolicy: .bufferingNewest(1000))
        if let path = Mouth.env["UPDRAFT_MIC"] { // tests: a sound file, as if someone were talking
            say("M")
            Task { try? await Ears.play(path, f) { c.yield($0) } }
        } else {
            let e = AVAudioEngine()
            let from = e.inputNode.outputFormat(forBus: 0)
            guard from.sampleRate > 0, from.channelCount > 0, let conv = AVAudioConverter(from: from, to: f) else { throw Oops(text: "I can't find a microphone") }
            conv.primeMethod = .none
            e.inputNode.installTap(onBus: 0, bufferSize: 1024, format: from) { b, _ in
                if let o = Ears.convert(b, conv, f) { c.yield(Bit(sound: o, level: Ears.level(b))) }
            }
            e.prepare()
            do { try e.start() } catch { e.inputNode.removeTap(onBus: 0); throw error }
            engine = e
        }
        bits = c
        source = Task { for await b in stream { await self.hear(b) } }
    }

    func close() {
        engine?.inputNode.removeTap(onBus: 0)
        engine?.stop()
        engine = nil
        bits?.finish()
        bits = nil
        source?.cancel()
        source = nil
        before = []
    }

    static func level(_ b: AVAudioPCMBuffer) -> Float {
        let n = Int(b.frameLength)
        var sum: Float = 0
        if let p = b.floatChannelData?[0] { for i in 0..<n { sum += p[i] * p[i] } }
        else if let p = b.int16ChannelData?[0] { for i in 0..<n { let v = Float(p[i]) / 32768; sum += v * v } }
        return sqrt(sum / Float(max(1, n)))
    }

    static func convert(_ b: AVAudioPCMBuffer, _ conv: AVAudioConverter, _ f: AVAudioFormat) -> AVAudioPCMBuffer? {
        let n = AVAudioFrameCount(Double(b.frameLength) * f.sampleRate / b.format.sampleRate) + 32
        guard let out = AVAudioPCMBuffer(pcmFormat: f, frameCapacity: n) else { return nil }
        var used = false
        conv.convert(to: out, error: nil) { _, st in
            if used { st.pointee = .noDataNow; return nil }
            used = true; st.pointee = .haveData; return b
        }
        return out.frameLength > 0 ? out : nil
    }

    func give(_ r: Run, _ b: Bit) {
        r.feed.yield(AnalyzerInput(buffer: b.sound))
        let secs = Double(b.sound.frameLength) / b.sound.format.sampleRate
        r.length += secs
        if b.loud { r.voiced += secs; r.quiet = 0 } else { r.quiet += secs }
    }

    func mute(_ on: Bool) {
        muted = on
        mouth?.held = false
        strong = 0; pausing = 0; before = []
    }

    func hear(_ x: Bit) async {
        if muted { return }
        var b = x
        let secs = Double(b.sound.frameLength) / b.sound.format.sampleRate
        hum = min(0.02, b.level < hum ? b.level * 0.3 + hum * 0.7 : hum * (1 + Float(secs) * 0.15) + 0.000001)
        b.loud = b.level > hum * 1.8 + 0.0012
        if job == .words {
            say("L", String(format: "%.3f", min(1, b.level * 9)))
            if let r = run { give(r, b) } else { before.append(b) }
            return
        }
        guard job == .name else { return }
        if minded { heed(b, secs) }
        // The speech engine only works while there is something to hear.
        guard let r = run else {
            before.append(b)
            if before.count > Int(0.8 / max(secs, 0.001)) { before.removeFirst() }
            loud = b.loud ? loud + secs : 0
            if loud < 0.04 { return }
            loud = 0
            let start = before
            before = []
            guard let r = try? await begin() else { return }
            let mine = job == .name && run == nil
            if mine { run = r }
            if let x = run { for b in start { give(x, b) } } else { before = start + before }
            if !mine { await end(r) }
            return
        }
        give(r, b)
        // At a short pause, don't wait for more: get the words now. In endless noise, start afresh now and then.
        if r.quiet > 0.35 || r.length > 60 { settle(r) }
    }

    /// On headphones any clear sound comes from the user: pause at once, and go on if it turns out not to be words.
    func heed(_ b: Bit, _ secs: Double) {
        guard let m = mouth, m.talking else { strong = 0; pausing = 0; clear = true; mouth?.held = false; return }
        let on = b.level > hum * 4 + 0.006
        strong = on ? strong + secs : max(0, strong - secs / 2)
        calm = on ? 0 : calm + secs
        if m.held {
            pausing += secs
            if calm > 1.1 || pausing > 4 { m.held = false; strong = 0; clear = calm > 1.1 }
        } else if !clear { clear = calm > 1.1 // endless noise: don't keep stopping for it
        } else if strong > 0.2, Ears.headphones() {
            m.held = true; pausing = 0
            if Mouth.env["UPDRAFT_MIC"] != nil { say("H") }
        }
    }

    // ---- what Updraft asks for ----
    func start() async {
        job = .none
        minded = false
        do {
            guard await Ears.allowed() else { throw Oops(text: "Microphone is off in System Settings") }
            await drop()
            let r = try await begin()
            run = r
            try await open()
            job = .words
            say("R")
        } catch {
            await drop()
            rest()
            say("E", (error as? Oops)?.text ?? error.localizedDescription)
        }
    }

    static func allowed() async -> Bool {
        if Mouth.env["UPDRAFT_MIC"] != nil { return true }
        return await AVCaptureDevice.requestAccess(for: .audio)
    }

    /// Back to listening for the name, or to nothing.
    func rest() {
        before = []; loud = 0
        job = wanted || minded ? .name : .none
        if job == .none { close() }
    }

    func stop() async {
        guard job == .words else { return }
        guard let r = run else { rest(); return say("F") }
        job = .none
        if !wanted { close() }
        r.feed.finish()
        try? await r.analyzer.finalizeAndFinishThroughEndOfInput()
        await r.results?.value
        guard run === r else { return }
        run = nil
        say("F", r.text)
        rest()
    }

    func cancel() async {
        job = .none
        minded = false
        await drop()
        rest()
    }

    func mind() async {
        minded = true
        if job != .none { return }
        guard await Ears.allowed(), minded, job == .none else { return }
        if Ears.wireless() && Mouth.env["UPDRAFT_MIC"] == nil { minded = false; return }
        if (try? await open()) != nil, minded, job == .none { rest() }
    }

    func unmind() async {
        minded = false
        if job != .name || wanted { return }
        job = .none
        await drop()
        close()
    }

    func watch() async {
        wanted = true
        if job == .words { return }
        guard await Ears.allowed(), wanted, job != .words else { return }
        // Music through a Bluetooth headset sounds bad while its microphone is on, so that isn't worth it.
        if Ears.wireless() && Mouth.env["UPDRAFT_MIC"] == nil { return close() }
        if (try? await open()) != nil, wanted, job == .none { rest() }
    }

    func unwatch() async {
        wanted = false
        if job == .words || minded { return }
        job = .none
        await drop()
        close()
    }

    /// Another microphone, or none: start over with whatever is there now.
    func changed() {
        renewal?.cancel()
        renewal = Task {
            try? await Task.sleep(for: .milliseconds(700))
            if Task.isCancelled || (job == .none && !wanted && !minded) { return }
            let on = job
            close()
            if on == .words { try? await open() } else { job = .none; await drop(); if wanted { await watch() }; if minded { await mind() } }
        }
    }

    /// The sound goes to headphones, where the microphone hardly hears it.
    static func headphones() -> Bool {
        if let s = Mouth.env["UPDRAFT_SPEAKERS"] { return s == "0" }
        var id = AudioObjectID(0), n = UInt32(MemoryLayout<AudioObjectID>.size), kind: UInt32 = 0
        var a = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &a, 0, nil, &n, &id) == noErr else { return false }
        a.mSelector = kAudioDevicePropertyDataSource
        a.mScope = kAudioObjectPropertyScopeOutput
        n = 4
        return AudioObjectGetPropertyData(id, &a, 0, nil, &n, &kind) == noErr && kind == 0x6864706E // 'hdpn'
    }

    static func wireless() -> Bool {
        var id = AudioObjectID(0), n = UInt32(MemoryLayout<AudioObjectID>.size), kind: UInt32 = 0
        var a = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultInputDevice, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &a, 0, nil, &n, &id) == noErr else { return false }
        a.mSelector = kAudioDevicePropertyTransportType
        n = 4
        guard AudioObjectGetPropertyData(id, &a, 0, nil, &n, &kind) == noErr else { return false }
        return kind == kAudioDeviceTransportTypeBluetooth || kind == kAudioDeviceTransportTypeBluetoothLE
    }

    nonisolated func follow() {
        var a = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultInputDevice, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &a, .global()) { _, _ in Task { await self.changed() } }
        NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: nil, queue: nil) { _ in Task { await self.stalled() } }
    }
    func stalled() { if let e = engine, !e.isRunning { changed() } }

    // ---- tests ----
    /// Plays a sound file in place of the microphone, then silence.
    static func play(_ path: String, _ f: AVAudioFormat, speed: Double = 1, tail: Double = .infinity, _ out: (Bit) -> Void) async throws {
        let a = try AVAudioFile(forReading: URL(fileURLWithPath: path)), conv = AVAudioConverter(from: a.processingFormat, to: f)!
        conv.primeMethod = .none
        let t0 = Date(), n = AVAudioFrameCount(a.processingFormat.sampleRate * 0.02), end = Double(a.length) / a.processingFormat.sampleRate
        var t = 0.0
        while t < end + 0.5 + tail && !Task.isCancelled {
            let b = AVAudioPCMBuffer(pcmFormat: a.processingFormat, frameCapacity: n)!
            if t >= 0.5 && a.framePosition < a.length { try a.read(into: b, frameCount: n) }
            if b.frameLength == 0 {
                b.frameLength = n
                for i in 0..<Int(n) { b.floatChannelData![0][i] = Float.random(in: -0.0003...0.0003) }
            }
            if let o = convert(b, conv, f) { out(Bit(sound: o, level: level(b))) }
            t += 0.02
            let wait = t0.addingTimeInterval(t / speed).timeIntervalSinceNow
            if wait > 0 { try await Task.sleep(for: .seconds(wait)) }
        }
    }

    /// Transcribes a sound file through the same path as the microphone.
    func file(_ path: String) async {
        do {
            let (_, f) = try await ready()
            run = try await begin()
            job = .words
            try await Ears.play(path, f, speed: 1000, tail: 0.1) { var b = $0; b.loud = true; if let r = run { give(r, b) } }
            await stop()
        } catch { say("E", (error as? Oops)?.text ?? "\(error)") }
    }

    /// Listens for the name in a sound file, at many times the usual speed.
    func spot(_ path: String, _ speed: Double) async {
        do {
            let (_, f) = try await ready()
            wanted = true
            job = .name
            let (stream, c) = AsyncStream<Bit>.makeStream()
            let t = Task { for await b in stream { await hear(b) } }
            try await Ears.play(path, f, speed: speed, tail: 1.2 + 0.5 * speed) { c.yield($0) }
            c.finish()
            await t.value
            if job == .words { await stop() }
            job = .none
            await drop()
        } catch { say("E", "\(error)") }
    }
}

/// Updraft's mouth. The natural voice is made by Voicebox's speech engine, run by itself: no app, no window, its own settings.
/// It takes a minute or more to start, so it starts with Updraft and stays. If it's needed sooner, a recording in the same
/// voice says so, and the answer follows as soon as it can. The Mac's own voice is only for when the engine can't run at all.
/// Sentences come in while Claude is still writing. Each one is made while the one before it plays.
/// How the user wants the voice to sound.
struct Tune {
    var pitch = 0.0, speed = 1.0, tone = 0.0, echo = 0.0 // semitones, times, -1 crisp to 1 warm, 0 to 1
    var plain: Bool { pitch == 0 && speed == 1 && tone == 0 && echo == 0 }
    init(_ a: [String]) {
        let v = a.compactMap(Double.init)
        guard v.count == 4, v.allSatisfy(\.isFinite) else { return }
        pitch = min(6, max(-6, v[0])); speed = min(1.4, max(0.7, v[1])); tone = min(1, max(-1, v[2])); echo = min(1, max(0, v[3]))
    }

    /// Works the whole sentence out beforehand, which takes a few hundredths of a second.
    func apply(_ d: Data) throws -> Data {
        let base = NSTemporaryDirectory() + "updraft-tune-" + UUID().uuidString
        let from = URL(fileURLWithPath: base + "-in"), to = URL(fileURLWithPath: base + ".wav")
        defer { try? FileManager.default.removeItem(at: from); try? FileManager.default.removeItem(at: to) }
        try d.write(to: from)
        let file = try AVAudioFile(forReading: from), f = file.processingFormat
        let e = AVAudioEngine(), node = AVAudioPlayerNode(), time = AVAudioUnitTimePitch(), eq = AVAudioUnitEQ(numberOfBands: 2), room = AVAudioUnitReverb()
        time.pitch = Float(pitch * 100); time.rate = Float(speed); time.overlap = 16
        time.bypass = pitch == 0 && speed == 1
        for (b, (kind, hz, gain)) in zip(eq.bands, [(AVAudioUnitEQFilterType.lowShelf, Float(260), Float(6 * tone)), (.highShelf, 3800, Float(-6 * tone))]) {
            b.filterType = kind; b.frequency = hz; b.gain = gain; b.bypass = tone == 0
        }
        eq.globalGain = Float(-3 * abs(tone)) // room for the boost
        room.loadFactoryPreset(.mediumHall); room.wetDryMix = Float(echo * 45)
        // An echo needs two channels to come out of.
        guard let wide = AVAudioFormat(standardFormatWithSampleRate: f.sampleRate, channels: echo == 0 ? f.channelCount : 2) else { throw Oops(text: "No such sound") }
        try e.enableManualRenderingMode(.offline, format: wide, maximumFrameCount: 4096)
        let units: [AVAudioNode] = [node, time, eq] + (echo == 0 ? [] : [room])
        units.forEach(e.attach)
        for (a, b) in zip(units, units.dropFirst() + [e.mainMixerNode]) { e.connect(a, to: b, format: a === room ? wide : f) }
        try e.start()
        node.scheduleFile(file, at: nil)
        node.play()
        let total = AVAudioFramePosition((Double(file.length) / f.sampleRate / speed + 0.1 + echo * 1.2) * f.sampleRate)
        guard let b = AVAudioPCMBuffer(pcmFormat: e.manualRenderingFormat, frameCapacity: 4096) else { throw Oops(text: "No room for the voice") }
        do {
            let out = try AVAudioFile(forWriting: to, settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: f.sampleRate, AVNumberOfChannelsKey: wide.channelCount, AVLinearPCMBitDepthKey: 16])
            while e.manualRenderingSampleTime < total {
                let n = min(4096, AVAudioFrameCount(total - e.manualRenderingSampleTime))
                guard try e.renderOffline(n, to: b) == .success else { throw Oops(text: "The voice couldn't be changed") }
                try out.write(from: b)
            }
        }
        e.stop()
        return try Data(contentsOf: to)
    }
}

final class Mouth: NSObject, AVSpeechSynthesizerDelegate, @unchecked Sendable {
    enum State { case off, loading, ready }
    enum Sound { case wav(Data, String), clip(URL), mac(String) }
    static let env = ProcessInfo.processInfo.environment
    let silent = env["UPDRAFT_MUTE"] != nil // tests
    let nap = Double(env["UPDRAFT_NAP"] ?? "") // tests: close the engine after this long
    /// Runs the engine for as long as someone holds the other end of its input, then removes the 1.6 GB it unpacked.
    static let guardian = """
        D="$0"; B="$1"; shift; exec 3<&0
        mkdir -p "$D" || exit; export TMPDIR="$D"
        "$B" "$@" </dev/null >/dev/null 2>&1 3<&- & S=$!
        { read _ <&3; kill $S; } 2>/dev/null & R=$!
        wait $S; kill $R 2>/dev/null
        case "$D" in */updraft-voice-*) rm -rf "$D";; esac
        """
    let lock = NSLock()
    var engine: Process?
    var leash: Pipe? // closes when Updraft goes away, even in a crash
    var state = State.off
    var port = 0
    var excused = false // said that the voice is still loading
    var named = false // its own name is coming out of the speakers
    var tune = Tune([])
    var held = false // someone made a sound: wait and see
    var since: Date?, lines: [String] = [] // when it began to talk, and the latest it said
    /// What was heard in the first moment was said before it began.
    var talking: Bool { since.map { $0.timeIntervalSinceNow < -0.4 } ?? false }
    var saying: String { lock.withLock { lines.joined(separator: " ") } }
    func says(_ l: String) { lock.withLock { lines = lines.suffix(2) + [l] }; if since == nil { since = Date() } }
    var rest: Task<Void, Never>?
    var left = 0 // sentences not said yet
    var words: AsyncStream<String>.Continuation?
    var jobs: [Task<Void, Never>] = []
    var mac: AVSpeechSynthesizer?
    var waiting: CheckedContinuation<Void, Never>?

    /// Starts the engine while the user is still talking.
    func wake(_ voice: String) {
        rest?.cancel()
        // Slow to answer doesn't mean broken: on a full Mac it may first have to come back into memory.
        if let e = engine, e.isRunning {
            // A word nobody hears, so that happens while the user is still talking.
            if state == .ready { Task { _ = try? await make("Mm.", voice) } }
            return
        }
        close()
        start(voice)
    }

    func start(_ voice: String) {
        guard let p = launch() else { return }
        engine = p
        state = .loading
        excused = false
        Task {
            for _ in 0..<600 {
                if !p.isRunning { break }
                if await up() { break }
                try? await Task.sleep(for: .milliseconds(250))
            }
            // The first word loads the voice itself. Nobody hears it.
            let ok = (try? await make("Ready.", voice)) != nil
            if engine === p { if ok { state = .ready } else { close() } }
        }
    }

    func launch() -> Process? {
        let bins = ["/Applications", NSHomeDirectory() + "/Applications"].map { $0 + "/Voicebox.app/Contents/MacOS/voicebox-server" }
        guard let bin = bins.first(where: { FileManager.default.isExecutableFile(atPath: $0) }), let n = Mouth.freePort() else { return nil }
        let home = Mouth.env["UPDRAFT_HOME"].map { $0 + "/data" } ?? NSHomeDirectory() + "/Library/Application Support/Updraft"
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", Mouth.guardian, (Mouth.env["TMPDIR"] ?? NSTemporaryDirectory()) + "/updraft-voice-\(n)", bin, "--data-dir", home + "/voice", "--port", "\(n)"]
        let l = Pipe()
        p.standardInput = l
        p.standardOutput = FileHandle.nullDevice
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return nil }
        port = n
        leash = l
        return p
    }

    static func freePort() -> Int? {
        let s = socket(AF_INET, SOCK_STREAM, 0)
        defer { Darwin.close(s) }
        var a = sockaddr_in(), n = socklen_t(MemoryLayout<sockaddr_in>.size)
        a.sin_family = sa_family_t(AF_INET)
        a.sin_addr.s_addr = inet_addr("127.0.0.1")
        let ok = withUnsafeMutablePointer(to: &a) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(s, $0, n) == 0 && getsockname(s, $0, &n) == 0 }
        }
        return ok ? Int(UInt16(bigEndian: a.sin_port)) : nil
    }

    func up() async -> Bool {
        var q = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/health")!)
        q.timeoutInterval = 0.5
        guard let (_, r) = try? await URLSession.shared.data(for: q) else { return false }
        return (r as? HTTPURLResponse)?.statusCode == 200
    }

    func close() {
        try? leash?.fileHandleForWriting.close()
        leash = nil
        engine = nil
        state = .off
    }
    func bye() {
        guard let nap else { return }
        rest?.cancel()
        rest = Task {
            try? await Task.sleep(for: .seconds(nap))
            if !Task.isCancelled { close() }
        }
    }

    func make(_ text: String, _ voice: String) async throws -> Data {
        var q = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/v1/audio/speech")!)
        q.httpMethod = "POST"
        q.timeoutInterval = 60
        q.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let ask: [String: Any] = ["input": text, "model": "kokoro", "voice": "kokoro:" + voice, "response_format": "wav"]
        q.httpBody = try JSONSerialization.data(withJSONObject: ask)
        let (d, r) = try await URLSession.shared.data(for: q)
        guard (r as? HTTPURLResponse)?.statusCode == 200 else { throw Oops(text: "The voice couldn't say that") }
        return d
    }

    /// Made beforehand with voice/make.py.
    func recording(_ voice: String, _ name: String) -> URL? {
        Bundle.main.url(forResource: "\(voice)-\(name)", withExtension: "m4a", subdirectory: "voice")
    }

    /// Lets the user hear a voice.
    func sample(_ voice: String) {
        hush()
        guard let u = recording(voice, "hello"), let d = try? Data(contentsOf: u), let p = ready(d) else { return }
        jobs = [Task { named = true; await play(p); named = false }]
    }

    static func sentences(_ s: String) -> [String] {
        var out: [String] = []
        s.enumerateSubstrings(in: s.startIndex..., options: .bySentences) { t, _, _, _ in
            guard let t = t?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty else { return }
            // Very short sentences sound better joined to the next one.
            if let l = out.last, l.count < 25 { out[out.count - 1] = l + " " + t } else { out.append(t) }
        }
        return out
    }

    func speak(_ voice: String, _ text: String) {
        let lines = Mouth.sentences(text)
        if lines.isEmpty { return }
        if words == nil { begin(voice) }
        lock.withLock { left += lines.count }
        for l in lines { words?.yield(l) }
    }

    func begin(_ voice: String) {
        let (text, t) = AsyncStream<String>.makeStream()
        let (sound, s) = AsyncStream<Sound>.makeStream()
        words = t
        let maker = Task {
            var patience = 30
            for await l in text {
                while state == .loading && !Task.isCancelled {
                    patience -= 1
                    if patience == 0, let u = recording(voice, excused ? "look" : "wait") {
                        excused = true
                        lock.withLock { left += 1 }
                        s.yield(.clip(u))
                    }
                    try? await Task.sleep(for: .milliseconds(100))
                }
                if Task.isCancelled { return }
                var d = state == .ready ? try? await make(l, voice) : nil
                if d == nil, state == .ready, engine?.isRunning == true { d = try? await make(l, voice) }
                s.yield(d.map { .wav($0, l) } ?? .mac(l))
            }
            s.finish()
        }
        let player = Task {
            for await x in sound {
                if Task.isCancelled { return }
                switch x {
                case .wav(let d, let l):
                    named = l.lowercased().contains("draft")
                    says(l)
                    say("V", "voicebox")
                    if let p = ready(d) { await play(p) }
                case .clip(let u):
                    says("One moment. My voice is still warming up. You can wait. Almost there. Patience.")
                    say("V", "wait")
                    if let d = try? Data(contentsOf: u), let p = ready(d) { await play(p) }
                case .mac(let l):
                    says(l)
                    say("V", "mac")
                    await macSpeak(l)
                }
                named = false
                if Task.isCancelled { return }
                if lock.withLock({ left -= 1; return left == 0 }) { since = nil; say("V", "quiet") }
            }
            if !Task.isCancelled { say("Q") }
        }
        jobs = [maker, player]
    }

    /// Ready to play, with the user's own pitch, speed, tone and echo.
    func ready(_ d: Data) -> AVAudioPlayer? {
        let t = tune
        if !t.plain, let x = try? t.apply(d), let p = try? AVAudioPlayer(data: x) { return p }
        return try? AVAudioPlayer(data: d)
    }

    func play(_ p: AVAudioPlayer) async {
        p.isMeteringEnabled = true
        if silent { p.volume = 0 }
        p.play()
        var limit = Date() + p.duration * 1.2 + 2 // on a very busy Mac the sound can get stuck
        while (p.isPlaying || held) && !Task.isCancelled && Date() < limit {
            if held {
                let t = Date()
                p.pause()
                while held && !Task.isCancelled { try? await Task.sleep(for: .milliseconds(20)) }
                limit += Date().timeIntervalSince(t)
                if !Task.isCancelled { p.play() }
                continue
            }
            p.updateMeters()
            say("L", String(format: "%.3f", min(1, pow(10, p.averagePower(forChannel: 0) / 20) * 4)))
            try? await Task.sleep(for: .milliseconds(33))
        }
        p.stop()
    }

    /// That was all of the reply; Q follows once it has been said.
    func end() {
        guard let w = words else { return say("Q") }
        words = nil
        w.finish()
    }

    func hush() {
        words?.finish()
        words = nil
        for j in jobs { j.cancel() }
        jobs = []
        named = false
        held = false
        since = nil
        lock.withLock { left = 0 }
        mac?.stopSpeaking(at: .immediate)
    }

    @MainActor func macSpeak(_ t: String) async {
        let m = AVSpeechSynthesizer()
        m.delegate = self
        mac = m
        let u = AVSpeechUtterance(string: t)
        // The best English voice this Mac has; the ones made for fun don't count.
        u.voice = AVSpeechSynthesisVoice.speechVoices().filter { $0.language.hasPrefix("en") && $0.quality != .default }.max { $0.quality.rawValue < $1.quality.rawValue }
            ?? AVSpeechSynthesisVoice(language: "en-US")
        if silent { u.volume = 0 }
        await withCheckedContinuation { c in
            waiting = c
            m.speak(u)
        }
        mac = nil
    }
    func done() { let c = waiting; waiting = nil; c?.resume() }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) { done() }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, didCancel u: AVSpeechUtterance) { done() }
    func speechSynthesizer(_ s: AVSpeechSynthesizer, willSpeakRangeOfSpeechString r: NSRange, utterance: AVSpeechUtterance) { say("L", "0.700") }
}

@main struct Main {
    static func main() async {
        let mouth = Mouth(), ears = Ears(mouth)
        let args = CommandLine.arguments
        if args.count > 2, args[1] == "--status" {
            let t = SpeechTranscriber(locale: Locale(identifier: args[2]), preset: .transcription)
            say("S", "\(await AssetInventory.status(forModules: [t])) \(await SpeechTranscriber.installedLocales.map(\.identifier)) best \(String(describing: await SpeechTranscriber.supportedLocale(equivalentTo: .current)?.identifier))")
            return
        }
        if args.count > 2, args[1] == "--file" { return await ears.file(args[2]) }
        if args.count > 3, args[1] == "--spot" {
            for f in args[3...] { say("N", f); await Ears(nil).spot(f, Double(args[2]) ?? 1) }
            return
        }
        // --tune <in> <out> <pitch> <speed> <tone> <echo>
        if args.count > 7, args[1] == "--tune" {
            let t = Date()
            do { try Tune(Array(args[4...7])).apply(Data(contentsOf: URL(fileURLWithPath: args[2]))).write(to: URL(fileURLWithPath: args[3])) } catch { say("E", "\(error)") }
            return say("T", String(format: "%.2f", Date().timeIntervalSince(t)))
        }
        if args.count > 1, args[1] == "--headphones" { return say("H", "\(Ears.headphones())") }
        // --over <what it says> <parts|heard>: + and the user's words, or -
        if args.count > 3, args[1] == "--over" {
            for s in args[3...] { let p = s.components(separatedBy: "|"); say(Over.find(p, seen: 0, said: args[2], headphones: Ears.headphones()).map { "+ " + Name.after(p, $0) } ?? "-") }
            return
        }
        if args.count > 2, args[1] == "--name" {
            for s in args[2...] { let p = s.components(separatedBy: "|"); say(Name.find(p, settled: true).map { "+ " + Name.after(p, $0) } ?? "-") }
            return
        }
        ears.follow()
        do {
            for try await line in FileHandle.standardInput.bytes.lines {
                switch line {
                case "start": await ears.start()
                case "stop": await ears.stop()
                case "cancel": await ears.cancel()
                case "mute on": await ears.mute(true)
                case "mute off": await ears.mute(false)
                case "mind": await ears.mind()
                case "watch": await ears.watch()
                case "unwatch": await ears.unwatch()
                case "end": mouth.end()
                case "hush": mouth.hush()
                case "bye": mouth.bye(); await ears.unmind()
                case let l where l.hasPrefix("wake "): mouth.wake(String(l.dropFirst(5)))
                case let l where l.hasPrefix("tune "): mouth.tune = Tune(l.dropFirst(5).split(separator: " ").map(String.init))
                case let l where l.hasPrefix("try "): mouth.sample(String(l.dropFirst(4)))
                case let l where l.hasPrefix("say "):
                    let p = l.dropFirst(4).split(separator: " ", maxSplits: 1).map(String.init)
                    if p.count == 2 { mouth.speak(p[0], p[1]) }
                default: break
                }
            }
        } catch {}
        // Updraft has quit.
        mouth.hush()
        mouth.close()
    }
}
