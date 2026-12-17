# Throwaway OpenSSH server with real login shells for the shell integration
# tests of `scripts/docker-tests.ps1`. Debian 12 on purpose: its fish 3.6
# sends no marks of its own, while fish 4 does and would need no setup.
# One user per shell, named after it, plus `dash` (a shell Rift has no
# snippet for) and `asks` (see below). The users of the three known shells may
# use sudo, with their password. `oldbash` has a bash without `PS0` (before 4.4)
# from the official image. Passwords are for tests only. No volumes.
FROM bash:4.3 AS oldbash
# That image is Alpine: its libraries go into a folder only musl looks into.
RUN mkdir -p /out/opt/bash43 /out/lib /out/etc \
    && cp /usr/local/bin/bash /usr/lib/libncursesw.so.6 /out/opt/bash43/ \
    && cp /lib/ld-musl-*.so.1 /out/lib/ \
    && for f in /lib/ld-musl-*.so.1; do \
        echo /opt/bash43 > "/out/etc/$(basename "$f" .so.1).path"; \
    done

FROM debian:12-slim

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        openssh-server bash zsh fish sudo \
    && mkdir -p /run/sshd \
    && for s in bash zsh fish dash; do \
        useradd -m -s "$(command -v $s)" "$s" && echo "$s:test" | chpasswd; \
    done \
    && for s in bash zsh fish; do usermod -aG sudo "$s"; done \
    && useradd -m -s /opt/bash43/bash oldbash && echo 'oldbash:test' | chpasswd \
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

# Debian's /lib is a link, so only the loader goes there.
COPY --from=oldbash /out/opt/bash43 /opt/bash43
COPY --from=oldbash /out/lib/ /usr/lib/
COPY --from=oldbash /out/etc/ /etc/

EXPOSE 22
CMD ["/usr/sbin/sshd", "-D", "-e", "-o", "MaxStartups=100:30:200"]
