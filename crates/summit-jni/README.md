# Android JNI boundary

The Android client has no JNI declarations yet. This crate defines the proposed
contract for `org.summit.mobile.NativeBridge` and builds `libsummit_jni.so`
(`System.loadLibrary("summit_jni")`). Kotlin declarations:

```kotlin
package org.summit.mobile

object NativeBridge {
    init { System.loadLibrary("summit_jni") }
    external fun start(interfaceName: String, interfaceIndex: Int,
        identityPath: String, trustPath: String, cachePath: String,
        receivePath: String): Long
    external fun cancel(generation: Long)
    external fun poll(generation: Long): String
    external fun stopAndJoin(generation: Long)

    // In-process mobile control — dispatched straight into the running
    // node's authenticated API router (tower::Service::oneshot), no socket
    // and no bearer token ever leave native memory.
    external fun listPeers(generation: Long): String
    external fun trustPeer(generation: Long, key: String): String
    external fun blockPeer(generation: Long, key: String): String
    external fun sendMessage(generation: Long, to: String, text: String): String
    external fun status(generation: Long): String
    external fun trustList(generation: Long): String
    external fun trustPending(generation: Long): String
    external fun files(generation: Long): String
    external fun messages(generation: Long, peer: String): String
}
```

`start` launches a worker and returns a positive opaque generation, **not** a
startup success. Only one generation can exist, including after failure or exit,
until `stopAndJoin` completes. Inputs are a selected interface name and its
positive index and absolute app-private paths. Native code checks the index at
startup. It creates and owns a fresh loopback listener and random bearer token;
no file descriptor is transferred, and neither the token nor the port are ever
handed to Kotlin. Poll from a service-owned background thread:

* `{"state":"starting"}` while startup is pending.
* `{"state":"running"}` once the node starts.
* `{"state":"failed","error":"..."}` on startup failure, worker panic, or
  unexpected node exit. Errors are intentionally generic.
* `{"state":"stopped"}` after cancellation.

Poll throughout the generation to detect exit. `cancel` is nonblocking and may
be called during startup or running; `stopAndJoin` requests cancellation and
blocks until the worker and its runtime are destroyed. Call it off the Android
main thread even after failure, and before restarting or destroying the owner.
Unknown/stale IDs and invalid calls throw `IllegalStateException`. No callbacks
are made from native threads.

## Mobile control calls

Once `poll` reports `"running"`, the mobile control calls dispatch through
the node's production API router entirely in-process — no TCP connection, no
bearer token leaves native memory. Each takes the current `generation` plus
whatever typed arguments the operation needs and blocks the calling (Kotlin)
thread until the operation completes against the node's own tokio runtime.

* `listPeers` / `status` / `trustList` / `trustPending` / `files` take only
  `generation` and return the same JSON shape as `GET /api/peers`,
  `GET /api/status`, `GET /api/trust`, `GET /api/trust/pending`, and
  `GET /api/files` respectively.
* `trustPeer`/`blockPeer` take `generation` plus a 64-hex-char public `key`.
* `sendMessage` takes `generation` plus `to`/`text` (recipient and body).
* `messages` takes `generation` plus a 64-hex-char `peer` key and returns the
  same shape as `GET /api/messages/{peer}`. An invalid hex key is rejected
  natively (surfaces as an `{"error":"..."}` payload, not an exception).

* Success returns the operation's JSON response body as a `String`, e.g.
  `listPeers` returns the same JSON shape as `GET /api/peers`.
* An application-level failure (bad hex, unknown peer, etc.) also returns a
  `String`, shaped `{"error":"..."}` — check for that key before treating the
  result as a success payload.
* `IllegalStateException` is thrown only for generation-level problems: an
  unknown/stale generation ID, a generation that hasn't reached `"running"`
  yet (or wasn't started with mobile support), or a channel that has already
  been closed by node shutdown. These mean "this generation can't be talked
  to", never "the operation itself failed".

The control channel is closed automatically before node shutdown finishes, so
any call that was in flight when `stopAndJoin`/shutdown began either completes
normally or fails cleanly — it is never dropped mid-dispatch.

This contract requires integration on the Kotlin side; it is not an APK or a
device verification. Android packaging and 16 KiB compatibility remain separate
integration work.
