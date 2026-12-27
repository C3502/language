import json
import pathlib
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github" / "workflows" / "release.yml"


def extract_run_fields(run_json: str):
    run = json.loads(run_json)
    return {key: run.get(key) or "" for key in
            ("head_sha", "status", "conclusion", "path", "event", "head_branch")}


class ReleaseWorkflowParsingTests(unittest.TestCase):
    def test_nullable_conclusion_does_not_shift_fields(self):
        fields = extract_run_fields(json.dumps({
            "head_sha": "abc", "status": "in_progress", "conclusion": None,
            "path": ".github/workflows/CI.yml", "event": "push", "head_branch": "main",
        }))
        self.assertEqual(fields["conclusion"], "")
        self.assertEqual(fields["path"], ".github/workflows/CI.yml")
        self.assertEqual(fields["event"], "push")

    def test_completed_success_run_is_accepted(self):
        fields = extract_run_fields(json.dumps({
            "head_sha": "abc", "status": "completed", "conclusion": "success",
            "path": ".github/workflows/CI.yml", "event": "workflow_dispatch", "head_branch": "",
        }))
        self.assertEqual(fields["status"], "completed")
        self.assertEqual(fields["conclusion"], "success")
        self.assertEqual(fields["path"], ".github/workflows/CI.yml")

    def test_workflow_uses_individual_nullable_field_extraction(self):
        text = WORKFLOW.read_text()
        self.assertIn("run_json=\"$(gh api", text)
        self.assertIn("jq -r '.conclusion // \"\"'", text)
        self.assertNotIn("IFS=$'\\t' read -r head_sha status conclusion path event head_branch", text)


if __name__ == "__main__":
    unittest.main()
