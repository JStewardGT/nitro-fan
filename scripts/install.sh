#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

if [ "$(id -u)" -eq 0 ]; then
    echo "Ejecuta este script como usuario normal (pedirá sudo solo cuando sea necesario)." >&2
    exit 1
fi

echo "==> [1/6] Compilando nitro-fan en modo release..."
cd "$ROOT_DIR"
cargo build --release --workspace

echo "==> [2/6] Deteniendo y deshabilitando nbfc_service (si existe)..."
if systemctl list-unit-files nbfc_service.service >/dev/null 2>&1; then
    sudo systemctl disable --now nbfc_service.service || true
fi

echo "==> [3/6] Desinstalando nbfc-linux en Bazzite (si está instalado)..."
if rpm -q nbfc-linux >/dev/null 2>&1; then
    sudo rpm-ostree uninstall nbfc-linux || echo "Aviso: no se pudo programar la desinstalación automática de nbfc-linux."
    NBFC_REMOVED=1
else
    NBFC_REMOVED=0
fi

echo "==> [4/6] Instalando binarios en /usr/local/bin y servicios systemd..."
sudo install -D -m 0755 target/release/nitro-fan-daemon /usr/local/bin/nitro-fan-daemon
sudo install -D -m 0755 target/release/nitro-fan-tray /usr/local/bin/nitro-fan-tray
sudo install -D -m 0755 target/release/nitro-fan-gui /usr/local/bin/nitro-fan-gui
sudo install -D -m 0644 packaging/nitro-fan-daemon.service /etc/systemd/system/nitro-fan-daemon.service
sudo install -D -m 0755 packaging/nitro-fan-sleep.sh /etc/systemd/system-sleep/nitro-fan

sudo systemctl daemon-reload
sudo systemctl enable nitro-fan-daemon.service
sudo systemctl restart nitro-fan-daemon.service

echo "==> [5/6] Instalando accesos directos y autoarranque de usuario..."
mkdir -p "$HOME/.local/share/applications" "$HOME/.config/autostart"
install -m 0644 packaging/nitro-fan.desktop "$HOME/.local/share/applications/nitro-fan.desktop"
install -m 0644 packaging/nitro-fan-tray.desktop "$HOME/.config/autostart/nitro-fan-tray.desktop"

echo "==> [6/6] Iniciando icono de bandeja (nitro-fan-tray)..."
pkill -f '/usr/local/bin/nitro-fan-tray' 2>/dev/null || true
nohup /usr/local/bin/nitro-fan-tray >/dev/null 2>&1 &

echo ""
echo "Instalación completada."
echo "Estado del servicio:"
sudo systemctl --no-pager --lines=5 status nitro-fan-daemon.service || true
if [ "$NBFC_REMOVED" -eq 1 ]; then
    echo ""
    echo "Nota: nbfc-linux ya está detenido y marcado para desinstalarse con rpm-ostree."
    echo "      Su eliminación completa del disco se aplicará en el próximo reinicio."
fi
