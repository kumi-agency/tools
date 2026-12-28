$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
    Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null
}
$keys = "$env:TEMP\keys"
mkdir $keys -Force | Out-Null
cmd /c "ssh-keygen -q -t ed25519 -N """" -f $keys\id_ed25519"
Start-Service sshd

$admins = "$env:ProgramData\ssh\administrators_authorized_keys"
Copy-Item "$keys\id_ed25519.pub" $admins
icacls $admins /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null

$password = ConvertTo-SecureString ('Aa1!' + [guid]::NewGuid()) -AsPlainText -Force
New-LocalUser box -Password $password | Out-Null
Add-LocalGroupMember -Group Users -Member box -ErrorAction SilentlyContinue
if (-not (Get-LocalGroup 'OpenSSH Users' -ErrorAction SilentlyContinue)) { New-LocalGroup 'OpenSSH Users' | Out-Null }
Add-LocalGroupMember -Group 'OpenSSH Users' -Member box
Select-String -Path "$env:ProgramData\ssh\sshd_config" -Pattern '^\s*(Allow|Deny)' | ForEach-Object Line
$login = New-Object System.Management.Automation.PSCredential('box', $password)
Start-Process cmd -ArgumentList '/c exit' -Credential $login -WorkingDirectory C:\ -Wait
mkdir C:\Users\box\.ssh -Force | Out-Null
Copy-Item "$keys\id_ed25519.pub" C:\Users\box\.ssh\authorized_keys

$release = 'https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64'
curl.exe -fsSL -o alpine.tar.gz "$release/alpine-minirootfs-3.22.0-x86_64.tar.gz"
wsl --import box C:\box alpine.tar.gz --version 1
if ($LASTEXITCODE) { throw 'there is no Linux' }
$here = (wsl -d box -- pwd).Trim()
@"
set -e
apk add --no-cache bash openssh git curl coreutils diffutils python3
cp built/linux/arc /usr/local/bin/arc
cp built/windows/arc.exe crates/arc/scripts/try-windows.sh crates/arc/scripts/gate.py /root/
mkdir -p /root/.ssh
cp '$((wsl -d box -- wslpath -a ($keys -replace '\\','/')).Trim())/id_ed25519' /root/.ssh/
chmod 700 /root/.ssh /usr/local/bin/arc /root/try-windows.sh
chmod 600 /root/.ssh/id_ed25519
ssh-keygen -qA
sed -i 's/^AllowTcpForwarding no/AllowTcpForwarding yes/' /etc/ssh/sshd_config
ssh-keygen -y -f /root/.ssh/id_ed25519 > /root/.ssh/authorized_keys
ssh-keyscan localhost > /root/.ssh/known_hosts
cat > /root/try.sh <<'END'
#!/bin/sh
export HOME=/root LANG=C.UTF-8
/usr/sbin/sshd -p 2222
exec /root/try-windows.sh /usr/local/bin/arc /root/arc.exe $env:USERNAME@localhost box@localhost ssh://root@localhost:2222
END
chmod +x /root/try.sh
"@ -replace "`r", '' | Set-Content -NoNewline -Encoding ascii prepare.sh
wsl -d box -- sh ./prepare.sh
if ($LASTEXITCODE) { throw 'the Linux is not ready' }

mkdir $HOME\.ssh -Force | Out-Null
Copy-Item "$keys\id_ed25519" $HOME\.ssh\
icacls $HOME\.ssh\id_ed25519 /inheritance:r /grant "${env:USERNAME}:F" | Out-Null
