# Homebrew formula for phimint.
#
#   brew install hibuka-labs/phimint/phimint
#
# Source of truth: hibuka-labs/phimint (Formula/phimint.rb). Synced to the tap
# repository hibuka-labs/homebrew-phimint by deploy/release.sh at every release.
# The version, URLs and sha256 values below are rewritten at release — do not
# hand-edit them.
class Phimint < Formula
  desc "Terminal AI coding agent built on phi-agent"
  homepage "https://github.com/hibuka-labs/phimint"
  version "0.18.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.18.0/phimint-0.18.0-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.18.0/phimint-0.18.0-darwin-aarch64.tar.gz"
      sha256 "01803a05f67c0fea0ad79de19fd16b86be7b1914a72d3d6e81247832bebc81cd"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.18.0/phimint-0.18.0-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.18.0/phimint-0.18.0-darwin-x86_64.tar.gz"
      sha256 "d67f18fee1d0f760a7afe8fa31e1acbb2100a710089eb4f0a0782dd0dea577e6"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.18.0/phimint-0.18.0-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.18.0/phimint-0.18.0-linux-aarch64.tar.gz"
      sha256 "5a94537f11413442c6a122a934ac5533a74d41b329e64a3bbbb2f1ac0770505d"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.18.0/phimint-0.18.0-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.18.0/phimint-0.18.0-linux-x86_64.tar.gz"
      sha256 "1e7f2d50b5b8ef9363734c449a3576494ed93f5b0d86cdae6bd589b2c7f2d654"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
