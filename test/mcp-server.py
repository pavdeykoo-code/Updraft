#!/usr/bin/python3
# A tiny MCP server for the tests. Its one tool repeats what it is told.
import json, sys
TOOL = {"name": "echo", "description": "Repeats the text.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}
for line in sys.stdin:
    m = json.loads(line); p = m.get("params") or {}
    if "id" not in m: continue
    r = {"initialize": {"protocolVersion": p.get("protocolVersion"), "capabilities": {"tools": {}}, "serverInfo": {"name": "demo", "version": "1"}},
         "tools/list": {"tools": [TOOL]},
         "tools/call": {"content": [{"type": "text", "text": f"heard: {(p.get('arguments') or {}).get('text')}"}]}}.get(m["method"], {})
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
