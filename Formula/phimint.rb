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
  version "0.17.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.17.0/phimint-0.17.0-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.17.0/phimint-0.17.0-darwin-aarch64.tar.gz"
      sha256 "4f00da42d99b3bfb3c50eb03492e6a2a594ee3d135f235cdf994a70a1d81c25b"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.17.0/phimint-0.17.0-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.17.0/phimint-0.17.0-darwin-x86_64.tar.gz"
      sha256 "616b862221a03f560767947ece0a005b7a3f5d31f73575171e9ed9671ad8ca67"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.17.0/phimint-0.17.0-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.17.0/phimint-0.17.0-linux-aarch64.tar.gz"
      sha256 "70adad7cfdde84319dd0260a9783fac7215fc9ef8945710ad70d4f51008591e8"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.17.0/phimint-0.17.0-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.17.0/phimint-0.17.0-linux-x86_64.tar.gz"
      sha256 "95419a78a37be6b4694d1dd118c17b7016aeaf6c85e0b2d9f66e28fc318ae3f7"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
