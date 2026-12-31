#!/usr/bin/env python3
"""给 mock_server.py 加上 https：把 127.0.0.1:443 收到的请求转到 目录/port 里写的端口。只在 real_install.sh 里用，以 root 运行。

用法：https_front.py 目录（里面有 cert.pem、key.pem、port）
"""
import http.client, os, ssl, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

d = sys.argv[1]
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(os.path.join(d, "cert.pem"), os.path.join(d, "key.pem"))


class Front(BaseHTTPRequestHandler):
    def setup(self):  # 在各自的线程里握手，不挡住别的连接
        self.request = context.wrap_socket(self.request, server_side=True)
        super().setup()

    def log_message(self, *args):
        pass

    def do_GET(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        inner = http.client.HTTPConnection("127.0.0.1", int(open(os.path.join(d, "port")).read()))
        inner.request(self.command, self.path, body or None, {"Content-Type": self.headers.get("Content-Type", "")})
        r = inner.getresponse()
        data = r.read()
        self.send_response(r.status)
        self.send_header("Content-Type", r.headers.get("Content-Type", ""))
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_HEAD = do_POST = do_GET


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):  # 等它启动时的连接不握手
        pass


Server(("127.0.0.1", 443), Front).serve_forever()
