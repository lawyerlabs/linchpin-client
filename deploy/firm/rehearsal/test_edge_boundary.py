import unittest
from unittest.mock import patch

import edge_boundary as edge


class BoundaryTests(unittest.TestCase):
    def test_status_requires_valid_http_response(self):
        self.assertEqual(edge.parse_status('HTTP/1.1 200 OK\r\n'), 200)
        for value in ('', 'garbage 200', 'HTTP/1.1 999 Nope'):
            with self.assertRaises(ValueError):
                edge.parse_status(value)

    def test_health_fails_when_upstream_stops(self):
        with patch.object(edge, 'request', return_value=502):
            with self.assertRaises(RuntimeError):
                edge.healthy('probe')

    def test_blocked_path_requires_404_not_network_error(self):
        with patch.object(edge, 'request', return_value=502):
            with self.assertRaises(RuntimeError):
                edge.expect_status('probe', '127.0.0.1', 8080, 'GET', '/internal/health', 404)


if __name__ == '__main__':
    unittest.main()
