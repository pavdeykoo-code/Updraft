#!/usr/bin/python3
# Local stand-in for the Claude API: asks for the tool named in the message, then reports its result.
import json, os, time, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
TRY = {"Bash": {"command":"/usr/bin/touch updraft-was-here && echo updraft-$((40+2))"}, "mcp__mac__wait": {"seconds":0.1}, "mcp__team__remember": {"fact":"Likes orange"},
    "mcp__team__ask": {"jobs":[{"agent":"Coder","message":"hello"}]}, "mcp__browser__open": {"url":"http://127.0.0.1:8932/"}, "mcp__browser__read": {}, "mcp__demo__echo": {"text":"hello"}, "LONG": {"jobs":[{"agent":"Coder","message":"take a while"}]}}
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_HEAD(self): self.send_response(200); self.end_headers()
    def do_GET(self): self.send_response(404); self.end_headers()
    def do_POST(self):
        b = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if "count_tokens" in self.path or "messages" not in self.path:
            self.send_response(200); self.end_headers(); self.wfile.write(b'{"input_tokens":1}'); return
        res, tool = [], None
        if os.environ.get("API_DUMP"):
            with open(os.environ["API_DUMP"], "a") as f: f.write(json.dumps([[m["role"], m["content"]] for m in b["messages"]])+"\n")
        print("TOOLS", " ".join(sorted(t["name"] for t in b.get("tools", []))), flush=True)
        # Only the agent that was asked to take a while; the one waiting for it has a tool call in its messages.
        if "take a while" in json.dumps(b["messages"]) and '"type": "tool_use"' not in json.dumps(b["messages"]): time.sleep(70)
        for m in reversed(b["messages"]):
            blocks = m["content"] if isinstance(m["content"], list) else [{"type": "text", "text": m["content"]}]
            res = [x for x in blocks if x["type"] == "tool_result"]
            tool = next((t for t in TRY for x in blocks if x["type"] == "text" and "try:" + t in x["text"]), None)
            if m["role"] == "user" and (res or tool): break
        if tool: res = []  # a new request can arrive together with the previous result
        if res: c, d, stop = {"type":"text","text":""}, {"type":"text_delta","text":"tool said: " + json.dumps(res[0]["content"])}, "end_turn"
        elif tool:
            i = TRY[tool]; tool = "mcp__team__ask" if tool == "LONG" else tool
            c, d, stop = {"type":"tool_use","id":"toolu_"+uuid.uuid4().hex,"name":tool,"input":{}}, {"type":"input_json_delta","partial_json":json.dumps(i)}, "tool_use"
        else: c, d, stop = {"type":"text","text":""}, {"type":"text_delta","text":"ok" + (", with the earlier chat" if "<earlier-chat>" in json.dumps(b["messages"]) else "")}, "end_turn"
        ev = [{"type":"message_start","message":{"id":"msg_"+uuid.uuid4().hex,"type":"message","role":"assistant","model":b.get("model","x"),"content":[],"stop_reason":None,"stop_sequence":None,"usage":{"input_tokens":1,"output_tokens":1}}},
              {"type":"content_block_start","index":0,"content_block":c},{"type":"content_block_delta","index":0,"delta":d},{"type":"content_block_stop","index":0},
              {"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":None},"usage":{"output_tokens":1}},{"type":"message_stop"}]
        self.send_response(200); self.send_header("content-type","text/event-stream"); self.end_headers()
        for e in ev: self.wfile.write(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n".encode())
ThreadingHTTPServer(("127.0.0.1", 8931), H).serve_forever()
