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
  version "0.20.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.2/phimint-0.20.2-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.2/phimint-0.20.2-darwin-aarch64.tar.gz"
      sha256 "a6fe6de9f126c532641c24c7dbc5e8d63b77b083415a12873ef413f0750d4e88"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.2/phimint-0.20.2-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.2/phimint-0.20.2-darwin-x86_64.tar.gz"
      sha256 "66375c495d62b82ef78d103ce4520e252b566f7e79c98a67d0f28704b79b21ee"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.2/phimint-0.20.2-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.2/phimint-0.20.2-linux-aarch64.tar.gz"
      sha256 "74ba728e808c19d5f524d6fffdf89ce09df70c2607c9ba0478995f4f8d96fbb1"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.20.2/phimint-0.20.2-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.20.2/phimint-0.20.2-linux-x86_64.tar.gz"
      sha256 "3aee874b359e1dfba5a5a7ac6e35bed77d139548b6adbda123c49baadac60441"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
