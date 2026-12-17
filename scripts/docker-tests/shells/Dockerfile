# Throwaway OpenSSH server with real login shells for the shell integration
# tests of `scripts/docker-tests.ps1`. Debian 12 on purpose: its fish 3.6
# sends no marks of its own, while fish 4 does and would need no setup.
# One user per shell, named after it, plus `dash` (a shell Rift has no
# snippet for) and `asks` (see below). The users of the three known shells may
# use sudo, with their password. Passwords are for tests only. No volumes.
FROM debian:12-slim

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        openssh-server bash zsh fish sudo \
    && mkdir -p /run/sshd \
    && for s in bash zsh fish dash; do \
        useradd -m -s "$(command -v $s)" "$s" && echo "$s:test" | chpasswd; \
    done \
    && for s in bash zsh fish; do usermod -aG sudo "$s"; done \
    # sshd hands it to every login. Without UTF-8 the shells miscount the
    # width of umlauts, and a wrapped command line looks cut off.
    && echo 'LANG=C.UTF-8' > /etc/default/locale \
    # Without it zsh greets a new user with its setup menu.
    && touch /home/zsh/.zshrc \
    # `asks`: a login that wants a secret before it shows a prompt. What was
    # read goes to a file, so the test sees who got it.
    && useradd -m -s /bin/bash asks && echo 'asks:test' | chpasswd \
    && printf '%s\n' 'case $- in *i*)' \
        'read -r -s -p "Passphrase: " p; printf "%s" "$p" > ~/got; echo;;' \
        'esac' > /home/asks/.bashrc

EXPOSE 22
CMD ["/usr/sbin/sshd", "-D", "-e", "-o", "MaxStartups=100:30:200"]
