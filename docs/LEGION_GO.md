# Legion Go (Bazzite)

Each push to `main` runs `.github/workflows/edge.yml`. The workflow builds the Linux x86-64 binary in Ubuntu 22.04 and publishes it to the `edge` prerelease as `ra2-rs-linux-x86_64.gz` and `ra2-rs-linux-x86_64.gz.sha256`. The workflow moves the `edge` tag to the commit it built. A newer push cancels a build that is still running.

The Steam shortcut starts the launcher `tools/legion-go/ra2-rs`. Before the game starts, the launcher does these steps:

1. It downloads the checksum file, with a 5-second limit.
2. If the checksum differs from `.edge/sha256`, it downloads the build, with a 120-second limit.
3. It checks the SHA-256 and runs `--version` on the new binary.
4. It replaces `.edge/ra2-rs` only when steps 2 and 3 succeed.

If the device is offline or a step fails, the launcher starts the installed build. Each launch adds a line to `.edge/update.log`.

## Install

The game folder is `~/Games/RobotArena2`. It holds the content from the playtest archive (see `PLAYTEST.md`), the launcher, and `.edge/`. Settings are in `.ra2-rs/` in the same folder, so updates keep them.

1. Unpack the playtest content archive into `~/Games/RobotArena2`.
2. Copy `tools/legion-go/ra2-rs` to `~/Games/RobotArena2/ra2-rs` and make it executable.
3. Add the launcher to Steam:

   ```sh
   steamos-add-to-steam ~/Games/RobotArena2/ra2-rs
   ```

   The first launch needs a network connection, because it downloads the first build.

## Update the launcher

The launcher does not update itself. After a change to `tools/legion-go/ra2-rs`, copy the new file to the device again.
