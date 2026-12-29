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
  version "0.20.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.1/phimint-0.20.1-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.1/phimint-0.20.1-darwin-aarch64.tar.gz"
      sha256 "0d9db003954b8399b546ae42d2a68d27b872c73c549aff2446896b8d370a2129"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.1/phimint-0.20.1-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.1/phimint-0.20.1-darwin-x86_64.tar.gz"
      sha256 "9bd22011dde747adc718cad3af9748f0fde1e6b7f646c5ab7c1f016aa00eee28"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.1/phimint-0.20.1-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.1/phimint-0.20.1-linux-aarch64.tar.gz"
      sha256 "7360ce7998fcaa5d57e08a4ba486a2e699cdce151ccf110c31a553368b8fef7e"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.1/phimint-0.20.1-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.1/phimint-0.20.1-linux-x86_64.tar.gz"
      sha256 "ad4b4734aa5e84749ac46f37e41f2dde1ba1254e4903887affa58ca3d8c20471"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
