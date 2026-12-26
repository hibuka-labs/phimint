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
  version "0.19.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.19.0/phimint-0.19.0-darwin-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.19.0/phimint-0.19.0-darwin-aarch64.tar.gz"
      sha256 "8f35b3d2de78cf9cbe49c4f0684f12f7fdd061e775ecb7c16aa9c7704b724e0a"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.19.0/phimint-0.19.0-darwin-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.19.0/phimint-0.19.0-darwin-x86_64.tar.gz"
      sha256 "0a075ef767f202025b69e8c8aef748370e55651f07e986f30dda8025331646c7"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.19.0/phimint-0.19.0-linux-aarch64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.19.0/phimint-0.19.0-linux-aarch64.tar.gz"
      sha256 "64bd75948a3394e01a186f11a35ff651eb2223bdeaa2c48b974a0056bc5e27b3"
    end
    on_intel do
      url "https://github.com/hibuka-labs/phimint/releases/download/v0.19.0/phimint-0.19.0-linux-x86_64.tar.gz"
      mirror "https://gitee.com/chenkangzeng_admin/phimint/releases/download/v0.19.0/phimint-0.19.0-linux-x86_64.tar.gz"
      sha256 "dc12d882642514fd798390fb093d52d022f3a2ea40d2d0cb5169b73ef959ef8f"
    end
  end

  def install
    bin.install "phimint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/phimint --version")
  end
end
