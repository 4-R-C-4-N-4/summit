# Summit project memory

[`.claimbase`](../.claimbase) pins the project name `summit` across checkout paths. It names the project; it does not contain the knowledge database or populate a fresh store. The table records the initial claims in the configured store and links each one to evidence in this repository (baseline `41fff48`). These are observations of the implementation, not proposed Android features or hardware test results.

| Question | Recorded observation | Evidence |
| --- | --- | --- |
| Can discovery cross subnets? | No. Announcements go to `ff02::1` on UDP 9000 on the selected link; Summit does not relay discovery. | [Link model](../README.md#what-direct-means), [broadcast destination](../crates/libsummit/src/capability/broadcast.rs) |
| What identifies an authenticated peer? | The static key proven in the Noise_XX handshake, not a key or address in an unsigned announcement. | [Protocol overview](../README.md#how-it-works), [discovery limitations](ANDROID.md#known-gaps) |
| Where should a new host embed the node? | `summitd` is a CLI host for `libsummit`: it passes `NodeOptions` to `Node::start`, drives `Node::run`, and requests shutdown through `ShutdownHandle`. | [Daemon entry point](../crates/summitd/src/main.rs), [node lifecycle](../crates/libsummit/src/node.rs) |
| Is the control API a peer endpoint? | No. The control listener binds IPv4 loopback (`127.0.0.1`), separate from IPv6 peer transport. Loopback binding does not authenticate callers. | [API listener](../crates/summit-api/src/lib.rs), [authentication gap](ANDROID.md#known-gaps) |
| Which integration runner treats missing prerequisites as failure? | `scripts/integration-rootless.sh` builds outside the network namespaces, then runs the suite offline with `SUMMIT_REQUIRE_INTEGRATION=1`. | [Runner](../scripts/integration-rootless.sh) |
| What does the simulated Android test prove? | The dry run exercises the smoke harness with fake adb and Linux namespaces; even `--filter-multicast` does not measure phone radio or power management behavior. | [Dry-run setup](../scripts/android-smoke-dryrun.sh), [hardware ladder](ANDROID.md#testing-connectivity-without-a-lab-of-hardware) |
| Does the Android cross-build produce an APK? | `scripts/build-android.sh` produces `summitd` and `summit-ctl` executables, not a JNI library or an APK. | [Build targets](../scripts/build-android.sh) |

To spot-check retrieval, ask Claimbase in project `summit`: “Which integration runner prevents namespace tests from silently skipping?” The answer should identify the rootless runner and its require flag. When behavior changes, use the linked source to correct the existing claim rather than adding a contradictory one.
