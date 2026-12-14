# Docker integration tests (branch test/docker-integration)

For the main session to merge into PLAN.md / README / TODO.md.

## PLAN.md: new task (done)

- [x] Integration tests against real servers in Docker: `scripts/docker-tests.ps1`
  (compose in `scripts/docker-tests/`, tests in `src/docker_tests/`, all
  `#[ignore]` + `docker_*`, normal `cargo test` stays Docker-free). OpenSSH 10.6
  (+ jump target), vsftpd (plain, explicit, implicit, other cert, bogus PASV),
  xrdp. 32 tests incl. the existing `ftps_docker_*`.
- [x] Fix: encrypted PKCS#8 key files (`ssh-keygen -m PKCS8`) failed as
  "format Rift cannot read" without a passphrase prompt (`ssh/auth.rs`).

Release checklist: run `./scripts/docker-tests.ps1` before a release
(about 1 min with cached layers, removes everything afterwards;
`-KeepImages` keeps the three test images, `-Filter docker_ssh_` runs a subset).

## README "Status and known limitations"

- RDP against xrdp (no NLA): a wrong password is refused by xrdp's own login
  screen, Rift sees a normal session and cannot show it as an auth error
  (with Windows/NLA it is one). Not a bug, protocol limit.

## TODO.md (Jonas, GUI only, not coverable headless)

- Error panel, host key dialog, cert trust dialog, passphrase/password prompts:
  look and wording (the logic behind them is covered).
- File panel: drag and drop, progress display, permissions dialog UI, editing
  a remote file in the local editor.
- RDP: keyboard layout, mouse, clipboard both ways, resize, against a real
  Windows host with NLA (auth error classification for a wrong password).
- Agent forwarding with the real Windows OpenSSH agent / Pageant (tests use a
  fake agent on a named pipe).
- Key manager UI: generate/convert/copy-to-server dialogs.
- Import dialogs (ssh config, PuTTY from the real registry).
