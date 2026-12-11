# RobustCopy (`robustcopy`)

A high-performance Rust file copy and sync CLI (Command-Line Interface) for Linux, inspired by Microsoft's `robocopy.exe` (Robust File Copy), preserving `/SWITCH` command-line syntax alongside Unix/Linux flags, classic tabular reporting, `.rcj` job files, multi-threaded transfers, restartable mode, and bitmapped exit codes.

## Installation

### Option 1: Pre-built Linux x86_64 binary (no Rust required)

```bash
curl -fsSLO https://github.com/angelocasarin-git/robustcopy/releases/download/v0.1.0/robustcopy-0.1.0-linux-x86_64.tar.gz
curl -fsSLO https://github.com/angelocasarin-git/robustcopy/releases/download/v0.1.0/robustcopy-0.1.0-linux-x86_64.tar.gz.sha256
sha256sum -c robustcopy-0.1.0-linux-x86_64.tar.gz.sha256
tar -xzf robustcopy-0.1.0-linux-x86_64.tar.gz
install -Dm755 robustcopy-0.1.0-linux-x86_64/robustcopy ~/.local/bin/robustcopy
robustcopy --version
```

*(Ensure `~/.local/bin` is in your `PATH`, or install system-wide with `sudo install -Dm755 robustcopy-0.1.0-linux-x86_64/robustcopy /usr/local/bin/robustcopy`.)*

### Option 2: Build from source (requires Rust / Cargo)

```bash
git clone https://github.com/angelocasarin-git/robustcopy.git
cd robustcopy
cargo build --release
install -Dm755 target/release/robustcopy ~/.local/bin/robustcopy
```

## Quick Start

```bash
# Mirror a directory tree (dry-run first with /L)
robustcopy /path/to/src /path/to/dst /MIR /L
robustcopy /path/to/src /path/to/dst /MIR

# Multi-threaded copy with exclusions and logging
robustcopy /home/user/project /mnt/backup/project /E /MT:8 /XD target node_modules /XF *.tmp /R:3 /W:5 /LOG+:/tmp/backup.log /TEE

# Restartable copy for large files
robustcopy /mnt/source /mnt/dest *.iso /Z /R:5 /W:10

# Save and replay a reusable .rcj job
robustcopy /path/to/src /path/to/dst /MIR /R:2 /W:5 /SAVE:daily_backup /QUIT
robustcopy /JOB:daily_backup.rcj
```

## Syntax

```text
robustcopy <source> <destination> [<file>[ ...]] [<options>]
```

Supports **hybrid syntax**: both classic Robocopy `/SWITCH` flags (case-insensitive: `/mir`, `/MIR`, `/Mt:8`) and Unix/Linux `-short` / `--long` flags (`--mirror`, `--dry-run`, `-n`, `-r 3`, `-w 5`, `-j 8`, `--exclude`, `--exclude-dir`, `--log`, `--`) can be used or mixed freely. Linux absolute paths (such as `/home/user/src` or `/tmp/skip.txt` after `/XF` or `--exclude`) are automatically disambiguated from `/SWITCH` flags.

```bash
# Unix/Linux style equivalent
robustcopy /home/user/project /mnt/backup/project -e -j 8 --exclude-dir target node_modules --exclude '*.tmp' -r 3 -w 5 --log-append /tmp/backup.log --tee
```

## Supported Switches

### Copy Options
| Switch | Description |
| :--- | :--- |
| `/S` | Copy subdirectories, excluding empty directories. |
| `/E` | Copy subdirectories, including empty directories. |
| `/LEV:n` | Copy only the top `n` levels of the source directory tree. |
| `/Z` | Restartable mode (writes `.<name>.robustcopy.part` + `.meta` and resumes on retry). |
| `/CREATE` | Create directory tree and zero-length files only. |
| `/SL` | Copy symbolic links as links instead of dereferencing targets. |
| `/COPY:flags` | File properties to copy (`D`=Data, `A`=Attributes/mode, `T`=Timestamps, `S`=Security/mode, `O`=Owner, `U`=Auditing). Default: `DAT`. |
| `/DCOPY:flags` | Directory properties to copy (`D`=Data, `A`=Attributes/mode, `T`=Timestamps). Default: `DA`. |
| `/COPYALL` | Equivalent to `/COPY:DATSOU`. |
| `/NOCOPY` | Copy no file info (useful with `/PURGE`). |
| `/NODCOPY` (`--no-dcopy`) | Copy no directory info (overrides `/DCOPY`). |
| `/TIMFIX` (`--timfix`) | Fix file timestamps on existing same-size files without re-copying data. |
| `/J` (`--unbuffered`) | Copy using unbuffered I/O (`O_DIRECT` when supported by filesystem). |
| `/SPARSE:YES\|NO` (`--sparse`) | Preserve zero-filled regions as sparse holes (`YES`) or write zeros (`NO`). |
| `/PURGE` | Delete destination files and directories that no longer exist in source. |
| `/MIR` | Mirror directory tree (equivalent to `/E` + `/PURGE`). |
| `/MOV` | Move files (delete source files after successful copy). |
| `/MOVE` | Move files and directories (delete source files and emptied subdirs after copy). |
| `/FFT` | Assume FAT file times (2-second timestamp granularity). |
| `/DST` | Compensate for 1-hour Daylight Saving Time differences. |
| `/XJ` | Exclude symbolic links (both files and directories). |
| `/XJD` | Exclude symbolic links for directories. |
| `/XJF` | Exclude symbolic links for files. |
| `/MT[:n]` | Multi-threaded copy with `n` threads (default `8`, range `1..=128`). Incompatible with `/IPG`. |
| `/IPG:ms` | Inter-packet gap in milliseconds between chunks. Incompatible with `/MT`. |
| `/IOMAXSIZE:n` (`--io-max-size`) | Requested max I/O size per read/write cycle (`K`/`M`/`G` suffix). |
| `/IORATE:n` (`--io-rate`) | Throttle copy throughput to `n` bytes/sec (`K`/`M`/`G` suffix). |
| `/THRESHOLD:n` (`--io-threshold`) | Minimum file size threshold for `/IORATE` and `/IOMAXSIZE`. |

### File Selection Options
| Switch | Description |
| :--- | :--- |
| `/IF` | Include the following file patterns/names until the next switch. |
| `/XF file [...]` | Exclude files matching names, wildcards (`*`, `?`), or full paths. |
| `/XD dir [...]` | Exclude directories matching names, wildcards, relative paths, or full paths. |
| `/XC` | Exclude Changed files (same timestamp, different size). |
| `/XN` | Exclude Newer source files. |
| `/XO` | Exclude Older source files. |
| `/XL` | Exclude Lonely files (present only in source). |
| `/XX` | Exclude Extra files and directories (present only in destination). |
| `/IS` | Include Same files (force re-copy). |
| `/IT` | Include Tweaked files (same timestamp & size, different mode). |
| `/MAX:n` / `/MIN:n` | Exclude files larger / smaller than `n` bytes (supports `K`, `M`, `G`, `T` suffixes). |
| `/MAXAGE:n` / `/MINAGE:n` | Exclude files older / newer than `n` days (`n < 1900`) or `YYYYMMDD` date. |
| `/MAXLAD:n` / `/MINLAD:n` | Same as above using last access time (`atime`). |
| `/IA:[H][R][X]` / `/XA:[H][R][X]` | Include / exclude by Linux attributes: `H`=dotfile, `R`=read-only (`!0o200`), `X`=executable (`0o111`). |

### Retry, Monitoring, Logging & Job Options
| Switch | Description |
| :--- | :--- |
| `/R:n` | Number of retries on failed copies (default `1000000`). |
| `/W:n` | Wait time in seconds between retries (default `30`). |
| `/RH:hhmm-hhmm` (`--run-hours`) | Run hours window during which new copies may start (supports overnight). |
| `/PF` (`--per-file`) | Check `/RH` run hours window before each file rather than only per pass. |
| `/MON:n` / `/MOT:m` | Monitor source tree; re-run when `n` changes occur or after `m` minutes if changed. |
| `/L` | List-only (dry-run: performs no copy, timestamp, or delete operations). |
| `/X` / `/V` | Report all extra files (`/X`) or verbose skipped files (`/V`). |
| `/TS` / `/FP` / `/BYTES` | Show timestamps (`/TS`), full source paths (`/FP`), or raw byte sizes (`/BYTES`). |
| `/NS` / `/NC` / `/NFL` / `/NDL` / `/NP` | Suppress size, class, file list, dir list, or progress output. |
| `/ETA` (`--eta`) | Show live percentage and estimated time remaining on terminal stderr. |
| `/NJH` / `/NJS` | Suppress job header (`/NJH`) or job summary (`/NJS`). |
| `/LOG:file` / `/LOG+:file` | Write or append output to `file` (also `/UNILOG:` / `/UNILOG+:`). |
| `/TEE` | Output to stdout in addition to the log file. |
| `/JOB:name` / `/SAVE:name` | Load or save parameters from/to a `.rcj` job file. |
| `/QUIT` / `/NOSD` / `/NODD` / `/SD:p` / `/DD:p` | Job control switches. |

## Bitmapped Exit Codes

RobustCopy returns Microsoft Robocopy's standard bitmapped exit codes:

| Code | Meaning |
| :--- | :--- |
| `0` | No files were copied. No failures occurred. |
| `1` | One or more files/directories were copied successfully. |
| `2` | Extra files or directories were detected in destination. |
| `4` | Mismatched files or directories (file vs directory conflict) were detected. |
| `8` | Some files or directories could not be copied (retry limit exceeded). |
| `16` | Serious/fatal error (invalid CLI parameters, missing source directory, or log open error). |

Combinations are bitwise ORs (e.g., `3` = files copied + extras detected). Any exit code `>= 8` indicates at least one failure.
