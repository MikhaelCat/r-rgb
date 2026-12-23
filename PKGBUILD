# Maintainer: MikhaelCat <mikhaelcat@users.noreply.github.com>
pkgname=rrgb
pkgver=2.0.0
pkgrel=1
pkgdesc="Universal high-performance Rust RGB keyboard controller for Linux (SteelSeries, MSI, Razer, Logitech, Corsair, Wooting, QMK/VIA, OpenRGB, Sysfs)"
arch=('x86_64' 'aarch64')
url="https://github.com/MikhaelCat/r-rgb"
license=('MIT' 'Apache-2.0')
depends=('glibc' 'gtk4' 'libadwaita')
makedepends=('cargo')
optdepends=(
  'openrgb: OpenRGB SDK bridge for 1,000+ additional RGB keyboards'
  'pipewire-utils: Real-time FFT audio spectrum visualizer'
)
provides=('rrgb')
conflicts=('rrgb-bin')
source=("git+https://github.com/MikhaelCat/r-rgb.git")
sha256sums=('SKIP')

build() {
  cd "$srcdir/r-rgb"
  cargo build --release --locked
}

check() {
  cd "$srcdir/r-rgb"
  cargo test --release --locked
}

package() {
  cd "$srcdir/r-rgb"

  install -Dm755 "target/release/rrgb" "$pkgdir/usr/bin/rrgb"
  install -Dm644 "packaging/50-rrgb.rules" "$pkgdir/usr/lib/udev/rules.d/50-rrgb.rules"
  install -Dm644 "packaging/rrgb.service" "$pkgdir/usr/lib/systemd/user/rrgb.service"
  install -Dm644 "packaging/rrgb-restore.service" "$pkgdir/usr/lib/systemd/system/rrgb-restore.service"

  # Shell completions
  "target/release/rrgb" completions bash | install -Dm644 /dev/stdin "$pkgdir/usr/share/bash-completion/completions/rrgb"
  "target/release/rrgb" completions zsh  | install -Dm644 /dev/stdin "$pkgdir/usr/share/zsh/site-functions/_rrgb"
  "target/release/rrgb" completions fish | install -Dm644 /dev/stdin "$pkgdir/usr/share/fish/vendor_completions.d/rrgb.fish"

  install -Dm644 "LICENSE-MIT" "$pkgdir/usr/share/licenses/$pkgname/LICENSE-MIT"
  install -Dm644 "LICENSE-APACHE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE-APACHE"
  install -Dm644 "README.md" "$pkgdir/usr/share/doc/$pkgname/README.md"
}
