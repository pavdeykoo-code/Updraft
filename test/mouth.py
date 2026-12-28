#!/usr/bin/env python3
# Updraft's voice for real, at zero volume, from a cold start until the speech engine has closed again. Takes a minute or two.
# mouth.py quit checks that the engine never stays behind; that takes seconds.
import glob, os, signal, subprocess, sys, tempfile, threading, time
APP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../Updraft.app/Contents/MacOS/updraft-ears")
V, tmp, bad = "af_heart", tempfile.mkdtemp(), []
def check(name, ok): print("PASS" if ok else "FAIL", name, flush=True); ok or bad.append(name)
class Helper:
    def __init__(self):
        env = dict(os.environ, UPDRAFT_MUTE="1", UPDRAFT_NAP="2", UPDRAFT_HOME=tmp, TMPDIR=tmp + "/")
        self.p = subprocess.Popen([APP], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
        self.log, self.t0 = [], time.time()
        threading.Thread(target=self.read, daemon=True).start()
    def read(self):
        for l in self.p.stdout: self.log.append((self.now(), l.strip()))
    def now(self): return time.time() - self.t0
    def tell(self, *lines):
        t = self.now()
        for l in lines: self.p.stdin.write(l + "\n")
        self.p.stdin.flush(); return t
    def when(self, want, since, secs):
        end = time.time() + secs
        while time.time() < end:
            for t, l in list(self.log):
                if t >= since and l == want: return t
            time.sleep(0.01)
    def since(self, t): return [l for a, l in list(self.log) if a >= t and l[0] != "L"]
def engines(): return subprocess.run(["pgrep", "-f", "voicebox-server --data-dir " + tmp], capture_output=True, text=True).stdout.split()
gone = lambda: not engines() and not glob.glob(tmp + "/updraft-voice-*")
def soon(ok, secs):
    end = time.time() + secs
    while time.time() < end and not ok(): time.sleep(0.05)
    return ok()
# mouth.py quit: Updraft quits, or its helper crashes, while the engine is still starting.
if sys.argv[1:] == ["quit"]:
    for name, stop in [("quitting Updraft", lambda x: x.p.stdin.close()), ("a crash", lambda x: (x.p.send_signal(signal.SIGKILL), x.p.wait()))]:
        x = Helper(); x.tell("wake " + V); time.sleep(3.5); up = engines(); files = glob.glob(tmp + "/updraft-voice-*/_MEI*"); stop(x); t = time.time()
        check(f"{name} closes the engine and cleans up", bool(up) and bool(files) and soon(gone, 10)); print(f"  within {time.time() - t:.1f}s")
        time.sleep(1); check("and it stays closed", gone())
    for p in engines(): os.kill(int(p), signal.SIGTERM)
    subprocess.run(["rm", "-rf", tmp]); sys.exit(bool(bad))
h = Helper()
a = h.tell("wake " + V, f"say {V} Sure, I'm opening Roblox Studio now.", f"say {V} It's a big app.", "end")
b = h.when("V wait", a, 8)
check("while the voice loads, a recording in the same voice says so", b is not None)
c, d = h.when("V voicebox", a, 110), h.when("Q", a, 125)
check("then the natural voice says the whole answer", c is not None and d is not None and d > c and h.since(a).count("V voicebox") == 2)
check("and the Mac's robot voice is never heard", not any(l == "V mac" for _, l in h.log))
print(f"  ready within {c:.0f}s" if c else h.log)
a = h.tell(f"say {V} Okay, that's done. I made a baseplate and put the word hello in the sky.")
b = h.when("V voicebox", a, 15)
check("says when it has run out of words but the reply isn't over", h.when("V quiet", b or 0, 15) is not None and "Q" not in h.since(a))
print(f"  first words {b - a:.2f}s after the text" if b else h.log)
a = h.tell(f"say {V} All set."); h.tell("end")
check("says when everything has been said", h.when("Q", a, 15) is not None)
check("sends loudness for the moving bars", sum(l[0] == "L" and float(l[2:]) > 0.05 for _, l in h.log) > 50)
a = h.tell(f"say {V} This is a long sentence that you are about to cut off because you want to say something else to me."); h.when("V voicebox", a, 15); time.sleep(0.4)
a = h.tell("hush"); time.sleep(1.0)
check("cutting in stops it at once", not any(t > a + 0.15 for t, _ in h.log))
a = h.tell("end"); check("nothing to say means it's your turn", h.when("Q", a, 1) is not None)
a = h.tell("try bf_emma"); time.sleep(0.8)
check("a voice can be tried from its recording", any(t > a and float(l[2:]) > 0.05 for t, l in h.log if l[0] == "L") and not h.since(a))
print("  the engine uses", subprocess.run(f"ps -o rss= -p {','.join(engines())} | awk '{{s+=$1}} END{{print int(s/1024)}}'", shell=True, capture_output=True, text=True).stdout.strip(), "MB")
h.tell("bye"); check("closes the engine again afterwards, and cleans up after it", not soon(gone, 1) and soon(gone, 10))
h.p.stdin.close(); time.sleep(0.5); subprocess.run(["rm", "-rf", tmp])
sys.exit(bool(bad))
