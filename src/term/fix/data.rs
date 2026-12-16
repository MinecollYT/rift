//! Word lists the corrections choose from. Rift cannot look at the server's
//! `PATH`, so these are the common names, roughly the most used first. Commands
//! that destroy data (`rm`, `dd`, `mkfs`, `shred`, ...) are left out of
//! [`COMMANDS`] on purpose: a typo is never turned into one of them.

/// Common commands on Linux and macOS servers.
pub const COMMANDS: &str = "ls cd git docker sudo cat grep ssh vim nano systemctl apt cp mv mkdir \
 npm python python3 node pip pip3 curl wget tail head less more man find echo chmod chown touch ps \
 top htop df du free tar unzip zip gzip gunzip ssh-keygen ssh-copy-id scp rsync sftp journalctl \
 service apt-get apt-cache dpkg dnf yum rpm pacman zypper apk snap flatpak brew cargo rustc rustup \
 go make cmake gcc g++ clang java javac mvn gradle php composer ruby gem bundle rails perl lua \
 npx yarn pnpm bun deno uv pipx poetry conda kubectl helm k9s minikube terraform tofu ansible \
 ansible-playbook vagrant podman docker-compose buildah nginx apache2 apachectl apache2ctl certbot \
 mysql mysqldump mariadb psql pg_dump redis-cli mongo mongosh sqlite3 screen tmux byobu watch which \
 whereis whatis whoami who w id groups passwd useradd usermod userdel adduser deluser groupadd su \
 doas visudo crontab at ping ping6 traceroute tracepath mtr dig nslookup host whois netstat ss ip \
 ifconfig iptables nft ufw firewall-cmd fail2ban-client nmap nc ncat telnet ftp lsof strace ltrace \
 gdb dmesg uname uptime hostname hostnamectl timedatectl loginctl localectl resolvectl networkctl \
 nmcli date cal sort uniq wc cut awk gawk sed tr tee xargs diff patch cmp file stat ln readlink \
 realpath basename dirname pwd tree ncdu exa eza bat batcat fd fdfind rg ag fzf jq yq xxd hexdump \
 od strings base64 md5sum sha1sum sha256sum sha512sum openssl gpg age pass mount umount lsblk blkid \
 lsusb lspci lscpu lsmod modprobe swapon swapoff sync kill killall pkill pgrep nice renice nohup \
 jobs bg fg history alias export source env printenv clear reset exit logout reboot shutdown \
 poweroff type command test true false sleep time seq yes printf expr bc vi nvim emacs micro ed ex \
 view vimdiff zsh bash fish sh dash ksh pwsh powershell neofetch fastfetch btop iotop iftop nethogs \
 glances sar iostat vmstat mpstat tcpdump wireshark tshark iperf3 ethtool wg wg-quick openvpn \
 tailscale cloudflared rclone restic borg duplicity smartctl hdparm zfs zpool btrfs lvs vgs pvs \
 mdadm smbclient exportfs getent chsh chfn chage lastlog last lastb logger logrotate locale \
 update-alternatives add-apt-repository a2ensite a2dissite a2enmod a2dismod occ artisan wp drush \
 symfony pm2 nodemon tsc eslint prettier vite webpack jest pytest tox black ruff mypy flake8 gh \
 glab hub tig lazygit lazydocker svn hg cvs aws az gcloud heroku doctl hcloud vault consul nomad \
 packer sops age-keygen xclip xsel pbcopy open xdg-open ffmpeg convert magick yt-dlp pandoc latex \
 screenfetch cowsay figlet lolcat locate updatedb stow direnv asdf mise nvm pyenv rbenv sdk nix \
 nix-env nix-shell nixos-rebuild emerge equery xbps-install pkg pkg_add launchctl defaults sw_vers \
 csplit split paste join comm column nl fold fmt pr tac rev shuf install mktemp truncate dos2unix \
 iconv zcat zless zgrep bzip2 xz zstd 7z unrar rar lz4 ar ld nm objdump readelf ldd gmake ninja \
 meson just task rake ant sbt lein scala kotlin kotlinc swift dotnet nuget mono R julia octave ghc \
 cabal stack elixir mix iex erl ocaml opam dune zig nim crystal dart flutter adb fastboot gulp grunt \
 ng vue next nuxt ionic expo react-native tsuru workon mkvirtualenv virtualenv mosquitto_pub \
 mosquitto_sub rabbitmqctl kafka-topics etcdctl crictl ctr nerdctl k3s kubeadm kind istioctl argocd \
 flux skaffold trivy";

/// PowerShell cmdlets and Windows tools, offered only there.
pub const CMDLETS: &str = "Get-ChildItem Set-Location Get-Content Set-Content Add-Content \
 Copy-Item Move-Item New-Item Get-Item Get-ItemProperty Set-ItemProperty Test-Path Resolve-Path \
 Get-Process Start-Process Get-Service Start-Service Stop-Service Restart-Service Get-Help \
 Get-Command Get-Member Select-Object Where-Object ForEach-Object Sort-Object Group-Object \
 Measure-Object Select-String Out-File Out-String Out-Null Write-Host Write-Output Format-Table \
 Format-List ConvertTo-Json ConvertFrom-Json Invoke-WebRequest Invoke-RestMethod Test-Connection \
 Test-NetConnection Get-NetIPAddress Get-NetTCPConnection Import-Module Get-Module Install-Module \
 Get-EventLog Get-WinEvent Get-Date Get-Location Get-Variable Set-Variable Get-History Clear-Host \
 Get-ExecutionPolicy Set-ExecutionPolicy Compress-Archive Expand-Archive Get-Alias Set-Alias \
 Start-Job Get-Job Receive-Job Enter-PSSession Invoke-Command Get-CimInstance winget choco scoop \
 wsl ipconfig tracert";

/// What goes by another name elsewhere: missing command, its replacement.
pub const OTHER_NAME: &[(&str, &str)] = &[
    ("ll", "ls -l"),
    ("la", "ls -A"),
    ("cs", "cd"),
    ("cls", "clear"),
    ("python", "python3"),
    ("pip", "pip3"),
    ("docker-compose", "docker compose"),
    ("ifconfig", "ip addr"),
    ("ipconfig", "ip addr"),
    ("netstat", "ss"),
    ("vim", "vi"),
    ("dir", "ls"),
    ("copy", "cp"),
    ("move", "mv"),
    ("tracert", "traceroute"),
    ("egrep", "grep -E"),
    ("fgrep", "grep -F"),
    ("exa", "eza"),
    ("bat", "batcat"),
    ("fd", "fdfind"),
];

/// The same for PowerShell.
pub const OTHER_NAME_WINDOWS: &[(&str, &str)] = &[
    ("ll", "ls"),
    ("grep", "Select-String"),
    ("which", "Get-Command"),
    ("ifconfig", "ipconfig"),
    ("traceroute", "tracert"),
    ("docker-compose", "docker compose"),
    ("python3", "python"),
];

/// Subcommands (and, under `<tool> --`, long options) by tool. Keys are
/// separated by `|`.
pub const LISTS: &[(&str, &str)] = &[
    (
        "git",
        "status commit push pull add checkout branch log diff merge rebase stash clone fetch \
         switch restore reset remote tag show init config cherry-pick revert blame bisect mv rm \
         clean grep reflog submodule worktree describe shortlog archive apply am format-patch \
         ls-files rev-parse gc fsck help notes sparse-checkout lfs",
    ),
    (
        "git stash",
        "push pop list apply drop show clear branch save create store",
    ),
    (
        "git remote",
        "add remove rename show prune update set-url get-url set-head set-branches",
    ),
    (
        "git bisect",
        "start good bad reset skip log run new old terms visualize replay",
    ),
    (
        "git submodule",
        "update add status init deinit sync foreach summary set-url set-branch absorbgitdirs",
    ),
    (
        "git worktree",
        "add list remove prune lock unlock move repair",
    ),
    (
        "git --",
        "--staged --cached --oneline --amend --no-edit --graph --all --stat --name-only \
         --rebase --set-upstream --tags --help --patch --abort --continue --global --depth \
         --recurse-submodules --prune --verbose --color --follow",
    ),
    (
        "docker|podman|nerdctl",
        "ps run exec logs images build pull push stop start restart rm rmi compose inspect \
         container image volume network system stats login logout tag cp info version top port \
         kill pause unpause rename commit save load export import history events search create \
         attach wait update diff swarm service stack node secret config context buildx builder \
         manifest plugin",
    ),
    (
        "docker compose|docker-compose|podman compose",
        "up down logs ps build pull restart stop start exec run config images rm push kill create \
         top events port pause unpause cp ls version watch stats attach wait",
    ),
    (
        "docker container|podman container",
        "ls run exec logs start stop restart rm inspect prune stats top create kill attach commit \
         cp diff export pause unpause port rename update wait",
    ),
    (
        "docker image|podman image",
        "ls build pull push rm inspect prune tag history save load import",
    ),
    (
        "docker volume|docker network|podman volume|podman network",
        "ls create inspect rm prune connect disconnect",
    ),
    ("docker system|podman system", "df prune info events"),
    (
        "docker --|docker compose --|docker-compose --|podman --",
        "--detach --all --build --volumes --follow --tail --rm --name --interactive --tty \
         --publish --volume --env --env-file --network --restart --force-recreate --no-cache \
         --filter --format --quiet --help --file --tag --pull --no-deps --remove-orphans --since",
    ),
    (
        "systemctl",
        "status start stop restart reload enable disable daemon-reload is-active is-enabled \
         list-units list-unit-files list-timers show cat edit mask unmask try-restart \
         reload-or-restart reset-failed poweroff reboot suspend hibernate isolate kill \
         get-default set-default",
    ),
    (
        "apt|apt-get|aptitude",
        "install update upgrade remove search show list autoremove purge full-upgrade \
         dist-upgrade clean autoclean edit-sources download policy source build-dep check \
         changelog reinstall satisfy",
    ),
    (
        "apt-cache",
        "search show policy depends rdepends showpkg madison pkgnames stats",
    ),
    (
        "dnf|yum|dnf5",
        "install update upgrade remove search info list autoremove clean check-update makecache \
         repolist provides history group groupinstall reinstall downgrade distro-sync module \
         repoquery versionlock config-manager",
    ),
    (
        "zypper",
        "install update remove search info refresh dist-upgrade list-updates patch repos addrepo \
         removerepo verify clean",
    ),
    (
        "apk",
        "add del update upgrade search info fix cache list policy stats version",
    ),
    (
        "snap",
        "install remove refresh list find info revert enable disable start stop restart logs \
         services connect disconnect",
    ),
    (
        "flatpak",
        "install update uninstall list info run search remotes remote-add remote-delete repair \
         override",
    ),
    (
        "brew",
        "install uninstall update upgrade list search info doctor cleanup tap untap link unlink \
         pin unpin outdated reinstall services deps home edit create config leaves autoremove",
    ),
    (
        "npm",
        "install run start test ci update uninstall init publish audit outdated list link unlink \
         exec version login logout view search pack prune rebuild config cache help fund dedupe \
         explain ping root",
    ),
    (
        "yarn",
        "install add remove run build test start upgrade init list why link cache config global \
         info outdated publish version workspace workspaces dlx exec",
    ),
    (
        "pnpm",
        "install add remove run build test start update init list why link store config exec dlx \
         outdated publish audit import prune rebuild",
    ),
    (
        "bun",
        "install add remove run test build init create update link unlink pm upgrade",
    ),
    (
        "pip|pip2|pip3",
        "install uninstall list show freeze download wheel check search cache config index \
         inspect debug hash help",
    ),
    (
        "cargo",
        "build run test check clippy fmt doc clean add remove update install uninstall new init \
         publish bench fix tree search login metadata vendor fetch package nextest",
    ),
    (
        "go",
        "build run test mod get install fmt vet generate env doc clean list version work tool fix \
         bug telemetry",
    ),
    ("go mod", "tidy init download vendor verify why graph edit"),
    (
        "gem",
        "install uninstall list update search build push environment contents cleanup fetch info \
         outdated pristine which sources specification",
    ),
    (
        "bundle",
        "install update exec add check config info init list open outdated remove show clean",
    ),
    (
        "composer",
        "install update require remove dump-autoload show search validate self-update \
         create-project init run-script outdated diagnose audit why config global",
    ),
    (
        "kubectl",
        "get describe apply delete logs exec create edit run scale rollout port-forward cp top \
         config explain expose set label annotate patch replace wait drain cordon uncordon taint \
         cluster-info api-resources auth diff kustomize version attach debug events autoscale",
    ),
    (
        "kubectl --",
        "--namespace --all-namespaces --output --selector --filename --follow --previous \
         --container --watch --context --kubeconfig --dry-run --tail --since --show-labels",
    ),
    (
        "helm",
        "install upgrade uninstall list repo search show status template rollback history pull \
         push create lint package dependency get test env plugin version",
    ),
    (
        "terraform|tofu",
        "plan apply init destroy fmt validate output show state import workspace providers \
         refresh graph console get login logout taint untaint version test force-unlock",
    ),
    (
        "vagrant",
        "up ssh halt destroy status reload provision box init suspend resume global-status \
         plugin snapshot package validate port ssh-config",
    ),
    (
        "aws",
        "s3 ec2 iam sts lambda rds ecs eks ecr cloudformation cloudwatch logs dynamodb sqs sns \
         route53 ssm secretsmanager s3api kms configure apigateway cloudfront elbv2 autoscaling",
    ),
    ("aws s3", "ls cp mv sync rm mb rb presign website"),
    (
        "gh",
        "pr issue repo run workflow release auth gist api browse search secret variable status \
         alias config extension codespace project label cache",
    ),
    (
        "adb",
        "devices shell install uninstall push pull logcat connect disconnect reboot forward \
         reverse kill-server start-server root unroot remount sideload bugreport tcpip usb \
         wait-for-device get-state get-serialno install-multiple backup restore emu jdwp keygen \
         sync run-as",
    ),
    (
        "conda|mamba",
        "install create activate deactivate env list update remove search info config init clean \
         run",
    ),
    (
        "pyenv|rbenv|nodenv|goenv",
        "install uninstall versions version local global shell rehash which whence init exec \
         virtualenv virtualenvs activate deactivate commands root",
    ),
    (
        "tmux",
        "attach-session new-session list-sessions kill-session kill-server detach-client \
         rename-session split-window new-window select-window source-file list-keys list-windows \
         switch-client attach new ls detach",
    ),
    (
        "ip",
        "addr address link route rule neigh netns tunnel maddr monitor",
    ),
    (
        "nmcli",
        "device connection general networking radio monitor agent",
    ),
    (
        "winget",
        "install uninstall upgrade list search show source export import pin settings hash \
         validate features configure download repair",
    ),
    (
        "choco",
        "install uninstall upgrade list search info outdated pin source config feature new pack \
         push export",
    ),
    (
        "dotnet",
        "build run test publish restore new add remove clean pack sln tool nuget watch list \
         workload format",
    ),
    (
        "openssl",
        "version req x509 genrsa rsa s_client s_server enc dgst rand pkcs12 pkey genpkey verify \
         ecparam ec passwd ca crl ciphers speed asn1parse pkcs8",
    ),
    (
        "heroku",
        "logs apps create config ps run login logout open releases restart addons",
    ),
    (
        "ls --",
        "--all --almost-all --human-readable --recursive --reverse --size --sort --color \
         --directory --inode --time --group-directories-first --help --version",
    ),
];

/// Wrong but common subcommands: tool, what was typed, what it is called.
pub const SYNONYMS: &[(&str, &str, &str)] = &[
    ("git remote", "delete", "remove"),
    ("git stash", "delete", "drop"),
    ("git stash", "remove", "drop"),
    ("git", "co", "checkout"),
    ("git", "ci", "commit"),
    ("git", "st", "status"),
    ("git", "br", "branch"),
    ("docker", "remove", "rm"),
    ("docker", "delete", "rm"),
    ("docker", "list", "ps"),
    ("docker", "ls", "ps"),
    ("docker compose", "remove", "rm"),
    ("apt", "uninstall", "remove"),
    ("apt-get", "uninstall", "remove"),
    ("dnf", "uninstall", "remove"),
    ("yum", "uninstall", "remove"),
    ("zypper", "uninstall", "remove"),
    ("apk", "install", "add"),
    ("apk", "remove", "del"),
    ("apk", "uninstall", "del"),
    ("snap", "uninstall", "remove"),
    ("snap", "update", "refresh"),
    ("snap", "search", "find"),
    ("pip", "remove", "uninstall"),
    ("pip", "update", "install --upgrade"),
    ("pip", "upgrade", "install --upgrade"),
    ("pip3", "remove", "uninstall"),
    ("pip3", "update", "install --upgrade"),
    ("pip3", "upgrade", "install --upgrade"),
    ("gem", "remove", "uninstall"),
    ("yarn", "require", "add"),
    ("yarn", "uninstall", "remove"),
    ("composer", "add", "require"),
    ("kubectl", "list", "get"),
    ("kubectl", "remove", "delete"),
    ("helm", "remove", "uninstall"),
    ("winget", "update", "upgrade"),
    ("winget", "find", "search"),
    ("go", "tidy", "mod tidy"),
    ("pyenv", "list", "versions"),
    ("pyenv", "remove", "uninstall"),
    ("rbenv", "list", "versions"),
    ("rbenv", "remove", "uninstall"),
    ("nodenv", "list", "versions"),
    ("nodenv", "remove", "uninstall"),
    ("goenv", "list", "versions"),
    ("goenv", "remove", "uninstall"),
];

/// Services, also the packages people install most.
pub const SERVICES: &str = "nginx apache2 httpd docker ssh sshd mysql mysqld mariadb postgresql \
 redis redis-server cron crond ufw firewalld fail2ban rsyslog NetworkManager networking \
 systemd-resolved systemd-networkd systemd-timesyncd containerd php-fpm haproxy caddy traefik \
 postfix dovecot bind9 named dnsmasq smbd nmbd nfs-server chronyd chrony ntp ntpd cups bluetooth \
 grafana-server prometheus node_exporter elasticsearch mongod rabbitmq-server memcached tomcat \
 jenkins gitlab-runner supervisor snapd tailscaled cloudflared qemu-guest-agent \
 unattended-upgrades lighttpd varnish";

/// Build targets and scripts.
pub const TASKS: &str = "build test start dev run lint install clean all watch serve deploy format check release docs \
     assemble";

/// Kubernetes resource types.
pub const RESOURCES: &str = "pods services deployments nodes namespaces ingresses ingress \
 configmaps secrets events jobs cronjobs statefulsets daemonsets replicasets persistentvolumes \
 persistentvolumeclaims serviceaccounts pod service deployment node namespace configmap secret job";

/// Folders and files that exist on nearly every server.
pub const PATHS: &str = "/etc /var /usr /home /opt /srv /tmp /root /mnt /media /proc /sys /dev \
 /boot /run /bin /sbin /lib /var/log /var/www /var/lib /var/run /var/cache /var/spool /var/tmp \
 /var/www/html /var/backups /var/lib/docker /var/lib/mysql /var/lib/postgresql /var/log/nginx \
 /var/log/apache2 /var/log/syslog /var/log/auth.log /var/log/messages /usr/local /usr/bin \
 /usr/sbin /usr/lib /usr/share /usr/src /usr/include /usr/local/bin /usr/local/lib \
 /usr/local/etc /usr/local/share /etc/nginx /etc/nginx/sites-available /etc/nginx/sites-enabled \
 /etc/nginx/conf.d /etc/nginx/nginx.conf /etc/apache2 /etc/apache2/sites-available \
 /etc/apache2/sites-enabled /etc/httpd /etc/ssh /etc/ssh/sshd_config /etc/ssl /etc/systemd \
 /etc/systemd/system /etc/docker /etc/docker/daemon.json /etc/hosts /etc/hostname /etc/passwd \
 /etc/group /etc/shadow /etc/fstab /etc/resolv.conf /etc/crontab /etc/cron.d /etc/apt \
 /etc/apt/sources.list /etc/apt/sources.list.d /etc/letsencrypt /etc/letsencrypt/live \
 /etc/netplan /etc/network /etc/network/interfaces /etc/os-release /etc/sudoers /etc/sudoers.d \
 /etc/mysql /etc/php /etc/postgresql /etc/environment /etc/profile /etc/default";

/// Letters of other keyboard layouts (Russian, Greek), each key in the place
/// of `LATIN`'s.
pub const LATIN: &str = "qwertyuiopasdfghjklzxcvbnm";
pub const LAYOUTS: &[&str] = &["йцукенгшщзфывапролдячсмить", ";ςερτυθιοπασδφγηξκλζχψωβνμ"];
