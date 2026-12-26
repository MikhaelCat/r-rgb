#!/bin/bash
set -euo pipefail

USER_MODE=0
PREFIX="${PREFIX:-/usr/local}"

for arg in "$@"; do
  case "$arg" in
    --user) USER_MODE=1 ;;
    *) echo "Usage: $0 [--user]"; exit 1 ;;
  esac
done

if [ "$USER_MODE" -eq 1 ]; then
  systemctl --user disable --now rrgb-daemon.service 2>/dev/null || true
  systemctl --user disable rrgb.service 2>/dev/null || true
  rm -f "${HOME}/.local/bin/rrgb"
  rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/applications/com.mikhaelcat.rrgb.desktop"
  rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/com.mikhaelcat.rrgb.svg"
  rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/rrgb-daemon.service"
  rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/rrgb.service"
  systemctl --user daemon-reload 2>/dev/null || true
else
  systemctl disable --now rrgb-restore.service 2>/dev/null || true
  systemctl --global disable rrgb-daemon.service 2>/dev/null || true
  systemctl --global disable rrgb.service 2>/dev/null || true
  rm -f "$PREFIX/bin/rrgb"
  rm -f "$PREFIX/share/applications/com.mikhaelcat.rrgb.desktop"
  rm -f "$PREFIX/share/icons/hicolor/scalable/apps/com.mikhaelcat.rrgb.svg"
  rm -f "$PREFIX/share/metainfo/com.mikhaelcat.rrgb.metainfo.xml"
  rm -f /etc/systemd/user/rrgb-daemon.service /etc/systemd/user/rrgb.service /etc/systemd/system/rrgb-restore.service
  rm -f /etc/udev/rules.d/50-rrgb.rules
  rm -f /usr/share/bash-completion/completions/rrgb /usr/share/zsh/site-functions/_rrgb /usr/share/fish/vendor_completions.d/rrgb.fish
  udevadm control --reload 2>/dev/null || true
  systemctl daemon-reload 2>/dev/null || true
fi

echo "==> rrgb removed cleanly (user config preserved in ~/.config/rrgb)."
