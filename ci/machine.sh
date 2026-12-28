#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
arc=$(realpath "$2")

mkdir -p ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519
printf '#!/bin/sh\necho "hello $*"\n' > greet
chmod +x greet

on_logout() {
  sudo apt-get install -y openssh-server
  sudo useradd --create-home --shell /bin/bash box
  sudo mkdir -p /etc/systemd/logind.conf.d
  printf '[Login]\nKillUserProcesses=yes\n' | sudo tee /etc/systemd/logind.conf.d/kill.conf
  sudo systemctl restart systemd-logind ssh
  sudo install -d -o box -g box -m 700 /home/box/.ssh /home/box/tools
  sudo install -o box -g box -m 600 ~/.ssh/id_ed25519.pub /home/box/.ssh/authorized_keys
  sudo install -o box -g box greet /home/box/tools/
  echo 'PATH=$HOME/tools:$PATH' | sudo tee -a /home/box/.profile /home/box/.bash_profile
  ssh-keyscan localhost > ~/.ssh/known_hosts
  export NEEDS_LINGER='sudo loginctl enable-linger box'
  crates/arc/scripts/try-machine.sh "$arc" box@localhost
}

on_fedora() {
  mkdir image
  cp ~/.ssh/id_ed25519.pub greet image/
  cat > image/Dockerfile <<'END'
FROM fedora:latest
RUN dnf install -y systemd openssh-server && dnf clean all && systemctl enable sshd
RUN useradd --create-home box && install -d -o box -g box -m 700 /home/box/.ssh /home/box/tools
COPY --chown=box:box --chmod=600 id_ed25519.pub /home/box/.ssh/authorized_keys
COPY --chown=box:box greet /home/box/tools/
RUN echo 'PATH=$HOME/tools:$PATH' >> /home/box/.bashrc
CMD ["/sbin/init"]
END
  docker build -q -t box image
  docker run -d --name box --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw \
    -p 127.0.0.1:2222:22 box
  for _ in $(seq 60); do
    ssh-keyscan -p 2222 127.0.0.1 > ~/.ssh/known_hosts 2>/dev/null || true
    [ -s ~/.ssh/known_hosts ] && break
    sleep 1
  done
  docker exec box cat /etc/fedora-release
  crates/arc/scripts/try-machine.sh "$arc" ssh://box@127.0.0.1:2222
}

"on_$1"
