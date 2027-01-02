#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
given=$(realpath "$2")

mkdir -p ~/.ssh
chmod 700 ~/.ssh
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
  crates/arc/scripts/try-machine.sh "$given" box@localhost
}

open_mac() {
  mkdir -p ~/tools
  cp greet ~/tools/
  sudo launchctl enable system/com.openssh.sshd
  sudo launchctl bootstrap system /System/Library/LaunchDaemons/ssh.plist || true
  sudo dseditgroup -o edit -a "$USER" -t user com.apple.access_ssh || true
  (echo; cat ~/.ssh/id_ed25519.pub) >> ~/.ssh/authorized_keys
  chmod 600 ~/.ssh/authorized_keys
  printf '\nPATH=$HOME/tools:$PATH\n' | tee -a ~/.zshrc ~/.bash_profile
  dscl . -read ~ UserShell
  ssh-keyscan localhost > ~/.ssh/known_hosts
  if ! ssh -v -o BatchMode=yes localhost true 2> said; then
    cat said
    ls -lde@ ~ ~/.ssh ~/.ssh/*
    grep -vE '^(#|$)' /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*
    log show --last 2m --predicate 'process BEGINSWITH "sshd"' | tail -30
    exit 1
  fi
}

on_mac() {
  open_mac
  crates/arc/scripts/try-machine.sh "$given" "$USER@localhost"
}

on_upgrade() {
  local node=
  if [ "$(uname -s)" = Darwin ]; then
    open_mac
    node=$USER@localhost
  fi
  crates/arc/scripts/try-upgrade.sh "$given" 0.5.1 "$node"
}

"on_$1"
