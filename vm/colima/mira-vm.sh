#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Turn a Mac with Colima into a mira lab host: a Colima VM on the pinned mainline kernel
# with rdma_rxe, siw and rdma_ucm loaded at every boot.  Env MIRA_ARCH=aarch64|x86_64. Usage: mira-vm.sh up|status|down|ssh
set -euo pipefail

# --- Kernel pin (SHA-256 from <KBASE>CHECKSUMS) ---------------------------------------------
# Move to 7.4.y stable when released: it carries rxe fix 4af07308d822.
KVER="7.3.6-070306-generic"
MIRA_ARCH="${MIRA_ARCH:-aarch64}"   # aarch64 (vz, native) or x86_64 (qemu, emulated: slower)
case "$MIRA_ARCH" in
  aarch64)
    KBASE="https://kernel.ubuntu.com/mainline/v7.3.6/arm64/"
    KIMG="linux-image-unsigned-7.3.6-070306-generic_7.3.6-070306.202611231154_arm64.deb"
    KIMG_SHA="ace504acef31d8b966981db5773b479a9e672f10c6a3d78afdcca1050a12a9ec"
    KMOD="linux-modules-7.3.6-070306-generic_7.3.6-070306.202611231154_arm64.deb"
    KMOD_SHA="4bfe2ca5897c32c968b9e5945664b7218509174c4bc8ac79a555155c25b2eae1"
    D_PROFILE=mira D_CPU=8 D_MEM=16 D_DISK=60
    VMOPTS=(--vm-type vz --arch aarch64)
    ;;
  x86_64)
    KBASE="https://kernel.ubuntu.com/mainline/v7.3.6/amd64/"
    KIMG="linux-image-unsigned-7.3.6-070306-generic_7.3.6-070306.202611231154_amd64.deb"
    KIMG_SHA="94a6a705a8afd88e8f0a97efb7eede89021229d92fdc4de24a60b7babcb2d02e"
    KMOD="linux-modules-7.3.6-070306-generic_7.3.6-070306.202611231154_amd64.deb"
    KMOD_SHA="ad0064c0331c6ed82ab5ad65320ef1309bc9a2cac0fdeee7dc913579986d1d63"
    D_PROFILE=mira-amd64 D_CPU=10 D_MEM=10 D_DISK=40
    VMOPTS=(--vm-type qemu --arch x86_64)
    ;;
  *) echo "mira-vm: MIRA_ARCH must be aarch64 or x86_64, got '$MIRA_ARCH'" >&2; exit 2 ;;
esac
# ---------------------------------------------------------------------------------------------

P="${MIRA_PROFILE:-$D_PROFILE}"
[ "$P" != default ] || { echo "mira-vm: refusing to use the Colima 'default' profile" >&2; exit 2; }
CPU="${MIRA_CPU:-$D_CPU}"
MEM="${MIRA_MEMORY:-$D_MEM}"
DISK="${MIRA_DISK:-$D_DISK}"
MODS="rdma_rxe siw rdma_ucm sch_netem sch_tbf"

die() { echo "mira-vm: $*" >&2; exit 1; }
vm() { colima ssh -p "$P" -- "$@"; }   # run a command in the VM
vmsh() { colima ssh -p "$P" -- sudo bash -euo pipefail -c "$1"; }

PREV_CTX=""
restore_ctx() {
  if [ -n "$PREV_CTX" ]; then docker context use "$PREV_CTX" >/dev/null 2>&1 || true; fi
}
save_ctx() {
  PREV_CTX="$(docker context show 2>/dev/null || true)"
  trap restore_ctx EXIT
}

running() { colima list 2>/dev/null | awk -v p="$P" '$1==p && $2=="Running"{f=1} END{exit !f}'; }
exists() { colima list 2>/dev/null | awk -v p="$P" '$1==p{f=1} END{exit !f}'; }

check_host() {
  [ "$(uname -m)" = "arm64" ] || die "Apple Silicon (arm64) Mac required, found $(uname -m)"
  command -v colima >/dev/null || die "colima not found; install Colima first (https://github.com/abiosoft/colima)"
  command -v docker >/dev/null || die "docker CLI not found"
}

# Mainline kernel debs (built for newer Ubuntu) call run-parts with two directories in all four
# maintainer scripts. Ubuntu 24.04's run-parts accepts one ('missing operand'): arm64 failed in
# postinst, amd64 already in preinst (nothing unpacks), and remove/upgrade would fail in prerm/postrm.
# This shim sits first on dpkg's PATH and is deliberately narrow: only inside a dpkg maintainer
# script, only with known --opt[=value] options and 2+ directories does it run the real run-parts
# once per existing directory (arguments passed through intact). Anything else is exec'd unchanged.
# read -d '' (not "$(cat <<…)"): macOS /bin/bash 3.2 mis-parses case patterns inside \$( ).
IFS= read -r -d '' RUNPARTS_SHIM <<'SHIM' || true
#!/bin/bash
# Installed by clab-mira-rdma vm/colima/mira-vm.sh (mainline kernel debs on Ubuntu 24.04):
# run /usr/bin/run-parts once per directory, only for dpkg maintainer-script calls.
real=/usr/bin/run-parts
[[ -n ${DPKG_MAINTSCRIPT_NAME:-} ]] || exec "$real" "$@"
opts=() dirs=()
for a in "$@"; do
  case $a in
    --*=*|--report|--exit-on-error|--verbose|--test|--list|--lsbsysinit|--reverse) opts+=("$a") ;;
    -*) exec "$real" "$@" ;;
    *) dirs+=("$a") ;;
  esac
done
(( ${#dirs[@]} >= 2 )) || exec "$real" "$@"
rc=0
for d in "${dirs[@]}"; do
  [[ -d $d ]] || continue
  "$real" "${opts[@]}" "$d" || { rc=$?; [[ " ${opts[*]} " == *" --exit-on-error "* ]] && exit "$rc"; }
done
exit "$rc"
SHIM

# Written via base64 (no reliance on ssh stdin) and verified, so a failed write can't leave an
# empty run-parts that silently disables cron.daily, motd and the kernel hooks.
install_runparts_shim() {
  vmsh "
    echo '$(printf '%s\n' "$RUNPARTS_SHIM" | base64 | tr -d '\n')' | base64 -d > /usr/local/sbin/run-parts.new
    bash -n /usr/local/sbin/run-parts.new
    grep -q 'run /usr/bin/run-parts once per directory' /usr/local/sbin/run-parts.new
    chmod 0755 /usr/local/sbin/run-parts.new
    mv -f /usr/local/sbin/run-parts.new /usr/local/sbin/run-parts
  "
}

# Configure the kernel packages fully, repairing a half-installed state from an earlier failed
# attempt (both debs). Idempotent. Without modules.dep the kernel boots unable to load any module.
fix_kernel_pkgs() {
  install_runparts_shim
  vmsh "
    cd /var/tmp/mira-kernel 2>/dev/null || cd /
    ok() { dpkg-query -W -f='\${Status}' \$1 2>/dev/null | grep -q 'install ok installed'; }
    if { ! ok linux-modules-${KVER} || ! ok linux-image-unsigned-${KVER}; } \
       && [ -f '${KMOD}' ] && [ -f '${KIMG}' ]; then
      DEBIAN_FRONTEND=noninteractive dpkg -i '${KMOD}' '${KIMG}' || true
    fi
    dpkg --configure -a
    for p in linux-modules-${KVER} linux-image-unsigned-${KVER}; do
      ok \$p || { echo \"\$p is not fully configured\" >&2; exit 1; }
    done
    [ -e /lib/modules/${KVER}/modules.dep ] || { echo 'no modules.dep for ${KVER}' >&2; exit 1; }
  "
}

# GRUB helpers, run inside the VM as root. The pinned kernel boots once (grub-reboot) and becomes the
# default (grub-set-default, GRUB_DEFAULT=saved) only after it is verified, so a kernel that fails
# to boot falls back to the previous default on the next restart.
IFS= read -r -d '' GRUB_LIB <<'LIB' || true
grub_entry() {
  local e
  e=$(grep -oF "menuentry 'Ubuntu, with Linux $1'" /boot/grub/grub.cfg | head -1 | cut -d"'" -f2) || true
  [ -n "$e" ] || { echo "no GRUB entry for $1" >&2; exit 1; }
  echo "Advanced options for Ubuntu>$e"
}
grub_saved_mode() {
  local f=/etc/default/grub.d/99-mira.cfg
  if grep -qx 'GRUB_DEFAULT=saved' "$f" 2>/dev/null; then return 0; fi
  mkdir -p /etc/default/grub.d
  echo 'GRUB_DEFAULT=saved' > "$f"
  update-grub
}
LIB

# Switch an existing install (permanent default, or none) to the saved-default mechanism, keeping
# the running pinned kernel as the saved default. Idempotent: a no-op once migrated.
ensure_saved_default() {
  vmsh "
    [ \"\$(uname -r)\" = '${KVER}' ] || { echo \"running kernel \$(uname -r) is not ${KVER}; not changing the GRUB default\" >&2; exit 1; }
    $GRUB_LIB
    grub_saved_mode
    want=\$(grub_entry ${KVER})
    [ \"\$(grub-editenv list | sed -n 's/^saved_entry=//p')\" = \"\$want\" ] || grub-set-default \"\$want\"
  "
}

install_kernel() {
  echo "Installing kernel $KVER (about 330 MB download)..."
  install_runparts_shim
  vmsh "
    mkdir -p /var/tmp/mira-kernel && cd /var/tmp/mira-kernel
    echo '${KIMG_SHA}  ${KIMG}' >  sums
    echo '${KMOD_SHA}  ${KMOD}' >> sums
    fetch() {
      for f in '${KIMG}' '${KMOD}'; do   # resumable; abort-and-retry on a stalled mirror
        curl -fsSL -C - --retry 20 --retry-all-errors --speed-limit 100000 --speed-time 30 -O \"${KBASE}\$f\"
      done
    }
    # Skip when already verified; on a checksum mismatch (corrupt partial) refetch once from scratch.
    if ! sha256sum --quiet -c sums 2>/dev/null; then
      fetch || true
      sha256sum --quiet -c sums 2>/dev/null || { rm -f '${KIMG}' '${KMOD}'; fetch; }
    fi
    sha256sum -c sums
    # apt (not dpkg -i) so dependencies such as wireless-regdb resolve on a fresh Colima image;
    # -f also repairs a half-installed state left by an earlier failed attempt. fix_kernel_pkgs
    # (below) verifies and completes configuration before any reboot.
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq -f --no-install-recommends ./'${KMOD}' ./'${KIMG}' \
      || echo 'apt reported errors; completing configuration next'
  "
  # Never reboot into a kernel whose packages aren't configured: without modules.dep it
  # boots unable to load any module (no docker, no virtiofs mounts).
  fix_kernel_pkgs
  vmsh "
    [ -e /boot/vmlinuz-${KVER} ] || { echo 'missing /boot/vmlinuz-${KVER}' >&2; exit 1; }
    # Colima's Ubuntu image boots without an initrd (root=PARTUUID, virtio-blk and ext4 built in).
    # Build one only if initramfs-tools is present; otherwise require those drivers built in.
    if command -v update-initramfs >/dev/null; then
      [ -e /boot/initrd.img-${KVER} ] || update-initramfs -c -k ${KVER}
    else
      for c in VIRTIO_BLK VIRTIO_PCI EXT4_FS; do
        grep -q \"^CONFIG_\$c=y\" /boot/config-${KVER} \
          || { echo \"no initramfs-tools and CONFIG_\$c is not built in: cannot boot ${KVER}\" >&2; exit 1; }
      done
    fi
    update-grub
    $GRUB_LIB
    new=\$(grub_entry ${KVER})
    cur=\$(grub_entry \$(uname -r))
    grub_saved_mode
    # Keep the current kernel as the saved default; boot the new one once.
    grub-set-default \"\$cur\"
    grub-reboot \"\$new\"
    update-grub
  "
  colima restart -p "$P"
  [ "$(vm uname -r)" = "$KVER" ] \
    || die "after restart kernel is $(vm uname -r), expected $KVER. The previous kernel is still the GRUB default, so the next 'colima restart -p $P' returns to it."
  ensure_saved_default   # verified: make it the default
}

setup_modules() {
  vmsh "
    printf '%s\n' ${MODS} > /etc/modules-load.d/mira.conf
    for m in ${MODS}; do modprobe \$m; done
    [ \"\$(rdma system show | grep -o 'netns [a-z]*')\" = 'netns shared' ] || rdma system set netns shared
  "
}

# DNS: a static /etc/resolv.conf in the amd64 (QEMU) VM pointed at 192.168.5.5, which never answers, so pulls
# failed (2026-12-07); Lima's resolver is 192.168.5.3 (the arm64 VM uses it). Repoint only when lookups fail.
ensure_dns() {
  vm getent hosts registry-1.docker.io >/dev/null 2>&1 && return 0
  echo "DNS lookups fail in $P; pointing /etc/resolv.conf at Lima's resolver 192.168.5.3"
  vmsh "[ -L /etc/resolv.conf ] || sed -i 's/^nameserver .*/nameserver 192.168.5.3/' /etc/resolv.conf"
  vm getent hosts registry-1.docker.io >/dev/null 2>&1 || die "DNS still fails in $P (see /etc/resolv.conf in the VM)"
}

summary() {
  echo "profile:  $P"
  echo "kernel:   $(vm uname -r)"
  echo "modules:  $(vm lsmod | awk -v m="$MODS" 'BEGIN{n=split(m,a," ")} {l[$1]=1} END{for(i=1;i<=n;i++) if(l[a[i]]) printf "%s ", a[i]}')"
  echo "context:  colima-$P"
  echo "dns:      $(vm getent hosts registry-1.docker.io >/dev/null 2>&1 && echo OK || echo "FAIL (run: $0 up)")"
}

cmd_up() {
  check_host
  save_ctx
  if exists; then
    # Apply a changed CPU/memory to an existing VM: stop it, start with the new size (same disk).
    read -r cur_cpu cur_mem < <(colima list --json 2>/dev/null | python3 -c '
import json,sys
for l in sys.stdin:
    d=json.loads(l)
    if d.get("name")==sys.argv[1]: print(d.get("cpus"), round(d.get("memory",0)/2**30))
' "$P") || true
    if [ -n "${cur_cpu:-}" ] && { [ "$cur_cpu" != "$CPU" ] || [ "$cur_mem" != "$MEM" ]; }; then
      echo "Resizing $P: ${cur_cpu} vCPU / ${cur_mem} GiB -> ${CPU} vCPU / ${MEM} GiB (same disk)..."
      running && colima stop -p "$P"
      colima start -p "$P" --cpu "$CPU" --memory "$MEM"
    elif ! running; then colima start -p "$P"
    fi
  else colima start -p "$P" "${VMOPTS[@]}" --runtime docker --cpu "$CPU" --memory "$MEM" --disk "$DISK"
  fi
  if [ "$(vm uname -r)" != "$KVER" ]; then install_kernel; else echo "Kernel $KVER already installed."; fi
  fix_kernel_pkgs
  ensure_saved_default
  setup_modules
  ensure_dns
  summary
  echo "Next: docker --context colima-$P run --rm -it --privileged ubuntu:24.04 bash"
}

cmd_status() {
  check_host
  if ! running; then echo "profile $P: not running"; exists || echo "(does not exist; run: $0 up)"; return 0; fi
  echo "profile $P: running"
  summary
  [ "$(vm uname -r)" = "$KVER" ] && echo "pin:      OK ($KVER)" || echo "pin:      MISMATCH (want $KVER; run: $0 up)"
}

cmd_down() {
  check_host
  save_ctx
  colima stop -p "$P"
}

case "${1:-}" in
  up) cmd_up ;;
  status) cmd_status ;;
  down) cmd_down ;;
  ssh) shift; command -v colima >/dev/null || die "colima not found"; colima ssh -p "$P" -- "$@" ;;
  *) echo "usage: $0 up|status|down|ssh [cmd...]" >&2; exit 2 ;;
esac
