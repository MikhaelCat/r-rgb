# Maintainer: MikhaelCat <mikhaelcat@users.noreply.github.com>
pkgname=rrgb
pkgver=2.2.0
pkgrel=1
pkgdesc="Universal low-overhead Rust RGB lighting controller for all Linux keyboards"
arch=('x86_64' 'aarch64')
url="https://github.com/MikhaelCat/r-rgb"
license=('LicenseRef-AllRightsReserved')
depends=('glibc' 'gtk4' 'libadwaita')
makedepends=('cargo' 'git')
optdepends=(
  'openrgb: Optional OpenRGB SDK bridge for additional RGB devices'
  'pipewire-utils: Real-time FFT audio spectrum visualizer'
)
provides=('rrgb')
conflicts=('rrgb-bin')
source=("git+https://github.com/MikhaelCat/r-rgb.git#tag=v${pkgver}")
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
  install -Dm644 "packaging/rrgb-daemon.service" "$pkgdir/usr/lib/systemd/user/rrgb-daemon.service"
  install -Dm644 "packaging/rrgb-restore.service" "$pkgdir/usr/lib/systemd/system/rrgb-restore.service"
  install -Dm644 "packaging/com.mikhaelcat.rrgb.desktop" "$pkgdir/usr/share/applications/com.mikhaelcat.rrgb.desktop"
  install -Dm644 "packaging/com.mikhaelcat.rrgb.metainfo.xml" "$pkgdir/usr/share/metainfo/com.mikhaelcat.rrgb.metainfo.xml"
  install -Dm644 "assets/com.mikhaelcat.rrgb.svg" "$pkgdir/usr/share/icons/hicolor/scalable/apps/com.mikhaelcat.rrgb.svg"

  # Shell completions
  "target/release/rrgb" completions bash | install -Dm644 /dev/stdin "$pkgdir/usr/share/bash-completion/completions/rrgb"
  "target/release/rrgb" completions zsh  | install -Dm644 /dev/stdin "$pkgdir/usr/share/zsh/site-functions/_rrgb"
  "target/release/rrgb" completions fish | install -Dm644 /dev/stdin "$pkgdir/usr/share/fish/vendor_completions.d/rrgb.fish"

  install -Dm644 "LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 "README.md" "$pkgdir/usr/share/doc/$pkgname/README.md"
}
