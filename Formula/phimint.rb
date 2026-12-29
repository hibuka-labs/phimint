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
  version "0.20.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.0/phimint-0.20.0-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.0/phimint-0.20.0-darwin-aarch64.tar.gz"
      sha256 "bd65530644f3815078eb1a343136fbdc627c63890041f2d286f235e39e8259be"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.0/phimint-0.20.0-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.0/phimint-0.20.0-darwin-x86_64.tar.gz"
      sha256 "1afb8191cc1242bfc702acac45fa5dbbc9e697c1e76aef88fe8cf50a6039d848"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.0/phimint-0.20.0-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.0/phimint-0.20.0-linux-aarch64.tar.gz"
      sha256 "4aa5b887423fc7be4126be9b0d4aa1f0a7cd2e47028328210fd7008e843ec544"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.0/phimint-0.20.0-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.0/phimint-0.20.0-linux-x86_64.tar.gz"
      sha256 "cb132ac4bc548a98ac3dee6fc5b3f43c10a50658ddf2a1c0fc49469ba33620a6"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
