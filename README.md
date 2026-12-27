# nitro-fan

Control de ventiladores nativo en Linux escrito en Rust para laptops **Acer Nitro (AN515-52 / AN515-51)**.

## Características

- **Control directo por EC (`/dev/port`)**: lee RPM de CPU/GPU y aplica curvas de velocidad y CoolBoost mediante los registros del Embedded Controller.
- **Sensores sin despertar la GPU**: lee temperatura de CPU vía `hwmon` (`coretemp`) y de GPU NVIDIA vía NVML solo cuando la dGPU está activa (`runtime_status`).
- **Daemon `systemd` con IPC**: servicio en segundo plano con soporte de suspensión/reanudación (`packaging/nitro-fan-sleep.sh`).
- **Icono de bandeja (`ksni` / StatusNotifierItem)**: notificaciones y control rápido desde el escritorio.
- **GUI ligera (`iced`)**: visualización y edición de curvas de ventilación.

## Estructura del workspace

- `crates/core` — configuración, protocolo IPC y lógica de curvas de ventilación.
- `crates/daemon` — servicio `nitro-fan-daemon` (EC, sensores, IPC).
- `crates/tray` — aplicación de bandeja `nitro-fan-tray`.
- `crates/gui` — interfaz gráfica `nitro-fan-gui`.
- `packaging/` — unidad `systemd`, script de sleep y archivos `.desktop`.
- `scripts/` — instalación y desinstalación (`install.sh`, `uninstall.sh`).

## Instalación

```bash
./scripts/install.sh
```

Compila el workspace en modo `release`, instala los binarios en `/usr/local/bin`, habilita `nitro-fan-daemon.service` y configura el autoarranque de la bandeja.

> **Nota**: `scripts/install.sh` deshabilita `nbfc_service` si está presente y en Bazzite desinstala `nbfc-linux` mediante `rpm-ostree`.

## Desinstalación

```bash
./scripts/uninstall.sh
```

## Licencia

MIT
