#!/usr/bin/env python3
# Makes the short recordings Updraft plays while its voice is still loading, and when a voice is picked. Needs Voicebox.
# make.py af_nicole makes only that voice's.
import json, os, socket, subprocess, sys, tempfile, time, urllib.request
HERE = os.path.dirname(os.path.abspath(__file__))
VOICES = sys.argv[1:] or ["af_heart", "af_bella", "af_sarah", "af_kore", "af_nicole", "am_michael", "am_fenrir", "bf_emma", "bm_george"]
LINES = {"hello": "Hi, I'm Updraft. This is how I sound.", "wait": "One moment. My voice is still warming up.", "look": "Almost there."}
s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close()
tmp = tempfile.mkdtemp()
p = subprocess.Popen(["/Applications/Voicebox.app/Contents/MacOS/voicebox-server", "--data-dir", tmp, "--port", str(port), "--parent-pid", str(os.getpid())], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
base = f"http://127.0.0.1:{port}"
try:
    for _ in range(400):
        try: urllib.request.urlopen(base + "/health", timeout=0.5); break
        except Exception: time.sleep(0.25)
    for v in VOICES:
        for name, text in LINES.items():
            q = json.dumps({"input": text, "model": "kokoro", "voice": "kokoro:" + v, "response_format": "wav"}).encode()
            wav = urllib.request.urlopen(urllib.request.Request(base + "/v1/audio/speech", q, {"Content-Type": "application/json"}), timeout=100).read()
            open(f"{tmp}/x.wav", "wb").write(wav)
            out = f"{HERE}/{v}-{name}.m4a"
            subprocess.run(["afconvert", "-f", "m4af", "-d", "aac", "-b", "64000", f"{tmp}/x.wav", out], check=True)
            print(os.path.basename(out), f"{len(wav) / 48000:.1f}s", os.path.getsize(out) // 1024, "KB", flush=True)
finally:
    p.terminate(); p.wait(20); subprocess.run(["rm", "-rf", tmp])
