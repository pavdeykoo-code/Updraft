#!/usr/bin/python3
# Two small web pages for the browser test.
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
HOME = """<title>Shop</title><h1>Lamp shop</h1><p>We have 3 lamps.</p><p style="display:none">HIDDEN WORDS</p>
<a href="/lamp" target="_blank">Orange lamp</a>
<form action="/found"><input name="q" placeholder="Search lamps"><select name="size"><option>Small</option><option>Large</option></select><button>Go</button></form>
<input type="password" aria-label="Password"><input name="cardnumber" aria-label="Card number">
<button onclick="document.getElementById('n').textContent='Added to bag'">Add</button><p id="n"></p><p id="drawn"></p><script>requestAnimationFrame(() => document.getElementById('drawn').textContent = 'Frames run')</script>
<button onclick="alert('Careful')">Warn</button><button onclick="document.getElementById('n').textContent = confirm('Sure?') ? 'Went ahead' : 'Left it'">Ask</button><script>window.__updraft={els:[document.body]}</script>"""
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        u = urlparse(self.path); q = parse_qs(u.query)
        b = HOME if u.path == "/" else "<title>Lamp</title><h1>The orange lamp</h1>" if u.path == "/lamp" else f"<title>Found</title><p>You searched for {q.get('q')} in {q.get('size')}</p>"
        self.send_response(200); self.send_header("content-type", "text/html"); self.end_headers(); self.wfile.write(b.encode())
ThreadingHTTPServer(("127.0.0.1", 8932), H).serve_forever()
