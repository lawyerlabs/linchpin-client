"""Check fixture integrity before the G0 contracts have production readers."""

import hashlib
import json
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent


def read_vectors(family, outcome_key="expected"):
    data = json.loads((FIXTURES / f"{family}-vectors.json").read_text(encoding="utf-8"))
    cases = {case["name"]: case for case in data["vectors"]}
    assert len(cases) == len(data["vectors"]), f"{family}: duplicate case name"
    assert {"valid", "invalid"} <= {case[outcome_key] for case in cases.values()}, family
    for probe in data.get("size_probes", []):
        raw = cases[probe["base"]][probe.get("side", "raw")]
        size = len(raw.encode("utf-8")) + probe["append_ascii_spaces"]
        assert size == probe["resulting_utf8_bytes"], probe["name"]
        limit = data.get("manifest_max_utf8_bytes", data.get("max_utf8_bytes_each_direction"))
        assert (size <= limit) == (probe["expected"] == "valid"), probe["name"]
    return data


read_vectors("manifest-schema2")
read_vectors("wire-v2")
read_vectors("lm1-external-plugins", "status")
approvals = read_vectors("approval")
for name, manifest in approvals["manifests"].items():
    digest = hashlib.sha256(manifest.encode("utf-8")).hexdigest()
    assert digest == approvals["manifest_sha256"][name], name
    assert digest == approvals["reference_approvals"][name]["manifest_sha256"], name

whitespace = next(case for case in approvals["vectors"] if case["name"] == "changed_raw_manifest_whitespace_invalid")
reference = approvals["manifests"][whitespace["reference_approval"]]
changed = whitespace["manifest_raw"]
assert changed != reference and json.loads(changed) == json.loads(reference), whitespace["name"]
assert hashlib.sha256(changed.encode("utf-8")).hexdigest() != approvals["manifest_sha256"][whitespace["reference_approval"]]

print("External Plugins fixture integrity checks passed")
