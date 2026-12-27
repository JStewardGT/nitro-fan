#!/usr/bin/env bash
# systemd sleep hook: restore BIOS auto before suspend, ensure daemon resets cleanly on wake.
set -euo pipefail

case "${1:-}" in
    pre)
        /usr/local/bin/nitro-fan-daemon --reset-ec || true
        ;;
    post)
        # Daemon detects clock jump and re-initializes manual EC mode automatically.
        # If not running for any reason, start it.
        if ! systemctl is-active --quiet nitro-fan-daemon.service; then
            systemctl start nitro-fan-daemon.service || true
        fi
        ;;
esac
