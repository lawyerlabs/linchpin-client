"""Local, synthetic-only HTTP probe model; not a deployment probe."""
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread


def is_sender_refusal(status):
    return status == 404


def synthetic_http_checks(*, outage=False, sender_status=404):
    # This server and its ephemeral loopback port are created here, never supplied
    # by a caller. No DNS, redirects, credentials, or external endpoints.
    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            if self.path == '/health':
                status, body = 200, b'ok'
            elif self.path == '/assets/boot.js' and not outage:
                status, body = 200, b'synthetic viewer'
            else:
                status, body = 503, b'unavailable'
            self.send_response(status)
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            self.send_response(sender_status)
            self.send_header('Content-Length', '0')
            self.end_headers()

    server = ThreadingHTTPServer(('127.0.0.1', 0), Fixture)
    server.timeout = 1
    thread = Thread(target=server.serve_forever, kwargs={'poll_interval': 0.01}, daemon=True)
    thread.start()

    def request(method, path):
        conn = http.client.HTTPConnection('127.0.0.1', server.server_port, timeout=1)
        try:
            conn.request(method, path)
            response = conn.getresponse()
            body = response.read(4097)
            return (response.status, body) if len(body) <= 4096 else (0, b'')
        except (OSError, http.client.HTTPException):
            return 0, b''
        finally:
            conn.close()

    try:
        live = request('GET', '/health') == (200, b'ok')
        viewer = request('GET', '/assets/boot.js') == (200, b'synthetic viewer')
        refused = is_sender_refusal(request('POST', '/api/v1/devices/enrol')[0])
        return {'process_live': live, 'viewer': viewer, 'sender_refused': refused,
                'synthetic_operation': live and viewer and refused,
                'authenticated_in_namespace': False, 'deployment_ready': False}
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)
