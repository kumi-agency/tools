#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mac=$(realpath "$1") linux=$(realpath "$2")
work=$RUNNER_TEMP/several
mkdir -p "$work/seed" ~/.ssh ~/tools

echo "::group::log in to this Mac"
chmod 700 ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
printf '#!/bin/sh\necho "hello $*"\n' > ~/tools/greet
chmod +x ~/tools/greet
sudo launchctl enable system/com.openssh.sshd
sudo launchctl bootstrap system /System/Library/LaunchDaemons/ssh.plist || true
sudo dseditgroup -o edit -a "$USER" -t user com.apple.access_ssh || true
(echo; cat ~/.ssh/id_ed25519.pub) >> ~/.ssh/authorized_keys
chmod 600 ~/.ssh/authorized_keys
printf '\nPATH=$HOME/tools:$PATH\n' | tee -a ~/.zshrc ~/.bash_profile
dscl . -read ~ UserShell
ssh-keyscan localhost 127.0.0.1 > ~/.ssh/known_hosts
if ! ssh -v -o BatchMode=yes localhost true 2> "$work/said"; then
  cat "$work/said"
  ls -lde@ ~ ~/.ssh ~/.ssh/*
  grep -vE '^(#|$)' /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*
  log show --last 2m --predicate 'process BEGINSWITH "sshd"' | tail -30
  exit 1
fi
echo "::endgroup::"

echo "::group::this Mac alone"
crates/arc/scripts/try-machine.sh "$mac" "$USER@localhost"
echo "::endgroup::"

echo "::group::start a Linux"
command -v qemu-system-aarch64 || brew install qemu
echo 'instance-id: box' > "$work/seed/meta-data"
cat > "$work/seed/user-data" <<END
#cloud-config
users:
  - name: box
    shell: /bin/bash
    ssh_authorized_keys: ["$(cat ~/.ssh/id_ed25519.pub)"]
runcmd:
  - |
    cd /home/box
    mkdir tools
    printf '#!/bin/sh\necho "hello \$*"\n' > tools/greet
    chmod +x tools/greet
    echo 'PATH=\$HOME/tools:\$PATH' >> .profile
    chown -R box:box tools .profile
    touch ready
END
cd "$work"
hdiutil makehybrid -quiet -iso -joliet -default-volume-name cidata -o seed.iso seed
curl -fsSL --retry 3 -o linux.img \
  https://cloud-images.ubuntu.com/minimal/releases/noble/release/ubuntu-24.04-minimal-cloudimg-arm64.img
nohup qemu-system-aarch64 -M virt -cpu max,pauth-impdef=on -accel tcg,thread=multi -smp 3 -m 2048 \
  -bios "$(brew --prefix)/share/qemu/edk2-aarch64-code.fd" \
  -drive file=linux.img,if=virtio -drive file=seed.iso,if=virtio,format=raw \
  -nic user,model=virtio,hostfwd=tcp:127.0.0.1:2222-:22 \
  -display none -serial file:console.log > qemu.log 2>&1 &
qemu=$!
is_ready() {
  ssh-keyscan -p 2222 127.0.0.1 2>/dev/null > keys || true
  [ -s keys ] && ssh -o UserKnownHostsFile=keys -o BatchMode=yes -p 2222 box@127.0.0.1 test -e ready
}
for _ in $(seq 200); do
  if is_ready; then break; fi
  sleep 3
done
if ! is_ready; then
  tail -n 60 console.log qemu.log
  exit 1
fi
cat keys >> ~/.ssh/known_hosts
cd - > /dev/null
echo "::endgroup::"

echo "::group::both at once"
export TURN_OFF="kill -9 $qemu"
crates/arc/scripts/try-several.sh "$mac" "$USER@localhost" "$USER@127.0.0.1" \
  ssh://box@127.0.0.1:2222 "$linux"
echo "::endgroup::"
