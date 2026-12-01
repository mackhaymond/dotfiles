import http.server, sys, threading, time
LOG = []
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    timeout = float(sys.argv[2]) if len(sys.argv) > 2 else None  # idle keep-alive timeout
    def reply(self, body=b"", code=200):
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        LOG.append(("GET", self.path)); print("GET", self.path, flush=True)
        if self.path == "/query/device-info":
            self.reply(b"<device-info><serial-number>FAKE1</serial-number><user-device-name>Fake</user-device-name><power-mode>PowerOn</power-mode></device-info>")
        elif self.path == "/query/active-app":
            self.reply(b"<active-app><app>Roku</app></active-app>")
        elif self.path == "/query/media-player":
            self.reply(b"<player state='close'/>")
        elif self.path == "/query/apps":
            self.reply(b"<apps><app id='54000'>Bloomberg</app></apps>")
        else:
            self.reply(b"", 404)
    def do_POST(self):
        print("POST", self.path, flush=True)
        self.reply(b"")
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
