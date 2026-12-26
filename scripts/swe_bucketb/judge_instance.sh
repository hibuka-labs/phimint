#!/usr/bin/env bash
# Phase B: judge one instance with the official SWE-bench eval + grading code.
#
#   judge_instance.sh <instance_id>
#
# - reset the repo to the base commit
# - apply the captured agent patch (same shape the official harness applies)
# - reset the test files to base (official semantics: model patch never owns
#   the test files), then apply the official test patch
# - run the official test command, capturing the log between the official
#   Start/End Test Output markers
# - hand the log to swebench.harness.grading.get_eval_report
set -uo pipefail

PKDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# python with pyarrow/datasets — the claw venv on this machine
PY="${PK_PYTHON:-$HOME/venvs/claw/bin/python}"

iid="$1"
LOGS="$HOME/swe-envs/_logs"
ENV_DIR="$HOME/swe-envs/$iid"
REPO="$ENV_DIR/repo"

# shellcheck source=$PKDIR/env.sh
source "$PKDIR/env.sh"

base=$("$PY" -c "import json;print(json.load(open('$HOME/swe-envs/MANIFEST.json'))['$iid']['base_commit'])")

# the official test patch file name differs per instance
if [ -f "$ENV_DIR/test_patch.diff" ]; then
  TPATCH="$ENV_DIR/test_patch.diff"
elif [ -f "$ENV_DIR/official-test.patch" ]; then
  TPATCH="$ENV_DIR/official-test.patch"
else
  echo "no test patch for $iid" >&2
  exit 2
fi

# the test files the official patch touches
TFILES_LIST=$(git -C "$REPO" apply --numstat "$TPATCH" 2>/dev/null | awk '{print $NF}')

# per-instance prep (build) — the official eval scripts build before the
# Start Test Output marker, so the build output stays outside the parsed log
prep_cmd() {
  case "$iid" in
    fmtlib__fmt-2310)
      echo "cmake -B \$BUILD -S . && cmake --build \$BUILD --parallel \$(sysctl -n hw.ncpu) --target format-test"
      ;;
    fmtlib__fmt-3750)
      # The official Linux image's compiler defaults to C++17, so
      # format_test.join_bytes (behind __cpp_lib_byte) is compiled there and
      # is in the manifest's PASS_TO_PASS. Apple clang defaults lower: without
      # the flag join_bytes never builds and the grader marks it broken on
      # every patch.
      echo "cmake -B \$BUILD -S . -DCMAKE_CXX_STANDARD=17 && cmake --build \$BUILD --parallel \$(sysctl -n hw.ncpu) --target format-test"
      ;;
    projectlombok__lombok-3486)
      echo "ant -f $ENV_DIR/swe-instance.ant.xml test.compile"
      ;;
    redis__redis-11734)
      echo 'make -j$(sysctl -n hw.ncpu) CFLAGS="-DMAC_OS_X_VERSION_10_6=__MAC_10_6"'
      ;;
    *) : ;;
  esac
}

# per-instance official test command
test_cmd() {
  case "$iid" in
    astral-sh__ruff-15309)
      echo "cargo test --package ruff_linter 'f52'"
      ;;
    fmtlib__fmt-2310|fmtlib__fmt-3750)
      echo "ctest --test-dir \$BUILD -V -R format-test"
      ;;
    google__gson-2158)
      echo "mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testByteSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testShortSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testIntSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testLongSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testFloatSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testDoubleSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testPrimitiveIntegerAutoboxedSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testPrimitiveIntegerAutoboxedInASingleElementArraySerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testReallyLongValuesSerialization && mvn test -B -pl gson -Dtest=com.google.gson.functional.PrimitiveTest#testPrimitiveLongAutoboxedSerialization"
      ;;
    django__django-12273)
      echo "./tests/runtests.py --verbosity 2 --settings=test_sqlite --parallel 1 model_inheritance_regress"
      ;;
    django__django-12325)
      echo "./tests/runtests.py --verbosity 2 --settings=test_sqlite --parallel 1 invalid_models_tests migrations.test_state"
      ;;
    django__django-12406)
      echo "./tests/runtests.py --verbosity 2 --settings=test_sqlite --parallel 1 model_forms"
      ;;
    redis__redis-11734)
      echo "(TERM=dumb ./runtest --durable --single unit/bitops) | cat"
      ;;
    sphinx-doc__sphinx-8638)
      echo "tox --current-env -epy39 -v -- tests/test_domain_py.py"
      ;;
    sphinx-doc__sphinx-9461)
      echo "tox --current-env -epy39 -v -- tests/test_domain_py.py tests/test_ext_autodoc_autoclass.py tests/test_ext_autodoc_autoproperty.py"
      ;;
    facebook__docusaurus-10309)
      echo "yarn test packages/docusaurus-plugin-content-docs/src/client/__tests__/docsClientUtils.test.ts --verbose"
      ;;
    preactjs__preact-3567)
      echo "COVERAGE=false BABEL_NO_MODULES=true npx karma start karma.conf.js --single-run --grep=\"hooks/test/browser/useEffect.test.js\""
      ;;
    fastlane__fastlane-19207)
      # Ruby 3.3 prints a DidYouMean deprecation warning on stdout ahead of the
      # JSON; select the JSON row instead of blind line slicing (tail -n +2
      # leaves jq parsing the warning -> 0 parsed tests, patch_applied=false).
      echo "FASTLANE_SKIP_UPDATE_CHECK=1 bundle exec rspec ./fastlane/spec/actions_specs/zip_spec.rb --no-color --format json 2>/dev/null | grep '^{' | jq -r '.examples[] | \"\\(.description) - \\(.id) - \\(.status)\"'"
      ;;
    fluent__fluentd-4311)
      echo "bundle exec ruby test/config/test_system_config.rb -v -n '/rotate_age/'"
      ;;
    jekyll__jekyll-9141)
      echo "bundle exec ruby -I test test/test_site.rb -v -n \"/static files/\""
      ;;
    projectlombok__lombok-3486)
      echo "ant -f $ENV_DIR/swe-instance.ant.xml test.instance"
      ;;
    *)
      echo "unknown instance $iid" >&2
      return 1
      ;;
  esac
}

# reset
git -C "$REPO" checkout -f "$base" -- . >/dev/null 2>&1
git -C "$REPO" reset --hard "$base" >/dev/null 2>&1
git -C "$REPO" clean -fd >/dev/null 2>&1

# apply the agent patch
applied=0
if [ -s "$LOGS/$iid.patch" ]; then
  if git -C "$REPO" apply --whitespace=nowarn "$LOGS/$iid.patch" >/dev/null 2>&1; then
    applied=1
  else
    echo "AGENT PATCH DID NOT APPLY: $iid" >&2
  fi
fi

# official semantics: the model patch never owns the test files
for f in $TFILES_LIST; do
  [ -n "$f" ] && git -C "$REPO" checkout "$base" -- "$f" 2>/dev/null
done

# apply the official test patch
if ! git -C "$REPO" apply --whitespace=nowarn "$TPATCH" >/dev/null 2>&1; then
  echo "TEST PATCH DID NOT APPLY: $iid" >&2
fi

export BUILD="$ENV_DIR/build"

pk_env "$iid"
cd "$REPO" || exit 1

PREP=$(prep_cmd)
if [ -n "$PREP" ]; then
  printf '%s\n' "$PREP" > "$LOGS/$iid.prep.sh"
  bash "$LOGS/$iid.prep.sh" > "$LOGS/$iid.build.log" 2>&1
fi

# The command runs from a script file, not `eval`: with eval the xtrace line
# would carry every -Dtest= of a && chain on ONE line, and the official maven
# parser pairs trace lines with BUILD lines one-to-one — the extra line shifts
# the pairing and drops the last test from the status map.
CMD=$(test_cmd)
printf '%s\n' "$CMD" > "$LOGS/$iid.testcmd.sh"
{
  echo ": '>>>>> Start Test Output'"
  bash -x "$LOGS/$iid.testcmd.sh"
  echo "EXIT_CODE=$?"
  echo ": '>>>>> End Test Output'"
} > "$LOGS/$iid.test.log" 2>&1

# restore the test files
for f in $TFILES_LIST; do
  [ -n "$f" ] && git -C "$REPO" checkout "$base" -- "$f" 2>/dev/null
done

"$PY" $PKDIR/judge.py "$iid" "$LOGS/$iid.test.log" "$LOGS/$iid.patch" \
  > "$LOGS/$iid.verdict.json" 2>"$LOGS/$iid.judge.err"
rc=$?

# reset for the next instance
git -C "$REPO" checkout -f "$base" -- . >/dev/null 2>&1
git -C "$REPO" reset --hard "$base" >/dev/null 2>&1
git -C "$REPO" clean -fd >/dev/null 2>&1

echo "[$iid] applied=$applied judge_rc=$rc $(head -c 200 "$LOGS/$iid.verdict.json" 2>/dev/null)"
