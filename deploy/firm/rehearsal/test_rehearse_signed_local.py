import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from local_oci import ROLES
from rehearse_signed_local import MARKER, check_container, read_local_ids, verify_output


class SignedLocalTests(unittest.TestCase):
    def test_requires_unique_immutable_ids_for_all_roles(self):
        with tempfile.TemporaryDirectory() as directory:
            catalogue = Path(directory) / 'images.tsv'
            lines = [f'{role}\tdisposable-{role}\tsha256:{index:064x}' for index, role in enumerate(ROLES, 1)]
            catalogue.write_text('\n'.join(lines), encoding='ascii')
            self.assertEqual(set(read_local_ids(catalogue)), set(ROLES))
            catalogue.write_text('\n'.join(lines[:-1] + [lines[0]]), encoding='ascii')
            with self.assertRaises(ValueError):
                read_local_ids(catalogue)

    def test_matching_local_image_id_does_not_excuse_wrong_platform_manifest(self):
        actual = [{'Image': 'local-index', 'ImageManifestDescriptor': {'digest': 'other-platform'},
                   'HostConfig': {'Privileged': False, 'PortBindings': {}}}]
        with patch('rehearse_signed_local.capture') as docker:
            docker.return_value.stdout = json.dumps(actual).encode()
            with self.assertRaisesRegex(RuntimeError, 'differ'):
                check_container('fixture', 'local-index', 'signed-manifest')

    def test_verifier_output_must_match_and_not_be_ambiguous(self):
        measured = [{'role': role, 'reference': f'example.invalid/{role}'} for role in ROLES]
        marker = MARKER + json.dumps(measured)
        verify_output('running test\n' + marker + '\nok', measured)
        for output in ('no useful output', marker + '\n' + marker,
                       MARKER + json.dumps(list(reversed(measured)))):
            with self.subTest(output=output), self.assertRaises(ValueError):
                verify_output(output, measured)


if __name__ == '__main__':
    unittest.main()
