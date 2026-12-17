import unittest
import readiness


class ReadinessTests(unittest.TestCase):
    def test_outage_makes_synthetic_operation_non_ready_while_live(self):
        self.assertTrue(readiness.synthetic_http_checks()['synthetic_operation'])
        result = readiness.synthetic_http_checks(outage=True)
        self.assertTrue(result['process_live'])
        self.assertFalse(result['synthetic_operation'])
        self.assertFalse(result['deployment_ready'])

    def test_sender_must_be_refused_not_any_error(self):
        self.assertTrue(readiness.synthetic_http_checks()['sender_refused'])
        self.assertFalse(readiness.synthetic_http_checks(sender_status=500)['sender_refused'])
        self.assertFalse(readiness.synthetic_http_checks(sender_status=200)['sender_refused'])

    def test_unavailable_evidence_is_never_ready(self):
        result = readiness.synthetic_http_checks()
        self.assertFalse(result['authenticated_in_namespace'])
        self.assertFalse(result['deployment_ready'])


if __name__ == '__main__':
    unittest.main()
