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
  version "0.16.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.16.0/phimint-0.16.0-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.16.0/phimint-0.16.0-darwin-aarch64.tar.gz"
      sha256 "e02eaf85c9d7c86e605668e728b2c7d0eb6826bb028ef0557dc02aad8cc95359"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.16.0/phimint-0.16.0-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.16.0/phimint-0.16.0-darwin-x86_64.tar.gz"
      sha256 "10af5873bf44ae046fc32b98890ffb41a9e66711e171542635b15e5ea3931bad"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.16.0/phimint-0.16.0-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.16.0/phimint-0.16.0-linux-aarch64.tar.gz"
      sha256 "75d4461e2a76de1ed1d5ffaec147ddf937111ca61decc9a1256f3100d7e074b8"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.16.0/phimint-0.16.0-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.16.0/phimint-0.16.0-linux-x86_64.tar.gz"
      sha256 "cb34b1e0bb8852521c6601f6dafc17a24c419b4e934d70d3a53188d4ca6aa309"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
