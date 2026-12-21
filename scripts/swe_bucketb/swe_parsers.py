"""Load the official SWE-bench 5.0.2 harness modules straight off the wheel cache.

The upstream package lives in the uv cache but its package __init__ drags in
docker/unidiff, which this venv does not have. We register the real upstream
modules (constants, types, log_parsers, infra_failure, grading) under their
canonical names so the official parsing and grading code runs unmodified.
"""
import importlib.util
import os
import sys
import types

SW = "/Users/kangzengchen/.cache/uv/archive-v0/MGhxwoW5xV04o_HX/swebench"


def _load(name, path, pkg_path=None):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _register_packages():
    sweb = types.ModuleType("swebench")
    sweb.__path__ = [SW]
    sys.modules.setdefault("swebench", sweb)

    hpkg = types.ModuleType("swebench.harness")
    hpkg.__path__ = [os.path.join(SW, "harness")]
    sys.modules.setdefault("swebench.harness", hpkg)

    lpkg = types.ModuleType("swebench.harness.log_parsers")
    lpkg.__path__ = [os.path.join(SW, "harness", "log_parsers")]
    sys.modules.setdefault("swebench.harness.log_parsers", lpkg)

    # swebench.utils: only ansi_escape is needed by the javascript parsers.
    utils = types.ModuleType("swebench.utils")
    import re as _re

    utils.ansi_escape = lambda text: _re.compile(r"\x1B(?:[@-Z\\-_]|\[[0-?]*[ -/]*[@-~])").sub("", text)
    sys.modules["swebench.utils"] = utils

    # real upstream modules
    consts = _load(
        "swebench.harness.constants",
        os.path.join(SW, "harness", "constants", "__init__.py"),
    )
    sys.modules["swebench.harness.constants"] = consts
    _load("swebench.types", os.path.join(SW, "types.py"))
    _load("swebench.harness.infra_failure", os.path.join(SW, "harness", "infra_failure.py"))
    # log_parsers package init pulls every parser submodule in
    _load(
        "swebench.harness.log_parsers",
        os.path.join(SW, "harness", "log_parsers", "__init__.py"),
    )
    return sys.modules["swebench.harness.log_parsers"]


PARSERS = _register_packages()


def grading():
    if "swebench.harness.grading" not in sys.modules:
        _load("swebench.harness.grading", os.path.join(SW, "harness", "grading.py"))
    return sys.modules["swebench.harness.grading"]


def types_mod():
    return sys.modules["swebench.types"]


def constants():
    return sys.modules["swebench.harness.constants"]
