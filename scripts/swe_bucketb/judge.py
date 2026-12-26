"""Official judge for one local SWE-bench instance.

Runs the official SWE-bench 5.0.2 grading code (swebench.harness.grading
.get_eval_report) against a test log produced by the adapted official eval
script. No homegrown criteria: the verdict is the upstream `resolved` flag.

usage: judge.py <instance_id> <test_log> [<agent_patch>]
"""
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import swe_parsers as sp  # noqa: E402

ENV = os.path.expanduser("~/swe-envs")
MAN = json.load(open(os.path.join(ENV, "MANIFEST.json")))

# MANIFEST stores the v1-era parser name; the upstream registry uses the
# parse_log_* spelling.
LOG_PARSER = {
    "parse_django": "parse_log_django",
    "parse_pytest": "parse_log_pytest",
}

# eval_type: the multilingual dataset rows carry pass_and_fail; the two
# SWE-bench_Verified rows (django, sphinx) predate the field and the upstream
# harness scores them fail_only (F2P only).
EVAL_TYPE = {
    "django__django-12273": "fail_only",
    "django__django-12325": "fail_only",
    "django__django-12406": "fail_only",
    "sphinx-doc__sphinx-8638": "fail_only",
    "sphinx-doc__sphinx-9461": "fail_only",
}
DEFAULT_EVAL_TYPE = "pass_and_fail"


def judge(iid, log_path, patch_path=None):
    meta = MAN[iid]
    types_mod = sp.types_mod()
    grading = sp.grading()

    parser_name = LOG_PARSER.get(meta["log_parser"], meta["log_parser"])
    if parser_name not in sp.PARSERS.PARSER_REGISTRY:
        raise KeyError(f"{iid}: parser {parser_name} not in upstream registry")

    spec = types_mod.TestSpec(
        instance_id=iid,
        image="",
        eval_script_list=[],
        repo=meta["repo"],
        version=meta.get("version", ""),
        FAIL_TO_PASS=list(meta["FAIL_TO_PASS"]),
        PASS_TO_PASS=list(meta["PASS_TO_PASS"]),
        log_parser=parser_name,
        eval_type=EVAL_TYPE.get(iid, DEFAULT_EVAL_TYPE),
    )

    patch_text = ""
    if patch_path and os.path.exists(patch_path):
        patch_text = open(patch_path, errors="replace").read()
    prediction = {
        "instance_id": iid,
        "model_name_or_path": "phimint-face-lite",
        "model_patch": patch_text,
    }

    # Upstream's pytest parser matches lines that START with PASSED/FAILED;
    # the repo's own tox.ini forces `pytest --color yes`, so the log carries
    # ANSI escapes that hide the status word. Strip them (upstream ships
    # swebench.utils.ansi_escape for exactly this) into a sibling file and
    # judge that. The raw log stays as the evidence file.
    raw = open(log_path, errors="replace").read()
    plain = re.sub(r"\x1B(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~])", "", raw)
    plain_path = log_path + ".plain"
    if plain != raw:
        with open(plain_path, "w") as f:
            f.write(plain)
        log_path = plain_path

    report = grading.get_eval_report(
        test_spec=spec,
        prediction=prediction,
        test_log_path=log_path,
        include_tests_status=True,
    )
    r = report.get(iid, {})
    out = {
        "instance_id": iid,
        "resolved": bool(r.get("resolved")),
        "patch_exists": r.get("patch_exists"),
        "patch_applied": r.get("patch_successfully_applied"),
        "infra_failure": r.get("infra_failure", False),
        "infra_failure_reason": r.get("infra_failure_reason"),
        "eval_type": spec.eval_type,
        "log_parser": parser_name,
        "f2p_total": len(spec.FAIL_TO_PASS),
        "p2p_total": len(spec.PASS_TO_PASS),
    }
    ts = r.get("tests_status") or {}
    f2p = ts.get("FAIL_TO_PASS") or {}
    p2p = ts.get("PASS_TO_PASS") or {}
    out["f2p_success"] = f2p.get("success", [])
    out["f2p_failure"] = f2p.get("failure", [])
    out["p2p_broken"] = p2p.get("failure", [])
    out["p2p_success_count"] = len(p2p.get("success", []))
    return out


if __name__ == "__main__":
    iid = sys.argv[1]
    log_path = sys.argv[2]
    patch_path = sys.argv[3] if len(sys.argv) > 3 else None
    print(json.dumps(judge(iid, log_path, patch_path), indent=1))
