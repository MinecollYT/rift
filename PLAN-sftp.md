# PLAN notes from perf/sftp-pipelining (merge into PLAN.md, then delete)

- [x] SFTP throughput on high-latency links. The backlog item "pipelined
  SFTP reads/writes (russh-sftp reads one request at a time)" was outdated:
  russh-sftp 4.0 already pipelines (16 reads, 16 writes). The limit was
  the bytes in flight: 16 x 32 KiB writes (512 KiB) and russh's 2 MiB SSH
  receive window. Now 32 x 64 KiB writes, 8 MiB receive window, 256 KiB
  copy chunks, request timeout 30 s (was 10 s, too short once several MiB
  are queued on a slow link). Measured against OpenSSH in Docker with
  netem, 200 MiB file:
  - 30 ms: download 30 -> 69 MiB/s, upload 10 -> 46 MiB/s (scp 49 / 50)
  - 100 ms: download 9.5 -> 22 MiB/s, upload 3.2 -> 14.5 MiB/s (scp 15 / 15)
  - FTP was not affected (78 / 87 MiB/s at 30 ms).
- Benchmark: `src/transfer/bench.rs` (ignored test, env vars in its docs).
- Backlog: listing 5000 files takes ~1.7 s at 30 ms and ~5.5 s at 100 ms
  (one READDIR round trip per ~100 entries, OpenSSH `sftp` is slower). Only
  better with pipelined READDIR, which russh-sftp's `read_dir` does not do.
- Backlog: uploads stay capped by the server's channel window (OpenSSH
  2 MiB => ~20 MiB/s at 100 ms), same as scp. More needs parallel files.
