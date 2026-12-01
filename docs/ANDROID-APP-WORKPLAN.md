# Android app work plan: mobile UI/UX and file handling

Grounded in docs/ANDROID-APP.md ("UI and local control boundary", "Delivery gates"),
ANDROID-PROGRESS.md, the current code, and four S21 screenshots taken after the
first app-UID chat worked (dashboard, empty Msgs, Msgs with sent bubble, Msgs
with received bubble). Covers what the phone screens look like today and what
sending/receiving files needs. Does not cover transport/session work.

Conventions: file:line references are approximate to the lines read for this
plan and may drift a few lines with unrelated edits. Size: S = part of a day,
M = 1-3 days, L = needs its own design/implementation pass.

## Order of work (decided)

1. **UI first: P0-1 to P0-5, then P1-4 (accessibility).** The screens
   don't depend on how two devices are linked. Shared Wi-Fi, a phone hotspot
   or a Wi-Fi Direct group all reach the same node API, so the UI should
   present a *link* (name, kind, up/down) and never assume a router or a
   network name. Build to that, and Direct mode later adds a link kind, not
   a redesign.
2. **Files: P0-6, P1-1 to P1-3.**
3. **Direct mode** (below). It's proposed, and needs a spec amendment before
   implementation.

## Mobile information architecture (proposal)

Current nav is `Sidebar.jsx`'s 60px icon rail (Home/Compute/Files/Msgs/System),
unchanged for a 360dp WebView — it already filters Compute/System out on the
mobile origin (`NAV_ITEMS.filter(... !['compute','system'].includes(item.id))`)
but keeps the desktop rail layout. Proposed phone IA:

- **Bottom nav, 4 tabs**: `Peers` / `Chat` / `Files` / `Me`. Replaces the left
  rail entirely on mobile (desktop keeps the rail; branch in `AppShell.jsx` on
  `MobileWebView.ORIGIN` the same way `Sidebar.jsx` already branches).
- **Peers** (home screen): list of discovered peers with trust state chip
  (Unknown/Pending/Trusted/Blocked), tap -> **Peer detail**: full 64-hex public
  key in a monospace block that wraps (never truncates), a copy button, a QR
  code of the key for an out-of-band second-device comparison, and Trust/Block
  actions (`TrustControls.jsx` logic, restyled). No "node inspector", no
  session/cache/schema data (those stay desktop-only, per spec "hide
  desktop-only controls").
- **Chat**: one thread per trusted peer, full-width message list, composer
  with a paperclip for file send. Untrusted-peer chat is not reachable from
  here; see Trust-pending flow below.
- **Files**: two sections, "Sent" and "Received", each a flat list with
  name/size/state (Queued/Sending/Sent/Receiving/Received/Failed) and a
  per-item "Save as" for received files. A floating "+" opens the document
  picker.
- **Me**: node identity (short + full key, copy/QR), Start/Stop (native, see
  below), node status (LIVE/peers/sessions only, no compute/cache/schema
  rows), the current link ("Wi-Fi: <network>" today; "Direct: <group>" once
  Direct mode exists), app settings, notification permission state.

This removes desktop vocabulary (cache, schemas, services, compute, sessions
inspector, "daemon") from every mobile screen by construction rather than by
hiding widgets inside a reused desktop layout.

## Not in v1 (carried from the spec, repeated here so this plan doesn't drift)

Group chat, read receipts/delivery guarantees beyond queued-vs-received,
history that survives process death, cellular relay, Wi-Fi Direct group
creation (see Direct mode below; proposed, not yet in v1), remote compute UI, boot autostart, iOS,
Play Store listing, files above 16 MiB, any filesystem path exposed to JS.

## Direct link (no router): Wi-Fi Direct

**Prototype result (Galaxy S21 SM-G991U, Android 11 <-> Linux desktop, shell
daemon, not the app):** Summit works over Wi-Fi Direct unchanged. The
protocol only needs a shared link with IPv6 link-local, and a Wi-Fi Direct
group provides one.

- Group formation: desktop NetworkManager `wifi-p2p` connection to the
  phone's P2P address, `wifi-p2p.wps-method pbc`; the user tapped Accept on
  the phone. Negotiation chose the phone as group owner (`DIRECT-El-SM-G991U`,
  2.4 GHz ch 1); desktop interface `p2p-wlo1-N`, phone `p2p-wlan0-0`. The
  desktop stayed on its home Wi-Fi at the same time (its card allows
  1 managed + 1 P2P interface).
- Pitfall: when the phone requested PIN provisioning, Samsung showed a PIN
  entry dialog with a ~10 s timeout. Push-button mode with the user
  initiating "Accept" on the phone worked; design the app around push-button
  (or an in-app shown code), not a typed PIN.
- `scripts/android-smoke.sh --host-iface p2p-wlo1-N --phone-iface p2p-wlan0-0`:
  every stage passed — multicast discovery both ways, Noise session, directed
  messages both ways with sender acceptance, 1 MiB host->phone file with
  SHA-256 match. Evidence: `$TMPDIR/summit-smoke.zCb3dL`.
- An `adb shell` process could bind the P2P group interface (an open question
  in `docs/ANDROID.md` rung 2b); app-UID binding is still untested.

**Untested / to build:** in-app group creation and joining with
`WifiP2pManager` (permissions: `NEARBY_WIFI_DEVICES` on API 33+,
fine location on API 29-32, plus Wi-Fi Direct must be enabled); selecting the
P2P interface in `WifiLinks` instead of only Wi-Fi networks; group loss and
reconnect; screen-off behavior on a P2P group; phone-to-phone; a desktop-side
helper (NetworkManager D-Bus `WifiP2P.StartFind` + `wifi-p2p` connection) so
users don't run nmcli. Size: L. This is a spec change — v1 currently lists
"Wi-Fi Direct group creation" as out of scope.

### Direct mode: proposed first slice (needs a spec amendment)

The full Wi-Fi Direct feature is large because of peer search, deciding which
device hosts the group, the permissions, both ends of the link, more than one
link at once, and testing. This slice drops most of that and keeps what the
prototype proved:

- **One link at a time.** A `Link` setting with two values: `Wi-Fi`
  (today) and `Direct`. The node still starts on exactly one interface per
  generation, so `NodeOptions`, `MobileControl` and the Rust core don't
  change.
- **The phone always hosts.** In Direct mode `NodeService` calls
  `WifiP2pManager.createGroup()` (autonomous group owner, push-button joins
  only, no PIN), waits for `WifiP2pGroup.getInterface()`, resolves its index
  and IPv6 link-local address, then starts the node on that interface. Nobody
  negotiates who hosts and there's no peer search on the phone. A new
  `LinkSource` implementation (`DirectLinks`) sits next to `WifiLinks`, so the
  `NodeController` state machine is unchanged.
- **Pairing card in the UI.** The Me screen (and a banner on Peers) shows
  "Direct: <group name>", how many devices have joined, and "Waiting for a
  device to join". This is Android's own group name, never a Summit identity.
  Trust still means comparing full keys (P0-2).
- **Desktop helper.** `summit-ctl direct join` (Linux, NetworkManager D-Bus:
  `WifiP2P.StartFind`, then a `wifi-p2p` connection with `wps-method pbc`) lists
  nearby groups and joins one; the phone user taps Accept. Windows and macOS
  are out of scope for this slice (macOS has no Wi-Fi Direct).
- **Permissions:** `NEARBY_WIFI_DEVICES` (API 33+,
  `neverForLocation`), fine location on API 29-32 with a plain explanation
  shown before the system prompt, and the existing foreground service. Denial
  keeps Wi-Fi mode working and offers a Settings action.
- **Lifecycle:** removing the group stops the node, then joins it. Switching
  link kind is Stop, then Start. Screen-off and group loss get the same
  hardware checks as delivery gate 3.
- **Acceptance:** with no router, a Galaxy S21 and the Linux desktop run the
  delivery gate 3 sequence (discovery, session, trust, text both ways,
  multi-block file both ways, screen off for 120 s, reconnect) in the app.
  Then phone to phone once a second Android device is available.
- **Size:** M, plus the desktop helper (S-M). Out of this slice: phone joins
  another phone's group, staying on Wi-Fi and Direct at once, Wi-Fi Aware.

---

## P0 — blocks a usable phone release

### P0-1. Sidebar steals ~1/3 of width and clips bubbles/keys
- **Problem**: screenshots 1-4 all show the full desktop icon rail
  (`Sidebar.jsx`, `w-[60px]` plus the `ContextPanel`/conversation-list column
  layout in `MessagesView.jsx`) composed inside a 360dp WebView. In
  screenshot 4 the peer's full public key
  (`...c633654be4d69317ea83fe0eed000012bde49430e6ff275a`) is cut off at both
  edges, and a second conversation-list panel ("26...") is visible sliced
  behind the chat view. This is the exact failure the spec names ("peers,
  trust, chat and files must work at 360 dp width").
- **User-visible goal**: on a 360dp phone, no horizontal scrolling/clipping;
  one screen at a time (list or detail, not both side-by-side); full key
  readable.
- **Implementation**: add a mobile layout branch in `AppShell.jsx` (detect
  `window.location.origin === MobileWebView.ORIGIN`, already used in
  `Sidebar.jsx`) that renders the bottom-nav shell from the IA above instead
  of `Sidebar` + three-pane `ContextPanel`. `MessagesView.jsx` currently
  renders `ConversationList` + `ChatWindow` as side-by-side columns
  (`ContextPanel.jsx`); on mobile this must become a stack: conversation list
  OR chat window, navigated by `useUIState` route state, not CSS width.
- **Security constraints**: none beyond the existing render-as-text rule
  (already satisfied by `MessageBubble.jsx`'s `{message.content?.text}` text
  node, not `dangerouslySetInnerHTML`).
- **Acceptance test**: manual S21 check — open Msgs with 1 trusted peer; a
  360dp viewport screenshot shows the full peer key unclipped and the sent/received
  bubbles from screenshots 3-4 with no horizontal scrollbar; Playwright/jsdom
  test at 360x640 asserting no element's `scrollWidth > clientWidth` on
  Peers/Chat/Files/Me.
- **Size**: L (new shell + two view reflows).

### P0-2. Peer key comparison is impractical (truncated, no out-of-band aid)
- **Problem**: spec requires "compare full keys out of band before trusting a
  peer." Screenshot 4's header shows the key sliced to one line with no wrap;
  there is no peer-detail screen at all today — trust happens inline in
  `TrustControls.jsx` with only a `publicKey` prop, no display of it in the
  component itself.
- **User-visible goal**: a peer-detail screen (per IA) with the full key in a
  wrapped monospace block plus a QR code, so two phones (or phone+desktop) can
  diff the string or scan-compare without a terminal.
- **Implementation**: new `zenith/src/components/peers/PeerDetail.jsx`
  (mobile-only route) rendering `peer.publicKey` in a `break-all` monospace
  block, a `CopyButton.jsx` (already exists), and a QR via a small dependency-
  free canvas QR encoder (vendor one, e.g. `qrcode` npm, ~shared chunk already
  bundled offline per progress notes "assets/zenith offline-checked" — must
  stay offline, no CDN fetch) rendered from the key string only (no secrets).
  Reuse `TrustControls.jsx` for the Trust/Block buttons.
- **Security constraints**: QR encodes only the public key (already
  broadcastable identity, not the bearer token); never render/transmit the
  mobile API token here or anywhere in JS.
- **Acceptance test**: manual S21 — before trusting a peer, open peer detail,
  read full 64 hex chars without scrolling horizontally, compare against
  desktop `node id`/key output; component test asserting the rendered text
  node equals the full `publicKey` prop (not a `shortKey()` call).
- **Size**: M.

### P0-3. Desktop-only concepts surface on mobile (cache/schemas/services/compute/sessions/daemon)
- **Problem**: screenshot 1's dashboard shows "0 compute tasks", "cache 0
  chunks 0 B" and "NETWORK TOPOLOGY ... 2 nodes" styled for a desktop
  dashboard; `mobile.js` already fakes these endpoints (`getCacheStats`,
  `getSchemas`, `getServices`, `getComputeTasks` resolve to empty constants) so
  the *data* layer is handled, but `DashboardView.jsx` still renders
  `ComputeSummary.jsx`/`CachePanel`-style widgets referencing "daemon",
  "chunks", "tasks" regardless of origin.
- **User-visible goal**: mobile dashboard ("Me" screen) shows only
  peer/session counts and LIVE status; no compute/cache/schema/service rows,
  no "daemon" wording anywhere in mobile strings.
- **Implementation**: in `DashboardView.jsx`, branch on
  `MobileWebView.ORIGIN`-equivalent origin check (export the constant from a
  shared `isMobile()` helper in `zenith/src/lib/platform.js`, new file) to
  render a reduced widget set — reuse `NetworkWidget.jsx`'s peer/session
  counters, drop `ComputeSummary.jsx`, `CachePanel`-derived widgets, and any
  "NETWORK TOPOLOGY" node-graph visualization (`NetworkMap.jsx`/
  `MeshCanvas.jsx`) which is desktop debugging chrome, not something a phone
  owner needs. Audit copy strings for "daemon"/"schema"/"service" (`grep -rn
  daemon zenith/src/components`) and rename to "node"/"connection" in any
  string a mobile user can see.
- **Security constraints**: none (pure UI); confirms the spec's existing
  "compute must neither advertise, execute nor expose submission routes on
  mobile; hiding its UI is insufficient" is backed by `mobile.js`'s rejected
  ops already — this item is UI cleanup layered on an already-correct backend.
- **Acceptance test**: manual S21 screenshot of the Me/dashboard screen has no
  "compute", "cache", "schema", "service", "daemon", or topology graph;
  snapshot test of `DashboardView` rendered with mobile origin.
- **Size**: M.

### P0-4. No native Start/Stop surface tied to the WebView
- **Problem**: spec: "Keep a native Start/Stop surface usable even if the
  WebView fails." Screenshots show "START SHARING"/"STOP SHARING"/"APP
  SETTINGS" as plain native buttons stacked *above* the WebView, with no
  visible binding to the WebView's own connection state (the WebView still
  independently renders LIVE/peer/session text) and no indication in the
  native UI of current phase (`Stopped / WaitingForLink / Starting / Running
  / Stopping` per the spec's service state machine) — a user can't tell if
  "Start sharing" did anything until the WebView below separately updates.
- **User-visible goal**: native controls show current phase as text/icon
  independent of the WebView (so they work even if the WebView crashes/fails
  to load), and disable "Start" while already running/starting.
- **Implementation**: wherever `MainActivity`/the current layout wires these
  three buttons (locate via `grep -rn "START SHARING\|StartSharing" android/app/src/main`),
  bind button enabled-state and a status `TextView` to the service's phase
  (already modeled per "Runtime and ownership"'s state machine) via a
  `LiveData`/`StateFlow` the foreground service exposes, not by polling the
  WebView. Buttons become: Start (disabled when not Stopped), Stop (disabled
  when Stopped), a phase label, Settings.
- **Security constraints**: none; this is native-only chrome, no bridge
  involvement.
- **Acceptance test**: manual S21 — force-close/break the WebView (e.g. via
  airplane-mode-induced load failure) and confirm Start/Stop/phase label still
  function; instrumentation test asserting Start is disabled while phase is
  Starting/Running.
- **Size**: M.

### P0-5. No trust-pending prompt (messages from untrusted peers are buffered silently)
- **Problem**: `mobile.js`/`MobileOperations.kt` already expose
  `getTrustPending`/`TrustPending` route and `NodeOps.trustPending()`, so the
  backend tracks pending trust, but no Zenith component surfaces it — a
  message from an unknown peer has nowhere to appear and nothing prompts the
  user to compare+trust. Screenshot 2 ("No peers / Trust a peer to message")
  confirms chat is unreachable pre-trust with no call to action beyond the
  empty string.
- **User-visible goal**: when `getTrustPending()` is non-empty, show a banner
  on Peers ("New peer wants to connect — compare keys") that opens
  `PeerDetail` (P0-2) with Trust/Block front and center; don't silently show
  "No peers."
- **Implementation**: `DaemonContext.jsx` already polls (per `mobile.js`
  fallback comments); add a `trustPending` field to its polled state, surface
  it from a new `zenith/src/components/peers/PendingBanner.jsx`, wired into
  the mobile Peers screen (P0-1's new shell).
- **Security constraints**: never auto-trust (spec, "Never auto-trust");
  banner only links to the manual compare+trust flow, no "trust all" action.
- **Acceptance test**: manual — from desktop, discover-but-don't-trust the
  phone, send a message; phone Peers screen shows the pending banner within
  one poll interval (2s per `ChatWindow.jsx`'s existing interval); component
  test with a mocked `getTrustPending` returning a peer.
- **Size**: M.

### P0-6. No document picker / file send path end-to-end
- **Problem**: `mobile.js`'s `sendFile` already calls through to
  `pickAndSendFile`, and `MobileAdapter.reply` in `MobileWebView.kt` rejects
  every operation except the six listed (`getStatus...sendMessage`) — "File
  transfer awaits native picker and quota implementation" is a literal code
  comment there. `RoutedMobileOperations`/`ApiRoute` in
  `MobileOperations.kt` has no file-send route at all. Nothing in
  `android/app/src/main/java/org/summit/android` opens
  `ACTION_OPEN_DOCUMENT`. Rust-side enforcement exists and is tested
  (`storage.rs` `StoragePolicy::mobile()` = 128 MiB budget / 16 MiB per file,
  `MOBILE_MAX_FILE_SIZE`, `files.rs` 413 over limit) but is unreachable from
  the phone.
- **User-visible goal**: tap "+" in Files or the paperclip in Chat, pick a
  file via Android's picker, see it progress Queued -> Sending -> Sent (or a
  clear quota/size error), and have the desktop peer receive it.
- **Implementation** (new work across three layers):
  - Kotlin: new `ApiRoute.SendFile(peer: String, uri: Uri)` is wrong — per
    spec, Kotlin must stream via `ContentResolver`, not hand a `content://`
    URI across the bridge at all. Add an `ACTION_OPEN_DOCUMENT` launcher in
    the hosting Activity/Fragment (`MainActivity` or wherever `MobileWebView`
    is installed — locate via `grep -rn "MobileWebView.install" android/app`),
    triggered by a new WebView->native request type
    (`"pickAndSendFile"` already named in `mobile.js`); on picker result, open
    an `InputStream` via `contentResolver.openInputStream(uri)`, read
    metadata (`DocumentFile.fromSingleUri` for display name/size), enforce the
    16 MiB cap client-side first (fast reject before any JNI call), then
    stream bytes through a new `NodeOps.sendFile(peer, name, bytes)` ->
    `NativeBridge.sendFile` JNI op into `crates/summit-jni`, which hands off
    to the existing `summit-services`/`summit-api` upload path
    (`crates/summit-api/src/handlers/files.rs`) so the same `StoragePolicy`
    enforcement applies.
  - `MobileOperations.kt`: add `ApiRoute.SendFile`, wire
    `RoutedMobileOperations.execute("pickAndSendFile", ...)` to it; keep the
    args shape to `{ target: publicKey }` only (per `mobile.js`'s existing
    call signature `invoke('pickAndSendFile', { target })`) — the URI never
    crosses into JSON/JS, it's resolved natively from the picker result before
    this call fires.
  - `MobileWebView.kt`: add `"pickAndSendFile"` to the `valid` operation
    allowlist (`keys == setOf("target") && string("target", 256)`), replacing
    the current `else -> false` fallthrough for it specifically.
  - `NodeOps`/JNI: add `sendFile(peer: String, displayName: String, stream: InputStream): String`
    to the `NodeOps` interface and `NativeBridgeOps`, backed by a new
    `summit-jni` export that writes to the private temp dir and calls the
    existing `storage.rs` publish path (reuse `renameat2(RENAME_NOREPLACE)`,
    don't duplicate it).
  - Zenith: `MessageInput.jsx`/`FilesView.jsx` need a file-picker trigger
    button wired to `api.sendFile`/`createMobileApi().sendFile` (already
    defined, just unused on mobile UI).
- **Security constraints** (all from the spec, all must hold):
  typed op only (`pickAndSendFile`, no generic upload route); Kotlin owns the
  picker and `ContentResolver` stream, JS never sees or sends a `content://`
  URI or a `File` object; never resolve `content://` to an arbitrary
  filesystem path — stream bytes directly; enforce the 16 MiB per-file cap at
  the picker (fast UX) *and* rely on the existing Rust 413 path as the source
  of truth; never overwrite a completed file (already solved by
  `renameat2(RENAME_NOREPLACE)`, reuse don't bypass); bearer token stays
  server-side in Kotlin/Rust, never passed through `mobile.js`.
- **Acceptance test**: manual S21 — pick a small (<16 MiB) file from Downloads,
  send to a trusted desktop peer, verify desktop receives it and SHA-256
  matches (same check as the delivery-gate-3 text/file test); pick a file
  >16 MiB and confirm a user-visible size error with no partial upload left in
  staging; JVM test for the new `NodeOps.sendFile`/`MobileOperations` routing
  with a fake transport; existing `summit-services`/`summit-api` tests already
  cover the server-side cap, re-run to confirm no regression.
- **Size**: L.

---

## P1 — needed before calling the phone release solid

### P1-1. No "Save as" export for received files
- **Problem**: spec requires `ACTION_CREATE_DOCUMENT` export; nothing in
  `android/app/src/main/java/org/summit/android` references it, and
  `FilesView.jsx`/`FileList.jsx` have no "Save as" affordance — received files
  sit only in private staging (per `storage.rs`), inaccessible to the user
  outside the app.
- **User-visible goal**: from Files > Received, "Save as" lets the user pick a
  destination via the system picker; file is copied out, original stays in
  app storage (or is cleaned up per existing cache policy).
- **Implementation**: new `ApiRoute`/typed op `"exportFile"` taking a file id
  (not a path); Kotlin resolves the id to its private staging path
  server-side, launches `ACTION_CREATE_DOCUMENT` with the stored display
  name, and copies bytes to the resulting URI via `ContentResolver.openOutputStream`.
  Wire into `FileList.jsx`/`TransferCard.jsx` per-received-item action.
- **Security constraints**: file id, not a path, crosses the bridge; Kotlin
  resolves it against its own staging index so JS can never request an
  arbitrary path.
- **Acceptance test**: manual S21 — receive a file, Save As to Downloads,
  confirm it opens outside the app and hash matches staging copy.
- **Size**: M.

### P1-2. No progress/queued-vs-received state in file UI
- **Problem**: spec: "Show queued versus received files accurately." Today
  `FileList.jsx`/`TransferCard.jsx` render whatever `getFiles()` returns with
  no defined state machine, and there is no send-in-progress state at all
  since P0-6 doesn't exist yet.
- **User-visible goal**: each transfer shows one of
  Queued/Sending/Sent/Receiving/Received/Failed with a progress indicator for
  Sending/Receiving.
- **Implementation**: extend the `files()` JSON shape returned by
  `NodeOps.files()`/Rust `files.rs` to include per-transfer state and
  bytes-transferred (check if `summit-services` already tracks this
  internally for desktop's `TransferSummary.jsx`/`TransferCard.jsx` — likely
  yes, reuse rather than reinvent); `FilesView.jsx` renders a progress bar for
  in-flight states.
- **Security constraints**: none beyond normal data flow.
- **Acceptance test**: manual S21 — send a ~10 MiB file over a slow link,
  observe Sending with advancing progress, then Sent; kill network mid-send,
  confirm Failed with cleanup (ties into P1-3).
- **Size**: M.

### P1-3. No cleanup UX for failed/incomplete transfers
- **Problem**: `storage.rs` already cleans incomplete transfers on
  stop/failure server-side ("clean incomplete transfers on stop/failure" is
  in the spec and backed by the private-temp + renameat2 design), but the UI
  has no way to show *why* a transfer disappeared or let the user retry.
- **User-visible goal**: a Failed transfer shows a one-line reason (quota,
  size, peer disconnected, permission) and a Retry action for sends only
  (receives can't be retried by the receiver).
- **Implementation**: surface the error reason already produced by
  `files.rs`'s 413/quota paths through `getFiles()`/`NodeOps.files()` into a
  `reason` field; `FileList.jsx` renders it; Retry re-invokes the same
  `pickAndSendFile`/send path with the cached URI permission (Android grants
  temporary read permission per picker call — note Retry may need a fresh
  pick if the grant expired).
- **Security constraints**: error text is server-controlled enum, not raw
  peer-supplied text, to avoid rendering untrusted strings as UI chrome.
- **Acceptance test**: manual S21 — attempt to send a file while over the 128
  MiB shared budget, confirm a specific "storage full" message, not a generic
  failure.
- **Size**: S.

### P1-4. Accessibility unverified (TalkBack, touch targets, font scaling)
- **Problem**: spec: "peers, trust, chat and files must work at 360 dp width
  with TalkBack labels." Screenshots show small text (8-11px Tailwind classes
  like `text-[8px]`/`text-[10px]`/`text-[11px]` throughout
  `MessageBubble.jsx`/`TrustControls.jsx`/`Sidebar.jsx`) and icon-only nav
  buttons with no checked `aria-label`/`contentDescription` equivalent for a
  WebView (`accessibilityTraversal`/ARIA via `role`/`aria-label` attributes,
  since Android TalkBack reads WebView ARIA). None of the current JSX
  components set `aria-label` on icon buttons (`Sidebar.jsx`'s nav buttons
  rely on a `title` attribute, which TalkBack does not reliably announce in a
  WebView).
- **User-visible goal**: TalkBack announces every interactive control; all
  tap targets >=48dp (Android accessibility guideline); text remains legible
  up to at least 130% system font scale without clipping.
- **Implementation**: audit and add `aria-label` to every icon-only button
  (`Sidebar.jsx` nav items, `CopyButton.jsx`, send button in
  `MessageInput.jsx`); raise the 8-10px text classes used for primary content
  (timestamps can stay small; body text like the chat bubble content at
  `text-[11px]` should move to a relative unit so OS font scaling applies —
  check whether Tailwind's arbitrary px values are being overridden by
  `text-size-adjust` in the WebView, since fixed px literally ignores system
  font scale); ensure nav buttons are >=48dp (`Sidebar.jsx`'s `w-10 h-10` is
  40px, under the 48dp target).
- **Security constraints**: none.
- **Acceptance test**: manual S21 — enable TalkBack, swipe through Peers/
  Chat/Files/Me, confirm every control is announced with a sensible label;
  set system font to largest, confirm no clipped text; manual tap-target
  check with Android's "show layout bounds" developer option.
- **Size**: M.

### P1-5. No notification for incoming messages
- **Problem**: spec's delivery/behavior sections discuss the foreground
  "connectedDevice" notification for the service itself but nothing covers
  notifying the user of an incoming message while the app isn't foregrounded
  — confirmed absent from `MainActivity`/service code searched for this plan
  (no `NotificationManager`/`NotificationCompat` reference for message
  events).
- **User-visible goal**: a message from a trusted peer while the app is
  backgrounded posts a notification (peer short key + message preview,
  respecting Android 13+ notification permission already requested per the
  spec's "Runtime and ownership").
- **Implementation**: the foreground service (already running per spec)
  polls/receives message events from the JNI generation; on a new inbound
  message for a *trusted* peer, post a `NotificationChannel` notification
  (separate channel from the persistent foreground one) with tap-to-open
  deep-linking into that peer's Chat screen.
- **Security constraints**: notification preview must not render an
  untrusted-peer's text (trust-pending senders are buffered per P0-5, not
  notified, until trusted) — avoids surfacing unverified peer content as
  system UI.
- **Acceptance test**: manual S21 — background the app, send a message from
  desktop to a trusted phone peer, confirm a notification appears with
  correct preview; send from an untrusted/pending peer, confirm no
  notification (only the P0-5 in-app banner once opened).
- **Size**: M.

---

## P2 — polish, do after the above ship

- **P2-1.** Peer list empty/zero states beyond "No peers" (e.g. distinguish
  "no link" vs "link up, no peers yet" vs "peer discovered, not trusted") —
  S.
- **P2-2.** Message delivery status per-bubble (sent-but-unconfirmed vs
  delivered) consistent with the spec's "do not imply text was read" — M.
  Keep this distinct from read receipts, which are explicitly out of v1.
- **P2-3.** Dark/light theme or at minimum confirm the dashboard's dark theme
  (screenshots) respects system contrast settings — S.
  Pull-to-refresh on Peers/Files instead of the fixed polling intervals seen
  in `ChatWindow.jsx` (2s) — S.
- **P2-4.** Swipe-to-block/trust gestures on the Peers list — S.
- **P2-5.** File type icons / thumbnails in `FileList.jsx` beyond a generic
  file icon — S.
