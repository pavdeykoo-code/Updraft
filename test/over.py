#!/usr/bin/env python3
# Talking over Updraft's real voice, muted, with sound files as the microphone. About two minutes, mostly loading the voice.
import os, subprocess, sys, tempfile, threading, time, wave, array
APP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../Updraft.app/Contents/MacOS/updraft-ears")
V, tmp, bad = "af_heart", tempfile.mkdtemp(), []
LONG = ["Okay, that's done, I made a baseplate and put the word hello in the sky for you.", "It took a little longer than I wanted, because the first version kept falling through the floor.", "Next we could add a door, a few trees, and maybe a dragon."]
def aiff(name, voice, text):
    subprocess.run(["say", "-v", voice, "-o", f"{tmp}/{name}.wav", "--data-format=LEI16@24000", text], check=True)
    return array.array("h", wave.open(f"{tmp}/{name}.wav").readframes(10**8))
def save(name, *tracks):
    out = array.array("h", [0]) * max(int(at * 24000) + len(s) for at, s, _ in tracks)
    for at, s, g in tracks:
        for i, x in enumerate(s): k = int(at * 24000) + i; out[k] = max(-32768, min(32767, out[k] + int(x * g)))
    w = wave.open(f"{tmp}/{name}.wav", "wb"); w.setnchannels(1); w.setsampwidth(2); w.setframerate(24000); w.writeframes(out.tobytes()); w.close()
user, own, hm = aiff("u", "Daniel", "Wait, make the floor red instead"), aiff("o", "Samantha", " ".join(LONG)), aiff("h", "Daniel", "Hmm")
save("user", (3, user, 1)); save("own", (0.2, own, .5)); save("both", (0.2, own, .3), (4, user, 1)); save("hm", (3, hm, .6)); save("silence", (0, own[:100], 0))
def case(name, mic, speakers, cut, *first):
    env = dict(os.environ, UPDRAFT_MUTE="1", UPDRAFT_HOME=f"{tmp}/{name}", TMPDIR=tmp + "/", UPDRAFT_MIC=f"{tmp}/{mic}.wav", UPDRAFT_SPEAKERS=speakers)
    p = subprocess.Popen([APP], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
    log, t0 = [], time.time()
    threading.Thread(target=lambda: [log.append((time.time() - t0, l.strip())) for l in p.stdout], daemon=True).start()
    def tell(*a): p.stdin.write("\n".join(a) + "\n"); p.stdin.flush()
    def when(f, secs):
        end = time.time() + secs
        while time.time() < end:
            for t, l in list(log):
                if f(l): return t
            time.sleep(.01)
    tell("tune -3.00 0.90 0.50 0.40", *[f"say {V} {l}" for l in LONG], "end")
    talk = when(lambda l: l in ("V voicebox", "V mac"), 60); tell(*first, "mind"); at = time.time() - t0
    b = when(lambda l: l[0] in "BQ", 40); hit = any(l == "B" for _, l in log); ok = hit == cut
    text = ""
    if hit:
        time.sleep(2.5); tell("stop"); when(lambda l: l[0] == "F", 5); text = [l for _, l in log if l[0] in "FP"][-1]
        after = any(t > b + .2 and l[0] == "V" for t, l in log)
        if mic in ("user", "both"): ok = ok and "red" in text and "baseplate" not in text and not after
    print("PASS" if ok else "FAIL", name, f"| stopped {b - at - (.5 + (3 if mic == 'user' else 4)):.2f}s after the first word, heard: {text}" if hit and mic in ("user", "both") else text, flush=True)
    if mic in ("user", "hm") and not first:
        m, h = [next((t for t, l in log if l == k), None) for k in "MH"] # the sound file began; the voice paused
        quick = h is not None and h - m - 3.5 < .7
        print("PASS" if quick else "FAIL", f"  and it goes quiet at once: {h - m - 3.5:.2f}s after the sound began" if h else "  no pause"); ok = ok and quick
        if not hit and h:
            again = next((t - h for t, l in log if l[0] == "L" and t > h + .3), None); print("PASS" if again else "FAIL", f"  and goes on {again:.1f}s later" if again else "  never went on"); ok = ok and bool(again)
        elif h: print(f"  sure of it {b - m - 3.5:.2f}s after")
    ok or bad.append(name); p.stdin.close(); p.wait(15)
runs = [("talking over it stops it, on headphones", "user", "0", True), ("a hmm doesn't", "hm", "0", False), ("muted, talking doesn't", "user", "0", False, "mute on"), ("silence doesn't", "silence", "0", False),
        ("its own voice through speakers doesn't", "own", "1", False), ("talking over it through speakers stops it", "both", "1", True)]
for r in runs:
    if len(sys.argv) < 2 or r[1] in sys.argv[1:]: case(*r)
subprocess.run(["rm", "-rf", tmp]); sys.exit(bool(bad))
