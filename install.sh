#!/bin/bash
set -euo pipefail

USER_MODE=0
FORCE_BUILD=0
PREFIX="${PREFIX:-/usr/local}"

for arg in "$@"; do
  case "$arg" in
    --user) USER_MODE=1 ;;
    --build) FORCE_BUILD=1 ;;
    *) echo "Usage: $0 [--user] [--build]"; exit 1 ;;
  esac
done

if [ "$USER_MODE" -eq 1 ]; then
  BIN_DIR="${HOME}/.local/bin"
  APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
  UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
else
  BIN_DIR="$PREFIX/bin"
  APP_DIR="$PREFIX/share/applications"
  ICON_DIR="$PREFIX/share/icons/hicolor/scalable/apps"
  UNIT_DIR="/etc/systemd/user"
fi

if [ "$FORCE_BUILD" -eq 0 ] && [ -x "./rrgb" ]; then
  SRC_BIN="./rrgb"
  echo "==> Using prebuilt binary ./rrgb..."
else
  echo "==> Building rrgb release binary..."
  cargo build --release --locked
  SRC_BIN="target/release/rrgb"
fi

echo "==> Installing binary to $BIN_DIR/rrgb..."
install -Dm755 "$SRC_BIN" "$BIN_DIR/rrgb"

RULES_SRC="packaging/50-rrgb.rules"
[ -f "$RULES_SRC" ] || RULES_SRC="50-rrgb.rules"
SVC_SRC="packaging/rrgb.service"
[ -f "$SVC_SRC" ] || SVC_SRC="rrgb.service"
DAEMON_SRC="packaging/rrgb-daemon.service"
[ -f "$DAEMON_SRC" ] || DAEMON_SRC="rrgb-daemon.service"
RESTORE_SRC="packaging/rrgb-restore.service"
[ -f "$RESTORE_SRC" ] || RESTORE_SRC="rrgb-restore.service"
DESK_SRC="packaging/com.mikhaelcat.rrgb.desktop"
[ -f "$DESK_SRC" ] || DESK_SRC="com.mikhaelcat.rrgb.desktop"
ICON_SRC="assets/com.mikhaelcat.rrgb.svg"
[ -f "$ICON_SRC" ] || ICON_SRC="com.mikhaelcat.rrgb.svg"
META_SRC="packaging/com.mikhaelcat.rrgb.metainfo.xml"
[ -f "$META_SRC" ] || META_SRC="com.mikhaelcat.rrgb.metainfo.xml"

[ -f "$DESK_SRC" ] && install -Dm644 "$DESK_SRC" "$APP_DIR/com.mikhaelcat.rrgb.desktop"
[ -f "$ICON_SRC" ] && install -Dm644 "$ICON_SRC" "$ICON_DIR/com.mikhaelcat.rrgb.svg"
[ -f "$DAEMON_SRC" ] && install -Dm644 "$DAEMON_SRC" "$UNIT_DIR/rrgb-daemon.service"
[ -f "$SVC_SRC" ] && install -Dm644 "$SVC_SRC" "$UNIT_DIR/rrgb.service"

if [ "$USER_MODE" -eq 0 ]; then
  echo "==> Installing shell completions (bash, zsh, fish)..."
  install -d /usr/share/bash-completion/completions /usr/share/zsh/site-functions /usr/share/fish/vendor_completions.d
  "$BIN_DIR/rrgb" completions bash > /usr/share/bash-completion/completions/rrgb 2>/dev/null || true
  "$BIN_DIR/rrgb" completions zsh  > /usr/share/zsh/site-functions/_rrgb 2>/dev/null || true
  "$BIN_DIR/rrgb" completions fish > /usr/share/fish/vendor_completions.d/rrgb.fish 2>/dev/null || true

  [ -f "$META_SRC" ] && install -Dm644 "$META_SRC" "$PREFIX/share/metainfo/com.mikhaelcat.rrgb.metainfo.xml"

  if [ -f "$RULES_SRC" ]; then
    echo "==> Installing udev rules for RGB controllers..."
    install -Dm644 "$RULES_SRC" /etc/udev/rules.d/50-rrgb.rules
    udevadm control --reload 2>/dev/null || true
    udevadm trigger 2>/dev/null || true
  fi

  if [ -f "$RESTORE_SRC" ]; then
    install -Dm644 "$RESTORE_SRC" /etc/systemd/system/rrgb-restore.service
  fi

  systemctl daemon-reload 2>/dev/null || true
  systemctl enable rrgb-restore.service 2>/dev/null || true
  systemctl --global enable rrgb-daemon.service 2>/dev/null || true
else
  systemctl --user daemon-reload 2>/dev/null || true
  systemctl --user enable --now rrgb-daemon.service 2>/dev/null || true
fi

echo "==> Installation complete! Try running: rrgb check"
