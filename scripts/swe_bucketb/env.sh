#!/usr/bin/env bash
# Per-instance toolchain environment.
#
# The official SWE-bench container has each language toolchain on PATH, so the
# agent can run the test suite itself. Locally each instance needs its own
# setup (venv / nvm / JDK / cmake / ruby). These are the same exports the
# local run_test_impl.sh uses, so the agent's shell and the judge see the
# same toolchain the env was built for.
pk_env() {
  local iid="$1"
  local env_dir="$HOME/swe-envs/$iid"
  case "$iid" in
    django__django-12273|django__django-12325|django__django-12406)
      export PATH="$env_dir/venv/bin:$PATH"
      export LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 PYTHONIOENCODING=utf8 LANGUAGE=en_US:en
      ;;
    sphinx-doc__sphinx-8638|sphinx-doc__sphinx-9461)
      export PATH="$env_dir/venv/bin:$PATH"
      export PYTEST_ADDOPTS="${PYTEST_ADDOPTS:--rA}"
      export PYTHONWARNINGS='all,ignore::ImportWarning:importlib._bootstrap_external,ignore::DeprecationWarning:site,ignore::DeprecationWarning:distutils,ignore::DeprecationWarning:pip._vendor.packaging.version'
      ;;
    facebook__docusaurus-10309|preactjs__preact-3567)
      export NVM_DIR="$HOME/.nvm"
      # shellcheck disable=SC1091
      . "$NVM_DIR/nvm.sh"
      nvm use 18 >/dev/null 2>&1
      ;;
    preactjs__preact-3567)
      export CHROME_BIN="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
      ;;
    astral-sh__ruff-15309)
      export PATH="$HOME/.cargo/bin:$PATH"
      export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.83-aarch64-apple-darwin}"
      ;;
    fmtlib__fmt-2310|fmtlib__fmt-3750)
      export PATH="$HOME/.local/bin:$PATH"
      ;;
    fastlane__fastlane-19207|fluent__fluentd-4311|jekyll__jekyll-9141)
      export PATH="/opt/homebrew/opt/ruby@3.3/bin:$PATH"
      export BUNDLER_VERSION=2.2.17
      # fastlane's spec_helper.rb requires `xcode-select -p` to contain
      # "Contents/Developer" (the official Linux Docker skips that check).
      if [ "$iid" = "fastlane__fastlane-19207" ]; then
        export FASTLANE_SKIP_UPDATE_CHECK=1
        export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
      fi
      ;;
    google__gson-2158|projectlombok__lombok-3486)
      export JAVA_HOME="$env_dir/jdk11"
      export PATH="$JAVA_HOME/bin:$PATH"
      ;;
  esac
}
