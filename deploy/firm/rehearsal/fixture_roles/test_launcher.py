import json
import unittest
from unittest import mock
import subprocess
import launcher


class LauncherTests(unittest.TestCase):
    def test_rejects_tags_before_docker(self):
        with mock.patch.object(launcher, 'invoke') as invoke:
            with self.assertRaises(ValueError):
                launcher.run_image('--run-init', 'latest')
            invoke.assert_not_called()

    def fixture_results(self, mode, stdout, wrong_manifest=False):
        image = 'sha256:' + 'a' * 64
        manifest = 'sha256:' + 'b' * 64
        actual = [{'Image': image, 'ImageManifestDescriptor': {'digest': image if wrong_manifest else manifest},
                   'HostConfig': {'NetworkMode': 'none', 'PortBindings': {}, 'Privileged': False}}]
        outputs = [f'{image} {mode}\n'.encode(), manifest.encode(), b'container\n', json.dumps(actual).encode()]
        if not wrong_manifest:
            outputs.append(stdout)
        outputs.append(b'')
        return image, [subprocess.CompletedProcess([], 0, output, b'') for output in outputs]

    def test_runner_confines_and_checks_result(self):
        _, expected = launcher.RESULTS['--run-init']
        image, results = self.fixture_results('init', expected.encode())
        with mock.patch.object(launcher, 'invoke', side_effect=results) as invoke:
            launcher.run_image('--run-init', image)
        cmd = invoke.call_args_list[2].args[0]
        self.assertIn('--network=none', cmd)
        self.assertIn('--read-only', cmd)
        self.assertIn('--pull=never', cmd)
        self.assertEqual(cmd[-2:], [image, '--synthetic-init'])

    def test_refuses_unexpected_output(self):
        image, results = self.fixture_results('backup', b'unknown\n')
        with mock.patch.object(launcher, 'invoke', side_effect=results), self.assertRaises(ValueError):
            launcher.run_image('--run-backup', image)

    def test_wrong_platform_manifest_is_never_started_and_is_removed(self):
        image, results = self.fixture_results('init', b'', wrong_manifest=True)
        with mock.patch.object(launcher, 'invoke', side_effect=results) as invoke:
            with self.assertRaisesRegex(ValueError, 'does not match'):
                launcher.run_image('--run-init', image)
        self.assertNotIn('start', [call.args[0][1] for call in invoke.call_args_list])
        self.assertEqual(invoke.call_args.args[0], ['docker', 'rm', '-f', 'container'])


if __name__ == '__main__':
    unittest.main()
