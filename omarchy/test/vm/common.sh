# Shared settings for the Omarchy test VM scripts. Source it; do not run it.
# The VM is the image Omarchy publishes for its own CI. QEMU runs in an Arch
# container (Arch's QEMU can read the image over HTTPS), so the host needs only
# Docker, /dev/kvm and a few hundred MB of disk: the base image stays remote and
# only the guest's writes land in run.qcow2.
FF_VM_DIR=${FF_VM_DIR:-$HOME/.cache/freefall-omarchy-vm}
FF_VM_CONTAINER=${FF_VM_CONTAINER:-freefall-omarchy-qemu}
FF_VM_PORT=${FF_VM_PORT:-22722}
FF_VM_RELEASE=${FF_VM_RELEASE:-stable}
FF_VM_HERE=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)

ff_ssh() {
  ssh -i "$FF_VM_DIR/id_ed25519" -p "$FF_VM_PORT" -o BatchMode=yes -o IdentitiesOnly=yes \
    -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR \
    -o ConnectTimeout=5 omarchy@127.0.0.1 "$@"
}

# Send QMP commands (one JSON object per line on stdin) to the VM.
ff_qmp() {
  { echo '{"execute":"qmp_capabilities"}'; cat; } |
    docker exec -i "$FF_VM_CONTAINER" socat -t2 - UNIX-CONNECT:/vm/qmp.sock
}
