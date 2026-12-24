#!/bin/sh
# Print the Homebrew formula: release/formula.sh 0.1.0 directory-with-archives
set -eu
version=$1
dist=$2

url() {
  echo "https://github.com/dzyga-lang/dzyga/releases/download/v$version/dzyga-$version-$1.tar.gz"
}

sha() {
  cut -d' ' -f1 "$dist/dzyga-$version-$1.tar.gz.sha256"
}

# Count the sums before printing: without an archive the script fails and prints no empty one.
mac_arm=$(sha aarch64-apple-darwin)
mac_intel=$(sha x86_64-apple-darwin)
linux_arm=$(sha aarch64-unknown-linux-musl)
linux_intel=$(sha x86_64-unknown-linux-musl)

cat <<RUBY
class Dzyga < Formula
  desc "Programming language with Ruby-like syntax"
  homepage "https://github.com/dzyga-lang/dzyga"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "$(url aarch64-apple-darwin)"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$(url x86_64-apple-darwin)"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$(url aarch64-unknown-linux-musl)"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$(url x86_64-unknown-linux-musl)"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install "dzyga"
  end

  test do
    (testpath/"hello.dzg").write "puts \"hello\"\n"
    assert_equal "hello\n", shell_output("#{bin}/dzyga run hello.dzg")
  end
end
RUBY
