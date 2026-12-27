#!/usr/bin/env bash
# Drive the IronKey live ISO's GUI in QEMU (UEFI, virtio-gpu, USB tablet).
#
#   vm.sh start ISO [DISK.img]   boot (state lives in $IK_VM_DIR, default /tmp/ironkey-vm)
#   vm.sh shot NAME              screendump to $IK_VM_DIR/NAME.png
#   vm.sh click X Y              left-click at screen pixel (1280x800)
#   vm.sh type TEXT [noret]      type TEXT via sendkey (+ Enter unless noret)
#   vm.sh stop
#
# The first click after boot is sometimes lost; click twice if nothing happens.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
D="${IK_VM_DIR:-/tmp/ironkey-vm}"; mkdir -p "$D"
OVMF=/usr/share/edk2/x64
case "${1:-}" in
start)
    cp "$OVMF/OVMF_VARS.4m.fd" "$D/vars.fd"; rm -f "$D/v.mon" "$D/v.qmp"
    disk=(); [[ -n "${3:-}" ]] && disk=(-drive "file=$3,format=raw,if=virtio")
    qemu-system-x86_64 -enable-kvm -m 3G -smp 2 \
        -drive if=pflash,format=raw,readonly=on,file="$OVMF/OVMF_CODE.4m.fd" \
        -drive if=pflash,format=raw,file="$D/vars.fd" \
        -cdrom "$2" "${disk[@]}" -vga virtio -usb -device usb-tablet -display none \
        -serial file:"$D/serial.log" -monitor unix:"$D/v.mon",server,nowait \
        -qmp unix:"$D/v.qmp",server,nowait -daemonize ;;
shot)  echo "screendump $D/$2.ppm" | socat - unix-connect:"$D/v.mon" >/dev/null
       sleep 1; magick "$D/$2.ppm" "$D/$2.png"; echo "$D/$2.png" ;;
click) python3 "$HERE/click.py" "$D/v.qmp" "$2" "$3" ;;
type)  python3 "$HERE/sendstr.py" "$D/v.mon" "$2" ${3:+"$3"} ;;
stop)  echo quit | socat - unix-connect:"$D/v.mon" >/dev/null ;;
*)     sed -n '2,10p' "$0"; exit 2 ;;
esac
