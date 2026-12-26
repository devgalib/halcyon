#!/bin/bash
# Developer boot of one test instance with crosvm and gfxstream. Usage: boot-crosvm.sh [name]
source "$(dirname "$0")/env.sh"
H=$HALCYON_ROOT/.local/images/cf-17174557/host; B=$HALCYON_DATA/base/android-17
R=$HALCYON_DATA/run/${1:-t1}; mkdir -p "$R"; CID=${CID:-10}
# virtio-blk devices are pinned to PCI slots 0x10 and 0x11, which is where init looks for partitions.
"$CARGO_TARGET_DIR/release/halcyon-mkinstance" "$B" "$R" "${DATA_GB:-8}" \
  "androidboot.boot_devices=pci0000:00/0000:00:10.0, pci0000:00/0000:00:11.0" \
  androidboot.slot_suffix=_a androidboot.force_normal_boot=1 androidboot.verifiedbootstate=orange \
  androidboot.fstab_suffix=cf.f2fs.hctr2 androidboot.serialno=HALCYON01 androidboot.lcd_density=280 \
  androidboot.setupwizard_mode=DISABLED androidboot.adb.enabled=1 androidboot.ddr_size=4915MB \
  androidboot.hardware.gralloc=minigbm androidboot.hardware.hwcomposer=ranchu \
  androidboot.hardware.hwcomposer.mode=client androidboot.hardware.hwcomposer.display_finder_mode=drm \
  androidboot.hardware.hwcomposer.display_framebuffer_format=rgba androidboot.hardware.egl=${EGL:-angle} \
  androidboot.hardware.vulkan=ranchu androidboot.hardware.gltransport=virtio-gpu-asg \
  androidboot.opengles.version=196609 androidboot.cpuvulkan.version=0 \
  androidboot.vendor.apex.com.android.hardware.graphics.composer=com.android.hardware.graphics.composer.ranchu \
  androidboot.vendor.apex.com.android.hardware.keymint=com.android.hardware.keymint.rust_nonsecure \
  androidboot.vendor.apex.com.android.hardware.gatekeeper=com.android.hardware.gatekeeper.nonsecure \
  androidboot.vendor.apex.com.google.emulated.camera.provider.hal=com.google.emulated.camera.provider.hal \
  androidboot.veritymode=enforcing androidboot.vbmeta.device_state=unlocked androidboot.enable_bootanimation=1 \
  androidboot.vsock_lights_cid=2 androidboot.vsock_lights_port=6900 androidboot.openthread_node_id=1 \
  ${EXTRA_BOOTCONFIG} || exit 1
S=(--serial "hardware=virtio-console,num=2,type=sink" --serial "hardware=virtio-console,num=3,type=file,path=$R/logcat.log")
for i in $(seq 4 18); do S+=(--serial "hardware=virtio-console,num=$i,type=sink"); done
# hvc18/hvc19 are the sensor control and data channels; FIFOs let a host helper answer them.
for i in 19 20; do
  [ -p "$R/hvc$i.in" ] || mkfifo "$R/hvc$i.in"; : > "$R/hvc$i.out"
  S+=(--serial "hardware=virtio-console,num=$i,type=file,path=$R/hvc$i.out,input=$R/hvc$i.in")
done
export LD_LIBRARY_PATH=$H/lib64
export LD_PRELOAD=libdrm.so.2
[ -n "$HALCYON_TRACE" ] && set -x
exec "$H/bin/x86_64-linux-gnu/crosvm" --extended-status run --disable-sandbox --no-usb \
  --cpus "num-cores=${CPUS:-4}" --mem "size=${MEM:-3072}" --cid $CID -s "$R/control.sock" \
  --block "path=$B/system.img,ro=true,pci-address=00:10.0" --block "path=$R/data.img,pci-address=00:11.0" \
  --gpu "${GPU:-backend=gfxstream,gles=false,vulkan=true,context-types=gfxstream-vulkan:gfxstream-composer,displays=[[mode=windowed[720,1280],dpi=[280,280],refresh-rate=60]]}" \
  --serial "hardware=serial,num=1,type=file,path=$R/early.log,earlycon=true" \
  --serial "hardware=virtio-console,num=1,type=file,path=$R/kernel.log,console=true" "${S[@]}" \
  --initrd "$R/initrd" --params "$(cat "$B/cmdline") ${EXTRA_CMDLINE}" $EXTRA_ARGS "$B/kernel"
