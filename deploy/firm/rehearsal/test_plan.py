import copy
import unittest

import plan


class RehearsalPlanTests(unittest.TestCase):
    def test_fixed_fixture_maps_all_roles_and_stays_unready(self):
        result = plan.make_plan(plan.fixture_images())
        plan.validate(result, plan.fixture_images())
        self.assertFalse(result['ready'])
        with self.assertRaisesRegex(ValueError, 'NON-READY'):
            plan.require_ready(result)
        self.assertEqual(result['services']['tailscale-staff']['image'],
                         result['services']['tailscale-recipient']['image'])

    def test_compose_draft_uses_verified_vector_and_has_no_ports_or_build(self):
        images = plan.fixture_images()
        compose = plan.compose_draft(images)
        self.assertEqual(set(compose), {'services'})
        services = compose['services']
        self.assertEqual({s['image'] for s in services.values()},
                         {image['reference'] for image in images})
        self.assertEqual(services['tailscale-staff']['image'], services['tailscale-recipient']['image'])
        self.assertTrue(all('ports' not in s and 'build' not in s for s in services.values()))
        self.assertTrue(all(s['pull_policy'] == 'never' for s in services.values()))

    def test_role_and_reference_drift_are_rejected(self):
        for change in ('order', 'missing', 'mutable', 'foreign', 'extra'):
            images = copy.deepcopy(plan.fixture_images())
            if change == 'order':
                images[0], images[1] = images[1], images[0]
            elif change == 'missing':
                images.pop()
            elif change == 'mutable':
                images[0]['reference'] = 'example.invalid/staff:latest'
            elif change == 'foreign':
                images[0]['reference'] = images[0]['reference'].replace('a' * 64, '0' * 64)
            else:
                images.append(images[0])
            with self.subTest(change=change), self.assertRaises(ValueError):
                plan.make_plan(images)

    def test_rendered_service_and_topology_drift_are_rejected(self):
        for change in ('image', 'port', 'binding', 'mount', 'health', 'role', 'ready'):
            result = plan.make_plan(plan.fixture_images())
            if change == 'image':
                result['services']['auth']['image'] = result['services']['share']['image']
            elif change == 'port':
                result['services']['auth']['ports'] = ['8080:8080']
            elif change == 'binding':
                result['bindings']['auth-private'] = result['bindings']['linchpin-web']
            elif change == 'mount':
                result['services']['share']['mounts'].append('/:/host')
            elif change == 'health':
                result['services']['backup']['health'] = 'healthy'
            elif change == 'role':
                result['services']['init']['role'] = 'share'
            else:
                result['ready'] = True
            with self.subTest(change=change), self.assertRaises(ValueError):
                plan.validate(result, plan.fixture_images())

    def test_no_unverified_export_implies_signature_acceptance(self):
        result = plan.make_plan(plan.fixture_images())
        self.assertEqual(result['signature_status'], 'not-verified-by-planner')
        self.assertEqual(result['services']['init']['health'], 'unavailable')
        self.assertEqual(result['services']['backup']['health'], 'unavailable')


if __name__ == '__main__':
    unittest.main()
