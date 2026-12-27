#!/usr/bin/env bash
set -euo pipefail

echo "==> Deteniendo bandeja y GUI de NitroFan..."
pkill -f '/usr/local/bin/nitro-fan-tray' 2>/dev/null || true
pkill -f '/usr/local/bin/nitro-fan-gui' 2>/dev/null || true

echo "==> Deteniendo servicio nitro-fan-daemon y restaurando BIOS Auto..."
sudo systemctl disable --now nitro-fan-daemon.service 2>/dev/null || true
if [ -x /usr/local/bin/nitro-fan-daemon ]; then
    sudo /usr/local/bin/nitro-fan-daemon --reset-ec || true
fi

echo "==> Eliminando archivos instalados..."
sudo rm -f /usr/local/bin/nitro-fan-daemon \
           /usr/local/bin/nitro-fan-tray \
           /usr/local/bin/nitro-fan-gui \
           /etc/systemd/system/nitro-fan-daemon.service \
           /etc/systemd/system-sleep/nitro-fan
sudo systemctl daemon-reload

rm -f "$HOME/.local/share/applications/nitro-fan.desktop" \
      "$HOME/.config/autostart/nitro-fan-tray.desktop"

echo "Desinstalación completada. Los ventiladores han vuelto al control automático del BIOS."
