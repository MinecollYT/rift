# SPEC notes from perf/sftp-pipelining (merge into docs/design.md, then delete)

File transfer, SFTP performance:

- Each open SFTP file keeps up to 16 reads (up to 256 KiB each, the server's
  limit) or 32 writes of 64 KiB in flight (`src/transfer/sftp.rs`).
  Throughput is bounded by bytes in flight / round trip.
- SSH channels get an 8 MiB receive window (`SSH_WINDOW` in
  `src/ssh/session.rs`); uploads are bounded by the server's window.
- An SFTP request fails after 30 s without reply (counted from when it is
  sent), long enough for several MiB queued on a ~2 Mbit/s link.
- Copy chunk 256 KiB: progress and cancel are checked per chunk; the UI
  reads progress from atomics every 250 ms, no per-chunk UI events.
