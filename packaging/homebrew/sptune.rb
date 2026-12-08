class Sptune < Formula
  desc "A terminal user interface for Spotify"
  homepage "https://proxylat.github.io/sptune/"
  version "3.1.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/proxylat/sptune/releases/download/v#{version}/sptune-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_SHA256_FROM_SHA256SUMS"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/proxylat/sptune/releases/download/v#{version}/sptune-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_SHA256_FROM_SHA256SUMS"
    end
    on_arm do
      url "https://github.com/proxylat/sptune/releases/download/v#{version}/sptune-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_SHA256_FROM_SHA256SUMS"
    end
  end

  def install
    bin.install "sptune"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/sptune --version")
  end
end
