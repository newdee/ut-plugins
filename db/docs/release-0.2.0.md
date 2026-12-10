The database plugin for [UnifyTerm](https://github.com/newdee/unifyterm), 0.2.0: Redis (and Valkey) as a fourth engine, in the same views and behind the same gates.

## Added: Redis

- **Engine `redis`** in the connections view and the settings: address `host:port` (6379 when left out), database (the logical database statements run in, 0 by default), an ACL user, a password (a UnifyTerm secret or `password_env`), TLS, and a new field `keys`: a SCAN pattern for the keys the tree shows (`*` when empty). Valkey works the same; KeyDB and Dragonfly speak the same protocol.
- **The tree**: each logical database the server lists (`db0`, `db3`…), then its keys (at most 2,000 a connection, 10 s of scanning): type, length, memory and time to live ("expires in 5 min").
- **Details of a key**: type, length, time to live, encoding, memory, then its value: a string up to 64 KiB (JSON laid out with UnifyTerm 0.38), else its first 200 members. A value cut inside a character is still shown as text, ending with `…`.
- **Preview (`v`)**: a key as rows: string `value`; hash `field`, `value`; list `index`, `value`; set `member`; zset `member`, `score`; stream `id`, `fields`. Lists, zsets and streams are paged at the server; hashes and sets read up to 50,000 members, sorted. A string's preview reads only its start, however long the value. `V`'s `WHERE` is a pattern on a hash's fields or a set's members.
- **`c`** gives a key's length; **`T`** opens `redis-cli` (`--askpass` when there is a password).
- **Statements (`r`) and agents' `db_query`/`db_execute`**: one command, quoted as in a shell.

## Read only, said by the server

Redis has no read-only session. A command runs read-only only when the server's own `COMMAND INFO` flags have no `write`, `may_replicate` or `admin` (a subcommand by its own flags on Redis 7). `EVAL`, `EVALSHA` and `FCALL` are never read-only: a script's commands are not in their flags. `EVAL_RO` and `FCALL_RO` are, and the server keeps them so. With writes off every other command is refused. Commands that change the link or never end (`SELECT`, `MULTI`, `SUBSCRIBE`, `MONITOR`, `AUTH`, blocking ones like `BLPOP`) are refused always. Dangerous commands (`FLUSHALL`, `FLUSHDB`, `CONFIG SET`, `SHUTDOWN`…) need the third choice in the form, as `DROP` does. For a database agents must never change, give the connection an ACL user with `+@read -@write`.

## Not in this version

Redis Cluster and Sentinel: a cluster node works as one node (keys elsewhere answer `MOVED`).

## Needs

- UnifyTerm 0.30.0 or later (0.25.0 draws the tree and the numbers).
- Nothing else: the drivers are in the plugin, SQLite built in.

## Install

With UnifyTerm 0.30.0 or later: `ut plugin install db`.

By hand: download the program for your system and check it against `SHA256SUMS.txt`. On macOS and Linux, make it runnable (`chmod +x`); on macOS, remove the quarantine mark first: `xattr -d com.apple.quarantine <the program>`. Then:

```
ut plugin check -- /path/to/unifyterm-db-0.2.0-<target>
ut plugin add db -- /path/to/unifyterm-db-0.2.0-<target>
```

Acceptance record: [`docs/acceptance-batch-1210.md`](https://github.com/newdee/ut-plugins/blob/db-v0.2.0/docs/acceptance-batch-1210.md).
