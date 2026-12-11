# CONNECTOR-SEAM.md — Web K ⇄ Rust/TDLib connector seam map

Repo: `telegram-rust-desktop`. Web K fork: `webk/` (pinned snapshot, commit `9d427e7` per
`docs/DECISION-gpl-webk-fork.md:8-10`). Rust backend: `src-tauri/src/` (`MockEngine`), contract in
`CONTRACT.md`. All `file:line` below are repo-root-relative unless stated. Read-only investigation;
no builds or installs were run.

Counting note (evidence discrepancy): `docs/DECISION-gpl-webk-fork.md:18` says "383 distinct
invoked in-tree". A recount of literal first-argument strings to
`invokeApi{,Single,After,Cacheable}('…')` in `webk/src` (excluding `src/tests`, `src/vendor`)
gives **443 unique / 473 calls**; including the object form
`invokeApiSingleProcess({method:'…'})` gives **568 unique / 606 calls**. The 383 figure appears to
use a narrower counting rule. Either way the long tail is >550 distinct TL method strings; the MVP
subset in §7 is ~45.

---

## Summary verdict

**Viable — but only at the `ApiManager.invokeApi` transport layer inside the worker realm, not by
replacing the worker with a manager-forwarding shim.**

Why: the UI tab holds only *proxies* of the ~51 app managers
(`webk/src/lib/getProxiedManagers.ts:141-156`); the real managers — with their caches, IndexedDB
storages, mirrors, and update processing — live **inside** the SharedWorker
(`webk/src/lib/mainWorker/index.worker.ts:462-464` starts `appManagersManager`, which builds all
four account slots at `webk/src/lib/appManagers/appManagersManager.ts:193-225` via
`webk/src/lib/appManagers/createManagers.ts:68-134`). A shim that sits where the worker was and
forwards `manager.*` calls to Rust would have to reimplement all of that stateful logic in Rust.

The actual MTProto surface those managers touch is one function:
`ApiManager.invokeApi(method, params, options)` (`webk/src/lib/appManagers/apiManager.ts:1000`),
whose only network act is `cachedNetworker.wrapApiCall(method, params, options)`
(`webk/src/lib/appManagers/apiManager.ts:1083`). Everything above it
(`invokeApiSingle/SingleProcess/Hashable/Cacheable/After` in
`webk/src/lib/appManagers/apiManagerMethods.ts:95-316`) and everything below the managers
(storages, mirrors, `apiUpdatesManager`) can stay byte-identical if the shim:

1. short-circuits networker acquisition in `ApiManager.getNetworker`
   (`webk/src/lib/appManagers/apiManager.ts:645-806` — auth-key loading, `authorizer.auth` :738,
   temp keys :764, transport choice :712/:801) and returns a fake networker whose
   `wrapApiCall` is `tl_invoke` to Rust; and
2. feeds synthesized TL `Updates` objects into the same callback real servers use:
   `MTPNetworker` default case → `updatesProcessor?.(message)`
   (`webk/src/lib/mtproto/networker.ts:2270`) → `networkerFactory.updatesProcessor`
   (`webk/src/lib/appManagers/networkerFactory.ts:75`) →
   `apiManager.setUpdatesProcessor` (`webk/src/lib/appManagers/apiManager.ts:996-998`) →
   `apiUpdatesManager.processUpdateMessage` (registered at
   `webk/src/lib/appManagers/apiUpdatesManager.ts:1206`).

**Smallest insertion point (two one-function hooks):**

- Transport: `ApiManager.invokeApi` — `webk/src/lib/appManagers/apiManager.ts:1000`
  (specifically replace the `getNetworker(...).then(...)` block at :1229-1244 and the
  `wrapApiCall` call at :1083; keep the retry/error wrapper at :1033-1069 and :1092-1226).
- Realm: `ApiManagerProxy.registerWorker` — `webk/src/lib/apiManagerProxy.ts:1163`
  (add a Tauri branch next to the existing `Modes.noWorker` MessageChannel loopback at
  :1168-1178, reusing `connectInProcessTab` at `webk/src/lib/mainWorker/index.worker.ts:638-643`).
  In-process is preferred for MVP because Tauri IPC (`window.__TAURI_INTERNALS__`, see
  `CONTRACT.md:43`) exists only in the window realm — a real Worker/SharedWorker realm has no
  direct Tauri `invoke`.

---

## 1. Boot path

Entry: `webk/index.html:312` loads `<script src="src/index.ts" type="module">` (Handlebars
`{{title}}` at :10, CSP at :9). `src/index.ts` imports the app config first
(`webk/src/index.ts:9`, `App from '@config/app'`) and the proxy singleton
(`webk/src/index.ts:28`, `apiManagerProxy`), whose constructor
(`webk/src/lib/apiManagerProxy.ts:258-746`) immediately registers workers
(`registerWorker()` at :469-471 unless `VITE_MTPROTO_SW`, `registerServiceWorker()` :473,
`registerCryptoWorker()` :474 — the latter two fire-and-forget).

Main sequence is the `DOMContentLoaded` handler at `webk/src/index.ts:436`:

1. `setWorkerProxy` side-effect import (`webk/src/index.ts:444`; defined
   `webk/src/helpers/setWorkerProxy.ts:29-46`).
2. `rootScope.managers = getProxiedManagers()` (`webk/src/index.ts:478`) — tab-side manager proxies.
3. Passcode unlock gate (`webk/src/index.ts:489-503`), language pack from cache (:497, :545).
4. `apiManagerProxy.loadAllStates()` (`webk/src/index.ts:513`) →
   `loadStateForAllAccountsOnce()` (`webk/src/lib/apiManagerProxy.ts:1250-1265`) →
   `loadStateForAccount` reads `AccountController` slot + `StateStorage`/`commonStateStorage`
   from IndexedDB (`webk/src/lib/appManagers/utils/state/loadState.ts:295-303`). Defaults come
   from `STATE_INIT` when storage is empty (`webk/src/lib/appManagers/utils/state/loadState.ts:308-309`),
   including `authState: {_: IS_MOBILE ? 'authStateSignIn' : 'authStateSignQr'}`
   (`webk/src/config/state.ts:661-663`) — **desktop boots to the QR card by default** (see §9.1).
5. `singleInstance.start()` (`webk/src/index.ts:522-523`, multi-tab guard).
6. `apiManagerProxy.sendAllStates(allStates)` (`webk/src/index.ts:526` and again :558) →
   `invoke('state', {...state, accountNumber})` for slots 1..4
   (`webk/src/lib/apiManagerProxy.ts:1344-1357`), handled worker-side at
   `webk/src/lib/mainWorker/index.worker.ts:164-226`.
7. Branch on persisted `authState` (`webk/src/index.ts:605`, :644): not signed in →
   `mountAuthFlow(authState, …)` (:687-702, defined
   `webk/src/pages/mountAuthFlow.tsx:52-87`); signed in → `bootstrapIm()` (:700, :709-734).

**api_id / api_hash / config supply:** build-time env only.
`App.id = +import.meta.env.VITE_API_ID`, `App.hash = import.meta.env.VITE_API_HASH`
(`webk/src/config/app.ts:17-18`), plus `VITE_PUSH_SERVER_KEY`, `VITE_VERSION(-FULL)`, `VITE_BUILD`,
`VITE_LANG_PACK_VERSION` (:19-23). The snapshot ships a populated `webk/.env` (16 vars, lines 1-16:
`VITE_API_ID`, `VITE_API_HASH`, `VITE_PUSH_SERVER_KEY`, `VITE_VERSION=2.3`, `VITE_BUILD=687`,
`VITE_MTPROTO_WORKER=1`, `VITE_MTPROTO_SW=` (empty), `VITE_MTPROTO_AUTO=1`,
`VITE_MTPROTO_HAS_HTTP=1`, `VITE_MTPROTO_HAS_WS=1`, …). `.env.local.example` is **0 bytes**;
`webk/vite.config.ts:53-56` copies it to `.env.local` in dev if missing (i.e. copies nothing
useful — values must come from `.env`). Main-domain override hardcodes `App.id=2496` etc. when
hostname is `web.telegram.org`/`webk.telegram.org` (`webk/src/config/app.ts:11,28,41-45`); a Tauri
origin won't match, so env values are used. There is **no runtime config file and no user-supplied
credentials UI** — `CONTRACT.md:8-11`'s keychain `credentials_set` flow has no Web K counterpart;
the connector must either bake spike credentials into the Tauri build's `.env`/Vite env, or add a
pre-boot hook (see §10).

**What must exist to reach the login screen:** (a) the worker realm must answer SuperMessagePort
invokes — `sendAllStates` awaits `invoke('state')`
(`webk/src/lib/apiManagerProxy.ts:1348-1356`); a silent worker is detected after
`WORKER_ANSWER_TIMEOUT = 15e3` (`webk/src/lib/apiManagerProxy.ts:189`, logic :1236-1247) and the
page reloads instead of mounting auth; (b) IndexedDB readable on the main thread for
`loadAllStates` (`webk/src/lib/appManagers/utils/state/loadState.ts:299-303`); (c) worker-side
managers must be constructible, which awaits the crypto threaded-worker pool unless
`Modes.noWorker` (`webk/src/lib/appManagers/appManagersManager.ts:198-206`, handshake
`threadedPort` at :119-133).

## 2. invokeApi path: managers → proxy → worker → networker

There are **two hops**, and `invokeApi` itself only exists on the second:

**Hop A — tab UI → worker managers (SuperMessagePort).** UI code calls
`rootScope.managers.<manager>.<method>(...)`. The tab-side proxy
(`webk/src/lib/getProxiedManagers.ts:141-156`) turns each property access into
`apiManagerProxy.invoke('manager', {name, method: p, args, accountNumber}, ack)`.
`SuperMessagePort.invoke` (`webk/src/lib/superMessagePort.ts:806-869`) builds an `InvokeTask`
(`createInvokeTask` :764-771 → `{type:'invoke', payload:{type, payload, withAck, void}, id}`),
queues it (`pushTask` :773-781), optionally batches (`releasePending` :386-447, `batch` task
type :49-52), and calls `port.postMessage(task, transfer)` (`webk/src/lib/superMessagePort.ts:353-374`).
With `withAck=true` it returns `AckedResult<T> = {cached: boolean, result: Promise<T>}`
(`webk/src/lib/superMessagePort.ts:77-80`, resolved in `processAckTask` :560-605); otherwise a
plain `Promise<Awaited<ReturnType>>`. Worker side: `processInvokeTask`
(`webk/src/lib/superMessagePort.ts:680-753`) looks up `this.listeners[innerTask.type]` (:701),
invokes it, and replies `{type:'result', payload:{taskId, result}}` or `{…, error}` (:736-752);
`void` invokes get no reply (:710-712). The `'manager'` listener dispatches to the real manager
(`webk/src/lib/appManagers/appManagersManager.ts:98-117`); `accountNumber === undefined` fans out
to all accounts with `Promise.all` (:100-110). `'singleManager'` (push manager) is at
`webk/src/lib/mainWorker/index.worker.ts:426-430`.

**Hop B — worker managers → MTProto (the TL call).** Inside the worker, managers call
`this.apiManager.invokeApi('messages.sendMessage', params, options)`. The abstract signature is
`webk/src/lib/appManagers/apiManagerMethods.ts:93`; the implementation is
`ApiManager.invokeApi<T extends keyof MethodDeclMap>(method: T, params = {}, options = {}): CancellablePromise<MethodDeclMap[T]['res']>`
(`webk/src/lib/appManagers/apiManager.ts:1000`). It resolves a networker for
`options.dcId || baseDcId` (:1229-1234), then `performRequest` calls
`cachedNetworker.wrapApiCall(method, params, options)` (:1083). Dedup/cache wrappers above it:
`invokeApiAfter` (temp-id ordering, `webk/src/lib/appManagers/apiManagerMethods.ts:95-104`),
`invokeApiSingle` (in-flight dedup by `method + JSON.stringify(params)`, :175-185),
`invokeApiSingleProcess` (:187-246, newer request supersedes older, `processResult/processError`),
`invokeApiHashable` (:106-173, `hash`/`NotModified` handling), `invokeApiCacheable` (:248-316,
`syncIfHasResult`).

**Return / error shape.** Success: the deserialized TL result object (`_` discriminator,
`pFlags` boolean flags, longs as strings via polyfills). Failure: an `ApiError`
`{type: ErrorType, code?: number, message?: string, handled?: boolean, originalError?: any}`
(`webk/src/global.d.ts:351-358`), constructed from RPC errors at
`webk/src/lib/mtproto/networker.ts:1941-1952` (`type` = first token of `error_message`,
`code` = `error_code`, ≤0 → 500; `makeError` at `webk/src/helpers/makeError.ts:15-35`).
`invokeApi`'s wrapper reacts to specific codes/types and the connector inherits this for free:
401 `SESSION_REVOKED`/`AUTH_KEY_DUPLICATED` → logout (`apiManager.ts:1040-1043`); 401 on another DC
→ `auth.exportAuthorization`/`auth.importAuthorization` round-trip (:1106-1120); 303
`*_MIGRATE_<dc>` → re-DC (:1121-1137); 420 `FLOOD_WAIT_<n>` → `pause(n)` + retry, capped by
`options.floodMaxTimeout ?? 60` (:1149-1181); 500 → backoff retry (:1192-1205);
`FILE_REFERENCE_*` → `options.renewFileReference()` then retry (:1212-1219);
`CONNECTION_NOT_INITED` → reset + retry (:1146-1148). **Consequence for Rust: reject with exactly
`{code, type, message}`**, and never emit 303/other-DC-401 unless prepared for the retry branches.

**Message kinds between proxy and worker.** Transport-level task types
(`webk/src/lib/superMessagePort.ts:17-72`): `invoke`, `result`, `ack`, `ping`, `pong`, `batch`,
`close`, `lock`. Application-level invoke kinds are typed in
`webk/src/lib/mainWorker/mainMessagePort.ts:43-114`:

- Tab → worker (:44-88): `environment`, `crypto`, `state`, `manager`, `singleManager`,
  `toggleStorages`, `mirrorAll`, `serviceWorkerOnline`, `serviceWorkerPort`, `threadedPort`,
  `updateObjectURLPins`, `createSharedObjectURL`, `setSharedObjectURL`, `releaseSharedObjectURL`,
  `tabState`, `createProxyWorkerURLs`, `setInterval`, `clearInterval`, `terminate`,
  `toggleUsingPasscode`, `changePasscode`, `saveEncryptionKey`, `isLocked`, `toggleLockOthers`,
  `localStorageEncryptedProxy`, `toggleCacheStorage`, `resetEncryptableCacheStorages`,
  `forceLogout`, `toggleUninteruptableActivity`, `disableCacheStoragesByNames`,
  `enableCacheStoragesByNames`, `resetOpenCacheStoragesByNames`, `getLogs`, `setLogBufferEnabled`,
  `clearLogs`, `getMemoryStats`, plus `event` (redirect to other tabs, :26-28).
- Worker → tab (:90-114): `convertWebp`, `convertOpus`, `localStorageProxy`, `passcodeKeyHandoff`,
  `mirror`, `notificationBuild`, `receivedServiceMessagePort`, `sharedObjectURLUpdated`, `log`,
  `tabsUpdated`, `callNotification`, `intervalCallback`, `growThreadedWorkers`, `toggleLock`,
  `workerClosing`, `saveEncryptionKey`, `toggleCacheStorage`, `resetEncryptableCacheStorages`,
  `passcodeChangedElsewhere`, plus `event`.

Tab-side handlers for the worker→tab kinds are registered at
`webk/src/lib/apiManagerProxy.ts:495-625` (e.g. `event` → `rootScope.dispatchEventSingle` :504-513,
`mirror` → `onMirrorTask` :523, `convertWebp/convertOpus` :496-502).

**How calls reach the worker:** `ApiManagerProxy.registerWorker()`
(`webk/src/lib/apiManagerProxy.ts:1163-1201`) constructs `new SharedWorker(workerUrl, {type:'module'})`
(:1187-1190) if `IS_SHARED_WORKER_SUPPORTED`, else `new Worker(...)` (:1193-1196), after
`makeWorkerURL(MainWorkerURL)` (:1183; `MainWorkerURL` imported at :34 via `?worker&url`).
`onWorkerFirstMessage` (:1218-1227) → `attachWorkerToPort` (:1203-1216:
`port = worker.port || worker`, `messagePort.attachPort(port)`) →
`SuperMessagePort.attachPort` = listen+send (`webk/src/lib/superMessagePort.ts:256-259`);
`attachSendPort` also `port.start?.()` (:269) and takes a `navigator.locks` lock (:277-288).
The ServiceWorker-as-MTProto variant (`VITE_MTPROTO_SW`, empty in the shipped `.env`) registers
`sw.ts` instead (`webk/src/lib/apiManagerProxy.ts:886-891`, `webk/sw.ts:1-3`) and early-returns
from `registerWorker` (:1164-1166) — not our path. `Modes.noWorker` (`?noWorker=1`, `webk/src/config/modes.ts:147`)
loops a `MessageChannel` in-realm (:1168-1178).

## 3. Worker creation seam

`networkerFactory.ts` does **not** create the worker; it creates `MTPNetworker`s *inside* it.
`NetworkerFactory.getNetworker(options)` (`webk/src/lib/appManagers/networkerFactory.ts:67-87`)
fills common options (`getCommonOptions` :50-65: `App.id`, device model, `App.version`,
`systemLangCode`, `langPack`), wires `updatesProcessor: (obj) => this.updatesProcessor?.(obj)`
(:75), `onConnectionStatus` → `connection_status_change` (:76-78), and `onServerSalt` →
`AccountController.update(dc<N>_server_salt)` (:79-83). `getHelperNetworker` (:94-104) makes
one-off networkers (temp-key binding, perm-key checks). `startAll` emits a synthetic
`{_: 'new_session_created'}` through the updates processor (:111).

`setWorkerProxy.ts` only rewrites worker URLs: `makeWorkerURL` copies `location.search` flags +
kept experimental flags into the worker URL (`webk/src/helpers/setWorkerProxy.ts:5-27`), and the
default export proxies `window.Worker`/`window.SharedWorker` constructors (:29-44), installed by
side effect at :46 and imported at `webk/src/index.ts:18,444`. `usableWorkerURL.ts` is only a
blob-URL probe for threaded-pool members (3 s fetch probe, `webk/src/helpers/usableWorkerURL.ts:4,35-46`),
used at `webk/src/lib/apiManagerProxy.ts:1111-1115`.

Actual instantiation of the MTProto worker is solely `registerWorker`
(`webk/src/lib/apiManagerProxy.ts:1163-1201`, quoted in §2). Threaded pools (crypto/lottie) use a
separate path, `registerThreadedWorker` (:1034-1139): capture the URL via a stub constructor
(:1055-1073), fetch+rewrite the script as a blob (:1043-1053), ask the main worker for proxy URLs
(`invoke('createProxyWorkerURLs', …)` :1109), probe them (:1111-1115), and grow lazily (:1121-1134).

**Interface a replacement must implement.** Two levels:

1. *Port level* (what `ApiManagerProxy` touches): `addEventListener('message', …)`,
   `postMessage(task, transfer?)`, optional `start()`, `close()`, `removeEventListener?.()` —
   used at `webk/src/lib/superMessagePort.ts:261-264,269,322-351,372`. A real `MessagePort` from a
   `MessageChannel` pair satisfies this trivially.
2. *Protocol level* (what the tab sends and expects answered): the invoke kinds in §2, above all
   `state` (boot, §1), `manager`/`singleManager` (every UI call), `environment`, `mirrorAll`,
   `event`, `threadedPort`+`createProxyWorkerURLs` (crypto pool — or skip via `Modes.noWorker`,
   `webk/src/lib/appManagers/appManagersManager.ts:201-206`), `localStorageEncryptedProxy`,
   `toggleStorages`, passcode kinds, `setInterval/clearInterval` (tab timers run in worker,
   `webk/src/lib/mainWorker/index.worker.ts:273-279`), `createSharedObjectURL` family (:257-271).

**Smallest change point.** Because of level 2, a from-scratch shim must reimplement the worker's
whole listener surface (`webk/src/lib/mainWorker/index.worker.ts:70-458`) *and* the managers
behind `manager`. The smallest correct change is therefore **not** to replace the worker, but:

- `webk/src/lib/apiManagerProxy.ts:1163` `registerWorker()` — add a Tauri branch mirroring the
  `Modes.noWorker` branch (:1168-1178): `MessageChannel` loopback +
  `import('./mainWorker/index.worker').then(m => m.connectInProcessTab(port2))`. All worker
  listeners and managers then exist unchanged, in the window realm where Tauri `invoke` works.
  (Fallback if in-process proves too slow: dedicated `Worker` + a main-thread relay port that
  forwards `tl_invoke` requests to Tauri and posts results back — strictly more code.)
- `webk/src/lib/appManagers/apiManager.ts:645` `getNetworker()` (or the call site block
  :1229-1244 in `invokeApi`) — in connector mode return a singleton fake networker and skip
  auth-key loading / `authorizer.auth` (:738) / temp keys (:764) / `chooseServer` (:712).
  The fake must expose the surface `ApiManager` actually uses: `wrapApiCall(method, params, options)`
  (:1083), `attachPromise(deferred, options)` (:1239), `isStopped()` (:1022),
  `getMemoryStats()` (:256), `destroy()`/`changeTransport()` (:967-974, :316-320),
  `onDrain`/`setDrainTimeout()` (:976-994), `isFileNetworker`, `connectionInited`,
  `transport` (premium toggle path :202-225). `getBaseDcId()` (:323-341) should return a fixed DC
  (`App.baseDcId`, = 2 per `webk/src/lib/accounts/authKeyFingerprint.ts:4`) and `logOut` (:423-460,
  which loops DCs 1-5 calling `auth.logOut` per DC that has a stored auth key) collapses to one call.

## 4. What the current worker does (replace vs keep)

Worker entry: `port = new MTProtoMessagePort<false>(false)`
(`webk/src/lib/mainWorker/index.worker.ts:47`); listener table :70-458 (incl. `crypto` →
`cryptoWorker.invokeCrypto` :82-84, `state` :164, `manager` is registered by
`appManagersManager.start()` not here); bootstraps managers + tabs at :462-464; attaches to
SharedWorker `connect` events via `listenMessagePort` (:631-633 →
`webk/src/helpers/listenMessagePort.ts:17-23`).

**MTProto layer (`webk/src/lib/mtproto/`, ~5,958 lines):** `networker.ts` (2,274 lines; class
:155, `wrapApiCall` :426-476 wraps first call in `invokeWithLayer`+`initConnection` :430-453,
gzip :458-464), `authorizer.ts` (697, DH auth-key creation, called from `apiManager.ts:738`),
`dcConfigurator.ts` (196, DC server/transport choice), `transports/` (websocket/http/
tcpObfuscated/abridged/intermediate/padded + auto-probe `controller.ts` 122),
`tempAuthKeys.ts` (232, PFS temp keys; `auth.bindTempAuthKey` at `networker.ts:485-528`),
`timeManager.ts` (112, server-time offset), `tl_utils.ts` (864, serialization),
`schema.ts:22` (generated MTProto+API schema blob), `rsaKeysManager.ts` (139).
**All of this is replaced by Rust/TDLib.**

**Persistence (worker-side, IndexedDB):** generic IDB layer
`webk/src/lib/files/idb.ts:71` (`indexedDB.open` :142, `deleteDatabaseByName` :363-371);
databases defined at `webk/src/config/databases/state.ts:55-94` (`tweb-account-<N>` v10: session,
stickerSets, users, chats, dialogs, messages, webapp, widgets, each with `*_encrypted` variants)
and `:41-53` (`tweb-common`). Account slots/session keys (incl. `dc<N>_auth_key`,
`dc<N>_server_salt` field names derived at `webk/src/lib/appManagers/apiManager.ts:62-75`,
`temp_auth_keys` :953-955) live in `sessionStorage`/`AccountController`. Storages are loaded
worker-side before managers are created (`webk/src/lib/appManagers/appManagersManager.ts:198-200`).
Worker→tab replication is via `mirror` tasks (`webk/src/lib/mainWorker/index.worker.ts:610-618`
`mirrorAccountTo`; tab handlers `webk/src/lib/apiManagerProxy.ts:296-456`). **Keep all of this** —
it is manager-side caching, independent of transport. Only the auth-key/salt contents become
 vestigial (TDLib owns its own session DB per `plan/telegram-engine.md:24-26`).

**Keep untouched:** all 51 `app*Manager`/`api*Manager` files except the transport bits of
`ApiManager`; storages (`webk/src/lib/storages/dialogs.ts`, `peers.ts`, …); mirrors; the crypto
threaded worker (`webk/src/lib/apiManagerProxy.ts:1141-1161`, pool in
`webk/src/lib/appManagers/appManagersManager.ts:54-74`) — still needed for SRP in the untouched
`PasswordManager` path, gzip (`webk/src/lib/appManagers/apiFileManager.ts:556`), AES, etc.;
lottie workers (`webk/src/lib/lottie/lottie.worker.ts` via `registerThreadedWorker`); webp worker
(`webk/src/lib/webp/webpWorkerController.ts:18`,tab-side `convertWebp` handler
`webk/src/lib/apiManagerProxy.ts:496-498`); opus decode (:500-502); object-URL registry
(`webk/src/lib/mainWorker/index.worker.ts:49-56,253-271`); widget sandbox; notification building.

**ServiceWorker** (`webk/sw.ts:2` → `webk/src/lib/serviceWorker/index.service.ts`, registered at
`webk/src/lib/apiManagerProxy.ts:881-936`): media streaming + push. In Tauri: disable it
(`Modes.noServiceWorker`, `webk/src/config/modes.ts:128`; unregistration logic
`webk/src/lib/apiManagerProxy.ts:944-959`) and let downloads return bytes through `upload.getFile`
(see §7) or Rust-written files surfaced as shared object URLs (§10).

## 5. Updates path

Real-server flow: transport message → `updatesProcessor` (`webk/src/lib/mtproto/networker.ts:2270`
default case; `new_session_created` only from the base DC, :2121-2127) →
`NetworkerFactory.updatesProcessor` (`webk/src/lib/appManagers/networkerFactory.ts:45-47,75`) →
`ApiUpdatesManager.processUpdateMessage`, registered in `attach()` at
`webk/src/lib/appManagers/apiUpdatesManager.ts:1206` (after loading pts/seq/date from state and
`updates.getState` fallback :1153-1172).

`processUpdateMessage` (`webk/src/lib/appManagers/apiUpdatesManager.ts:263-335`) accepts:
`updatesTooLong`/`new_session_created` → `forceGetDifference()` (:281-284); `updateShort` →
`processUpdate` (:286-288); `updateShortMessage`/`updateShortChatMessage` → synthesized
`updateNewMessage` (:290-320); `updates`/`updatesCombined` → `saveApiUsers`+`saveApiChats`, then
each update (:322-330). `processUpdate` (:782-975) enforces pts/seq contiguity: gaps are parked
and healed via `getDifference`/`getChannelDifference` after `SYNC_DELAY=6` ms (:882-910, :929-955);
during sync, updates are held back except `updateMessageID` (:823-833); new/edit message updates
whose author/peer/via-bot isn't cached trigger a forced difference instead of applying
(:846-877) — **so synthesized updates must carry their `users`/`chats` arrays or pre-save peers**.
Applied updates go through `saveUpdate` → `this.dispatchEvent(update._, update)`
(`webk/src/lib/appManagers/apiUpdatesManager.ts:977-995`), i.e. the manager's own EventListenerBase.
Managers subscribe via `addMultipleEventsListeners` (e.g.
`webk/src/lib/appManagers/appMessagesManager.ts:923-982`). Managers also feed `Updates` *results*
of invokeApi calls straight into `processUpdateMessage` (send/edit/delete/reaction/poll paths,
e.g. `webk/src/lib/appManagers/appMessagesManager.ts:3538,4015,6729`,
`webk/src/lib/appManagers/appReactionsManager.ts:578`); locally-originated optimistic updates use
`processLocalUpdate` (`updateShort` wrapper, `webk/src/lib/appManagers/apiUpdatesManager.ts:253-261`).

Initial-sync contract the connector must satisfy: `attach()` needs `updates.getState`
(:1162-1167) to set seq/pts/date, `getDifference` (:416-517) must terminate with
`differenceEmpty` (calls `reconcileStreamedMessageDraftState`, :434-439) or a valid
`difference/differenceSlice` (recursion :497-499; `new_messages` → `updateNewMessage` :472-479),
and only then `state_synchronized` fires (:636-646) and `whenInitialSynced()` resolves (:774-776).
Channel differences mirror this at :543-618.

**Core-chat update types the UI consumes** (listener registration sites):

| Update `_.` | Consumer |
|---|---|
| `updateMessageID` | `appMessagesManager.ts:924` |
| `updateNewMessage`, `updateNewChannelMessage`, `updateNewDiscussionMessage` | `appMessagesManager.ts:926-928` |
| `updateEditMessage`, `updateEditChannelMessage` | `appMessagesManager.ts:932-933` |
| `updateMessageReactions` | `appMessagesManager.ts:935` |
| `updateReadHistoryInbox/Outbox`, `updateReadChannelInbox/Outbox`, `updateReadChannelDiscussionInbox/Outbox`, `updateReadMonoForumInbox/Outbox` | `appMessagesManager.ts:937-944` |
| `updateReadMessagesContents`, `updateChannelReadMessagesContents` | `appMessagesManager.ts:946-947` |
| `updateDialogUnreadMark` | `appMessagesManager.ts:930` |
| `updateDeleteMessages`, `updateDeleteChannelMessages` | `appMessagesManager.ts:951-952` |
| `updatePinnedMessages`, `updatePinnedChannelMessages` | `appMessagesManager.ts:966-967` |
| `updateChannelMessageViews` | `appMessagesManager.ts:962` |
| `updateChannel`, `updateChannelReload` | `appMessagesManager.ts:958,960` |
| `updateNotifySettings` | `appMessagesManager.ts:969` |
| `updateServiceNotification` | `appMessagesManager.ts:964` |
| `updateDraftMessage` | `appDraftsManager.ts:92` |
| `updateUserStatus`, `updateUserName`, `updateUserPhone`, `updateUserEmojiStatus` | `appUsersManager.ts:140,165,187,167` |
| `updateUserTyping`, `updateChatUserTyping`, `updateChannelUserTyping` | `appProfileManager.ts:93-95` |
| `updateChatParticipants` + participant add/delete/admin/rank | `appProfileManager.ts:83-91` |
| `updateChannelParticipant` | `appChatsManager.ts:110` |
| `updateConfig` | `apiManager.ts:190`, `appPromoManager.ts:54` |
| `updatePhoneCall`, `updateGroupCall*` | `appCallsManager.ts:33`, `appGroupCallsManager.ts:203,207` (stub for MVP) |
| `updateMessagePoll`, stories/stickers/wallet/business families | `appPollsManager.ts:85`, `appStoriesManager.ts:151-157`, `appStickersManager.ts:121-143`, `appWalletManager.ts:193-197`, `appBusinessManager.ts:192` (omit/stub for MVP) |

Connector obligation: emit `{_: 'updates', updates: [...], users: [...], chats: [...], date, seq}`
(or per-update `updateShort`) with monotonic pts/pts_count (or none — pts-less updates apply
directly at `apiUpdatesManager.ts:968`, but then `getDifference` healing is meaningless), and
implement the pts/seq counters in `updates.getState/getDifference` (§7 rows 3-5) so gaps self-heal.
Do **not** double-deliver own mutations: invokeApi results already carry `Updates` that managers
process (§5 above); Rust should push only *other* devices'/peers' changes via the update channel.

## 6. Auth flow

Web K's persisted auth states are a discriminated union
(`webk/src/types.d.ts:136-192`): `authStateSignIn`, `authStateSignQr`, `authStateAuthCode`
(+`sentCode`), `authStateEmailSetup(Code)`, `authStatePassword`, `authStateSignUp` (+`authCode`),
`authStateSignedIn`, `authStateSignImport`; mapped to cards at
`webk/src/pages/mountAuthFlow.tsx:106-142`.

| Web K step | TL call site | Notes |
|---|---|---|
| Phone submit | `auth.sendCode` — `webk/src/lib/appManagers/appAccountManager.ts:464-474` `{phone_number, api_id: App.id, api_hash: App.hash, settings:{_:'codeSettings'}}` | returns `auth.sentCode{phone_code_hash, type(timeout…)}` → `authStateAuthCode` |
| Resend / cancel / email-reset | `auth.resendCode` :476-481; `auth.cancelCode` :495-500 (fire-and-forget); `auth.resetLoginEmail` :483-488 | |
| Code submit | `auth.signIn` :502-504 `{phone_number, phone_code_hash, code}` (layer `AuthSignIn`) | success `auth.authorization{user}` → `setUser` (`apiManagerMethods.ts:82-91`) → `setUserAuth` writes slot `dcId/userId` (`apiManager.ts:343-364`); 401 `SESSION_PASSWORD_NEEDED` → password card (special-cased `apiManager.ts:1099`); `PHONE_NUMBER_UNOCCUPIED` → sign-up card |
| Sign-up | `auth.signUp` :506-508 | |
| 2FA fetch | `account.getPassword` — `webk/src/lib/appManagers/passwordManager.ts:13-15` | returns `AccountPassword{new_algo, salt1…}` |
| 2FA submit | `auth.checkPassword` — `passwordManager.ts:70-87`: JS computes SRP via `cryptoWorker.invokeCrypto('computeSRP', password, state, false)` (:71) then sends `inputCheckPasswordSRP` (:77-79) | **cannot round-trip through a TL-shaped bridge** (§9.2); connector must special-case (mock: accept any proof; TDLib: intercept `PasswordManager.check` at :74, one extra small edit) |
| Password settings/recovery | `account.updatePasswordSettings` `passwordManager.ts:65`, `auth.requestPasswordRecovery` :94, `auth.recoverPassword` :98, `account.getTmpPassword` :124 | post-MVP stubs (updateSettings also SRP-bound :38-64) |
| QR login | `auth.exportLoginToken` `appAccountManager.ts:510-516`, `auth.importLoginToken` :519-521 | token is bytes — JSON-IPC encoding needed (§10); default desktop card is QR (§1) |
| Passkey login/register | `auth.initPasskeyLogin` :402-407, `auth.finishPasskeyLogin` :409-424, `account.initPasskeyRegistration/registerPasskey/getPasskeys/deletePasskey` :386-400 | stub (§9) |
| Web-token import | `auth.importWebTokenAuthorization` :431-445, `auth.cancelWebTokenAuthorization` :453-459 | stub |
| Logout | `auth.logOut` — `apiManager.ts:457` (per-DC loop :447-460) | collapse to single call in connector mode |

**Mapping to TDLib auth states** (`plan/telegram-engine.md:28-39`): `waitTdlibParameters` →
no Web K card exists (credentials are build-time env, §1 — connector must supply `api_id/api_hash`
to Rust out-of-band, cf. `CONTRACT.md:8-11` keychain `credentials_set`); `waitEncryptionKey` →
invisible (Rust holds key); `waitPhoneNumber` → `authStateSignIn`/`signIn` card;
`waitCode` → `authStateAuthCode` (synthesize `auth.sentCode` incl. `phone_code_hash` + timeout from
TDLib resend info); `waitPassword` → `authStatePassword` (+ synthetic `account.getPassword`);
`waitOtherDeviceConfirmation` → `authStateSignQr` (requires QR token synthesis from TDLib login URL,
post-MVP); `ready` → `authStateSignedIn` (+ `setUserAuth` side effects, §10 boot seeding);
`loggingOut/closed` → logout wipe. MockEngine transitions mirror the happy path:
`wait_credentials → wait_phone → wait_code --code=="12345"→ wait_password → ready`
(`CONTRACT.md:12`; trait `webk`-side equivalents `src-tauri/src/engine.rs:26-28`).

## 7. MVP method subset (~45)

Selection rule: methods on the boot → login → dialog list → open chat → send/read → media →
reactions → basic search path, counted from the §2 recount (first-arg + object forms, non-test).
"Mock-backed" means `CONTRACT.md`'s MockEngine already holds equivalent data/logic
(`src-tauri/src/engine.rs:25-59`: `dialogs_load`, `chat_history_load`, `message_send/edit/delete/
forward/toggle_reaction`, `media_download`, `search_messages`, auth flow) — the remaining work is
TL-object synthesis in Rust, not new data. "New" = no MockEngine equivalent; needs new Rust/TDLib
translation even for the mock.

| # | TL method | Web K call site | Rust/TDLib equivalent | Mock-backed? |
|---|---|---|---|---|
| 1 | `help.getConfig` | `apiManagerMethods.ts:344` | synthesize minimal `config` (fields read at `appMessagesManager.ts:6548` `forwarded_count_max`, upload part limits in `apiFileManager.ts`) | No — handcrafted JSON; must include every field dereferenced unguarded |
| 2 | `help.getAppConfig` | `apiManagerMethods.ts:377` | synthesize minimal `help.appConfig{hash:0, config:{}}` (missing keys fall back via `getLimit` `apiManagerMethods.ts:405-435`) | No |
| 3 | `updates.getState` | `apiUpdatesManager.ts:1162` | Rust pts/seq/date counters | Partial (counters are new; trivial) |
| 4 | `updates.getDifference` | `apiUpdatesManager.ts:416` | replay queued TL updates since pts | Partial (MockEngine events → queue) |
| 5 | `updates.getChannelDifference` | `apiUpdatesManager.ts:543` | return `channelDifferenceEmpty` (push covers channels) | No (stub) |
| 6 | `auth.sendCode` | `appAccountManager.ts:465` | TDLib `setAuthenticationPhoneNumber` → `auth.sentCode` synth | Yes (`auth_submit phone`, code 12345) |
| 7 | `auth.resendCode` | `appAccountManager.ts:477` | TDLib resend → `auth.sentCode` | Yes (stub ok) |
| 8 | `auth.signIn` | `appAccountManager.ts:503` | TDLib `checkAuthenticationCode` → `auth.authorization{user:self}` | Yes |
| 9 | `auth.signUp` | `appAccountManager.ts:507` | TDLib `checkAuthenticationCode` on unregistered → register flow | Partial |
| 10 | `account.getPassword` | `passwordManager.ts:14` | synthetic `accountPassword` (algo fields must satisfy JS SRP if path kept, §9.2) | No |
| 11 | `auth.checkPassword` | `passwordManager.ts:77` | mock: accept → `auth.authorization`; real: intercept `PasswordManager.check:74` → TDLib `checkAuthenticationPassword(plaintext)` | Yes (mock semantics) |
| 12 | `auth.logOut` | `apiManager.ts:457` | TDLib `logOut` / Mock `accounts_logout` | Yes |
| 13 | `users.getUsers` | `appUsersManager.ts:1158` | TDLib `getUser` per id; `inputUserSelf` → self | Partial (self + dialog peers from mock dialogs) |
| 14 | `users.getFullUser` | `appProfileManager.ts:326` | TDLib `getUserFullInfo` → `users.userFull` synth | No |
| 15 | `messages.getFullChat` | `appProfileManager.ts:741` | TDLib `getChat`+`getBasicGroupFullInfo` → `chatFull` synth | No |
| 16 | `channels.getFullChannel` | `appProfileManager.ts:704` | TDLib `getSupergroupFullInfo` → `channelFull` synth | No |
| 17 | `messages.getDialogs` | `appMessagesManager.ts:6496` | TDLib `getChats` (cursor mapping offset_date/id/peer → chatId) | Yes (`dialogs_load` incl. pinned/archive/unread folders) |
| 18 | `messages.getSavedDialogs` | `appMessagesManager.ts:6480` | TDLib chatListFilterIncludeEmpty? → Saved-peer dialog synth | Partial |
| 19 | `messages.getHistory` | `appMessagesManager.ts:15178` (invoke :15189) | TDLib `getChatHistory` (reverse order, from_message_id) | Yes (`chat_history_load`, incl. generated 10k-msg chat) |
| 20 | `messages.getSavedHistory` | `appMessagesManager.ts:15163,15171` | same as 19 with Saved peer | Partial |
| 21 | `messages.getMessages` | `appMessagesManager.ts:15368` | TDLib `getMessage` × N | Partial |
| 22 | `channels.getMessages` | `appMessagesManager.ts:15363` | TDLib `getMessage` × N | Partial |
| 23 | `messages.sendMessage` | `appMessagesManager.ts:3485` | TDLib `sendMessage` → return synthesized `Updates` (manager processes at :3538) | Yes (`message_send`) |
| 24 | `messages.sendMedia` | `appMessagesManager.ts:3996` (+ ternary :3485) | TDLib `sendMessage` with media content | Partial (mock send is text-only; media = label placeholder) |
| 25 | `messages.uploadMedia` | `appMessagesManager.ts:3053` | after rows 26: TDLib `sendPhoto` can't pre-upload; synth `messageMediaPhoto{document}` from local file id | No |
| 26 | `upload.saveFilePart` / `upload.saveBigFilePart` | `apiFileManager.ts:1233,1260` | Rust accumulates parts to temp file → TDLib file id; params carry `bytes: Uint8Array` (encode §10) | No |
| 27 | `upload.getFile` | `apiFileManager.ts:500-508` | TDLib `downloadFile` → read slice `[offset, offset+limit)` from local path | Partial (mock: generated placeholder bytes; no binary in CONTRACT mock) |
| 28 | `messages.editMessage` | `appMessagesManager.ts:2666` | TDLib `editMessageText` → `Updates` | Yes (`message_edit`) |
| 29 | `messages.deleteMessages` | `appMessagesManager.ts:10229` | TDLib `deleteMessages` → `affectedMessages{pts,pts_count}` | Yes (`message_delete`) |
| 30 | `channels.deleteMessages` | `appMessagesManager.ts:10224` | same via channel chat_id | Yes |
| 31 | `messages.forwardMessages` | `appMessagesManager.ts:6706` | TDLib `forwardMessages` → `Updates` | Yes (`message_forward`) |
| 32 | `messages.readHistory` | `appMessagesManager.ts:10433` | TDLib `viewMessages` (+`readAllChatMentions` n/a) → `affectedMessages` | Partial (mock has `lastRead`, no read-marking op — add trivial) |
| 33 | `channels.readHistory` | `appMessagesManager.ts:10418` | TDLib `viewMessages` | Partial |
| 34 | `messages.readMessageContents` / `channels.readMessageContents` | `appMessagesManager.ts:10803` / `:10791` | TDLib `viewMessages` contents flag → bool/affected | No (stub returning affected) |
| 35 | `messages.receivedMessages` | `appMessagesManager.ts:13740` | delivery receipts for own messages — TDLib has no direct equivalent; synth from `updateMessageSendSucceeded`/read-outbox state | No |
| 36 | `messages.sendReaction` | `appReactionsManager.ts:1144` | TDLib `addMessageReaction` (emoji reactions only; custom-emoji doc = new) → `Updates` | Yes (`message_toggle_reaction`) |
| 37 | `messages.getAvailableReactions` | `appReactionsManager.ts:217` | synthesize small default catalog (emoji + empty premium/custom sets) | No (handcrafted) |
| 38 | `messages.getMessagesReactions` | `appReactionsManager.ts:544` | return `Updates{updates:[updateMessageReactions…]}` from current message state | Partial |
| 39 | `messages.setTyping` | `appMessagesManager.ts:15677` | TDLib `sendChatAction` (or accept-and-ignore) → `true` | No (trivial stub ok) |
| 40 | `messages.toggleDialogPin` | `appMessagesManager.ts:9212` | TDLib `toggleChatIsPinned` → `true` (+ `updateDialogPinned` push) | Partial (`pinned` flag exists in mock dialogs) |
| 41 | `messages.updatePinnedMessage` | `appMessagesManager.ts:7943` | TDLib `pinChatMessage` → `Updates` | No |
| 42 | `contacts.search` | `appUsersManager.ts:1601` | TDLib `searchContacts` → `contacts.found` synth | Partial (mock dialog titles) |
| 43 | `contacts.resolveUsername` | `appUsersManager.ts:464` | TDLib `searchPublicChat(username)` | No |
| 44 | `messages.search` | `appMessagesManager.ts:15128` | TDLib `searchChatMessages` | Yes (`search_messages`, substring over generated msgs) |
| 45 | `messages.searchGlobal` | `appMessagesManager.ts:15146` | TDLib `searchMessages` | Yes (same engine op, cross-chat) |
| — | `account.getNotifySettings` | `appNotificationsManager.ts:140` | return default `peerNotifySettings` synth | No (stub; also stub `account.getPrivacy` `appPrivacyManager.ts:118`, `account.getGlobalPrivacySettings` :149, `langpack.getLangPack` `appLangPackManager.ts:18`, `messages.getWebPagePreview` `appWebPagesManager.ts:238`, sticker sets `appStickersManager.ts:993` with empties/defaults — called on hot paths, must not error) |

## 8. Build

- Package manager: pnpm pinned — `"packageManager": "pnpm@11.16.0"` (`webk/package.json:138`),
  `"preinstall": "npx only-allow pnpm"` (:7), `pnpm-lock.yaml` present (lockfileVersion '9.0').
- Node: `"engines": {"node": "^22.18.0 || >=24.11.0"}` (`webk/package.json:55-57`).
- Vite `^8.3.4` (`webk/package.json:132`, Rolldown-based; config is `webk/vite.config.ts`).
  Plugins at `vite.config.ts:261-285` (solid, handlebars, widget-sandbox, hot-reload,
  settings-search, dev-checks, compile-hints); build block `vite.config.ts:356-381`:
  `target:'es2020'`, `sourcemap:true`, `assetsDir:''`, `copyPublicDir:false`, `emptyOutDir:true`,
  **no `outDir` override → default `dist/`** (also `webk/build.js:12` `distPath`). Worker format
  `es` with widget-sandbox plugins (`vite.config.ts:382-387`). Aliases `vite.config.ts:169-188`;
  vendored Solid is aliased to `src/vendor/solid` (:404-415).
- Scripts (`webk/package.json:8-11`): `pnpm start` = `vite` (dev server port 8080,
  `vite.config.ts:104-106`; HTTP/2 auto-enabled only if mkcert certs exist, :99-102);
  `pnpm build` = `pnpm test --run && pnpm run typecheck && pnpm run generate-changelog && vite build && pnpm run check-bundle`
  — **the full vitest suite is part of the production build** (heavy; for connector iteration use
  bare `vite build`). `build.js` (release flow) additionally copies `dist/` into `public/` (:126).
- Heavy/codegen steps wired into dev+build: lang watcher + SCSS-types watcher on dev start
  (`webk/vite.config.ts:49-67`, skipped under `TWEB_E2E`); `settingsSearchPlugin` regenerates
  `src/lib/settingsSearch/generated.ts`; `typecheck` = `node scss-types.js && tsc --noEmit`;
  `generate-changelog` from `CHANGELOG.md` (`webk/src/scripts/generate_changelog.js`, script key
  in `webk/package.json`). `src/layer.d.ts` and `src/lib/mtproto/schema.ts` are checked in —
  no MTProto codegen needed to build.
- Env needed to build/boot: the 16 `VITE_*` vars in `webk/.env` (§1). For Tauri mock boot:
  keep `VITE_API_ID`/`VITE_API_HASH` in any valid format (mock ignores values; real TDLib phase
  supplies real ones via Rust keychain per `CONTRACT.md:8-11`, not via Vite env), leave
  `VITE_MTPROTO_SW` empty, `VITE_TEST_DC` unset. Optional connector switches: `VITE_NO_WORKER=1`
  (read at `webk/src/config/modes.ts:147`) if the in-process realm strategy is taken via the
  existing flag instead of a new code branch; `?noServiceWorker=1` / kept flag
  (`webk/src/config/modes.ts:25,128`) to disable the ServiceWorker in the Tauri webview.
- Tauri side (for reference): root `vite.config.ts:11-17` serves the Svelte shell on :1420;
  switching `frontendDist` to `webk/dist` is the deliberate later step noted in
  `docs/DECISION-gpl-webk-fork.md:23-25`.

## 9. Risks / hard couplings

1. **Default desktop auth card is QR, not phone.** `STATE_INIT.authState` is `authStateSignQr` on
   non-mobile (`webk/src/config/state.ts:661-663`); QR needs `auth.exportLoginToken`
   (`appAccountManager.ts:510-516`). Mock MVP must seed `authStateSignIn` (pre-boot IDB write, §10)
   or accept QR stub failing. Same for any fresh-storage boot (Tauri webview origin persistence
   is the platform's, not guaranteed) — `CHANGED_USER` reset logic
   (`webk/src/lib/appManagers/utils/state/loadState.ts:246-257`) can wipe state when slot userId
   changes, so Rust-session-present but IDB-fresh must re-seed deterministically.
2. **2FA SRP cannot cross a TL-shaped bridge.** `PasswordManager.check` computes SRP in JS
   (`passwordManager.ts:70-72`) and sends only the proof (:77-79); TDLib needs the plaintext.
   Mock: accept any proof. Real: intercept `check` (:74) — an extra manager-level edit beyond
   `invokeApi`. `account.getPassword` synthetics must still parse in the JS SRP code if that path
   runs at all (algo/salt/g/b fields), and `account.updatePasswordSettings` (:65) is SRP both
   ways — stub-error for MVP.
3. **pts/seq difference contract is load-bearing.** Gaps park updates and force difference loops
   (`apiUpdatesManager.ts:882-910`); initial sync gates `state_synchronized` (:636-646) and
   `whenInitialSynced` (:774-776); channel polling runs every 3 s when subscribed (:1036-1051) —
   synthesized channels must answer `getChannelDifference` cheaply (empty) or the poller churns.
   Peer-existence gate (:846-877) drops message updates for uncached peers into a forced
   difference — Rust must include `users`/`chats` in every `Updates` push.
4. **DC/auth-key assumptions.** `invokeApi` retries migrate/export-import on 303/401-other-DC
   (`apiManager.ts:1106-1137`), floods on 420 (:1149-1181), retries 500s (:1192-1205) — Rust must
   return errors with codes/types that don't accidentally trigger loops, or the shim must pass
   `rawError`/`noRetry` (options type `webk/src/types.d.ts:10-41`; `renewFileReference` at :40 is
   a *function* option created worker-side, e.g. `appMessagesManager.ts:3481`, and must never be
   serialized to Rust). `getConfig` fields are dereferenced unguarded (e.g. `forwarded_count_max`
   at `appMessagesManager.ts:6548`) — synthetic `help.getConfig` must be field-complete where read.
5. **InputPeer/access_hash and long-ID fidelity.** Every params object carries TL `InputPeer`
   (`inputUser{user_id, access_hash}`, `inputChannel{…}`) built by `appPeersManager.getInputPeerById`
   (used e.g. `appMessagesManager.ts:6497-6504,15175`), while TDLib wants bare int64 chat/user ids.
   Rust translator must strip/map these per-method and synthesize dummy `access_hash` on outputs
   (`users.getUsers`, dialog peers, photos). TL longs travel in JS as strings (polyfill), but
   Tauri JSON numbers for int64 >2^53 (some photo/document ids, access hashes) lose precision —
   transport ID-ish fields as strings at the `tl_invoke` boundary (§10).
6. **Media byte pipeline.** Downloads assume `upload.getFile{offset,limit}` parts
   (`apiFileManager.ts:500-508`, `fileDownload:true` DC routing), `FILE_REFERENCE_EXPIRED` renewal
   (`apiFileManager.ts:610`, retry `apiManager.ts:1212-1219`), and CacheStorage/IDB caching
   worker-side. TDLib has no file_reference — shim must mint fake references encoding its file id
   and renew by re-fetching the message. Uploads assume `upload.saveFilePart` parts of exactly
   512 KiB (`apiFileManager.ts:531-551`) then `messages.uploadMedia` (:3053). ServiceWorker
   streaming (`apiManagerProxy.ts:881-936`) has no Tauri equivalent — disable, don't port.
7. **Automatic calls on boot/chat-open must not error.** `help.getAppConfig` is fetched on
   `managers_ready` (`apiManagerMethods.ts:68-71`); `rootScope.getPremium` is awaited at boot
   (`webk/src/index.ts:565-567`); privacy/notify getters are on chat-open paths (`webk/AGENTS.md`
   "never add a blocking MTProto request on the chat-open path" — the batch in
   `ChatInput.finishPeerChange`; cached/stubbed answers are the safe pattern). Stub *defaults*,
   not errors, for: `account.getPrivacy`, `account.getGlobalPrivacySettings`,
   `account.getNotifySettings`, `messages.getWebPagePreview`, sticker sets, `help.getNearestDc`.
8. **Feature families to stub with typed errors** (return `{code:400, type:'METHOD_UNSUPPORTED'}`
   or manager-tolerated empties): calls — 35 `phone.*` calls in
   `webk/src/lib/appManagers/appCallsManager.ts` (:201 `phone.requestCall`, :214 `acceptCall`, …)
   and `appGroupCallsManager.ts`; wallet — 24 `wallet.*` calls in
   `webk/src/lib/appManagers/appWalletManager.ts` (:233 `wallet.getState`, :824 `wallet.sendTransfer`,
   :931 `wallet.exportSecretPhrase` — never fake success here); payments/stars/gifts
   (`appPaymentsManager.ts`, `appGiftsManager.ts`); stories (`appStoriesManager.ts`); business
   (`appBusinessManager.ts`, e.g. `account.updateBusinessWorkHours` :217); bots/webview/mini-apps
   (`appBotsManager.ts`, `appAttachMenuBotsManager.ts`); passkeys (§6); QR (§6, phase 2).
   Updates `updatePhoneCall/updateGroupCall/updateWallet*/updateBusiness*` are simply never sent.
9. **Multi-account slots.** Worker creates managers for slots 1-4 unconditionally
   (`appManagersManager.ts:194` maps `[1,2,3,4]`; state managers :76-81) and the tab sends state
   for all four (`apiManagerProxy.ts:1346`). MockEngine/TDLib MVP is single-account
   (`CONTRACT.md` `accounts_list`, `src-tauri/src/lib.rs:306` one `MockEngine`). Empty slots must
   never reach `updates.getState` retry loops (`apiUpdatesManager.ts:1162-1171` retries forever
   on non-401) — gate `attach()` by signed-in state in connector mode (verify gating at
   implementation time; `attach` itself at :1144-1153 only checks `this.attached`).
10. **Platform assumptions in the webview:** `navigator.locks` lock tasks
    (`superMessagePort.ts:277-288`, with `pagehide` fallback :289-295), BroadcastChannel reload
    broadcasts (`apiManagerProxy.ts:627-635`), `singleInstance` multi-tab (`webk/src/index.ts:522`),
    push (`webPushApiManager`, `webk/src/index.ts:676-681` calls `setAuthorized(false)` +
    `unsubscribe()` when signed out — SW-less webview must tolerate), and SharedWorker absence are
    all survivable in a single-window Tauri app, but passcode/multi-tab code paths
    (`webk/src/lib/mainWorker/index.worker.ts:285-401`) should be left dormant, not deleted.

## 10. Connector protocol proposal

### 10.1 JS shim interface (worker realm, new file in fork, e.g. `webk/src/lib/connector/tauriTransport.ts`)

```ts
// installed once, from ApiManager.after() (webk/src/lib/appManagers/apiManager.ts:180)
interface TauriTransport {
  // fake MTPNetworker surface used by ApiManager (see §3)
  wrapApiCall(method: string, params: any, options: InvokeApiOptions): Promise<any>;
  attachPromise(deferred: any, options: any): void;      // no-op: promise already settles via wrapApiCall
  isStopped(): boolean;                                   // false
  getMemoryStats(): object; destroy(): void; changeTransport(): void;
  isFileNetworker: boolean; connectionInited: boolean;   // true after first successful invoke
  transport: undefined; onDrain: undefined; setDrainTimeout(): void;
}
// update sink: captured by wrapping NetworkerFactory.setUpdatesProcessor
// (webk/src/lib/appManagers/networkerFactory.ts:45-47) so Rust pushes land exactly where
// MTPNetworker default-case messages land (networker.ts:2270).
type TlUpdateSink = (updatesObject: any) => void; // processUpdateMessage-shaped
```

`wrapApiCall` implementation sketch: strip non-serializable `options` (keep only
`dcId, fileDownload, fileUpload, accountNumber, timeout` per `webk/src/types.d.ts:10-41`; drop
`renewFileReference`, `resultType`, `prepareTempMessageId/afterMessageId` *semantics* — ordering
is preserved because the fake resolves strictly sequentially per `invokeApiAfter` temp-id chain,
and Rust executes in arrival order), encode byte fields (see 10.3), then
`await invoke('tl_invoke', {accountSlot, method, params, dcId: options.dcId ?? null})`.
Rejection value is used verbatim as the `ApiError` (§2). `getNetworker` in connector mode returns
the singleton fake (`apiManager.ts:645` early-return), and `getBaseDcId` (:323) returns
`App.baseDcId`.

Realm wiring: in `registerWorker` (`apiManagerProxy.ts:1163`) add, before the SharedWorker
construction (:1186):

```ts
if ((window as any).__TAURI_INTERNALS__ && connectorEnabled) {
  const ch = new MessageChannel();
  this.attachPort(ch.port1);
  this.closeMTProtoWorker = () => ch.port1.close();
  import('./mainWorker/index.worker').then((m) => m.connectInProcessTab(ch.port2));
  return;
}
```

(mirroring :1168-1178; `connectInProcessTab` at `index.worker.ts:638-643`). The worker module
imports the shim; the shim's Tauri `invoke`/`listen` run in the same realm. If in-process hurts
(see §3 fallback), swap this branch for `new Worker(...)` + a main-thread relay implementing the
same two Tauri calls — the shim interface above is unchanged because it only speaks
SuperMessagePort-shaped objects.

Boot seeding (required for silent re-auth, §9.1): a pre-`loadAllStates` hook in
`webk/src/index.ts` (before :513) — if Tauri `auth_state_get()` (existing command,
`src-tauri/src/lib.rs:86-90`) returns `ready`, write slot-1 `userId/dcId` via `AccountController`
and `authState = {_: 'authStateSignedIn'}` via `StateStorage`, so `mountAuthFlow` is skipped and
`bootstrapIm` runs. For mock MVP this can be skipped entirely: the user just logs in through the
normal phone card against MockEngine (code `12345`, `CONTRACT.md:12`).

### 10.2 Tauri commands (Rust additions to `src-tauri/src/lib.rs` invoke handler :313-332)

```rust
#[tauri::command]
fn tl_invoke(state, account_slot: u32, method: String, params: serde_json::Value,
            dc_id: Option<i64>) -> Result<serde_json::Value, ApiErrorJson>
// ApiErrorJson = { code: i64, type: String, message: String }  // == ApiError, global.d.ts:351
#[tauri::command]
fn tl_updates_subscribe(state, account_slot: u32) -> Result<serde_json::Value, ApiErrorJson> // idempotent start
```

Events reuse the existing envelope: `app.emit("engine-event", EngineEvent{seq, account_id, kind, data})`
(`src-tauri/src/lib.rs:27-35`) with new kinds:

- `tl_updates` — `data` = one TL `Updates` JSON object (full `{_, updates, users, chats, date, seq}`
  or `updateShort`) synthesized by Rust; JS shim forwards to the captured `TlUpdateSink`.
- Motivating mutations (`message_send` etc.) return their `Updates` from `tl_invoke` directly
  (managers process results, §5) — Rust must not also push them; only remote changes go on
  `tl_updates`. Existing kinds (`auth_state`, `dialog_upsert`, … in `CONTRACT.md:34-38`) remain
  for the Svelte spike shell.
- `download_progress` already exists in the contract (`CONTRACT.md:38`) for future file UX;
  the WebK path does not consume it (bytes come through `upload.getFile` replies).

Rust side, two engines behind the existing `Engine` trait surface
(`src-tauri/src/engine.rs:25-59`): (a) `MockTlEngine` — wraps `MockEngine` ops and synthesizes TL
objects + a monotonic pts/seq queue backing `updates.getState/getDifference` (§7 rows 3-4);
(b) `TdlibEngine` — same `tl_invoke` match translating to tdlib-rs requests per the §7 table
(e.g. `messages.sendMessage` → `sendMessage{chat_id, reply_to_message_id, input_message_content:
inputMessageText}`; `messages.getDialogs` → `getChats` with a Rust-side cursor map keyed by
`(folder_id, offset_peer)`; `upload.getFile` → `downloadFile` + slice read). TDLib updates
(`updateNewMessage`, `updateMessageContent`, `updateDeleteMessages`, `updateChatReadInbox`,
`updateUserStatus`, `updateChatPosition`, … families listed in `plan/telegram-engine.md:41-45`)
are translated to the §5 TL update types; unknown kinds are logged and skipped (same rule,
`plan/telegram-engine.md:43-45`), and a seq gap forces `getDifference` replay (Rust keeps the
queue; JS gap logic at `apiUpdatesManager.ts:882-910` calls it back).

### 10.3 Wire encoding rules

- **Bytes:** Tauri args are JSON. Params carrying `Uint8Array` in MVP — `upload.saveFilePart.bytes`
  (`apiFileManager.ts:1260`), `auth.importLoginToken.token` (`appAccountManager.ts:520`) — are
  encoded by the shim as `{__b64: string}` (and `upload.getFile.bytes` results decoded back to
  `Uint8Array`). A field-name allowlist in the shim (`bytes`, `token`, `file_reference`) is safer
  than generic deep-walking.
- **Longs/ids:** fields named `*_id`, `access_hash`, `photo_id`, `grouped_id`, `random_id` that
  exceed 2^53 are sent as strings; Rust parses to i64. JS-side TL objects keep WebK's string form.
- **Errors:** Rust raises `ApiErrorJson{code,type,message}`; TDLib `error{code, message}` maps
  `type = message` (already the bare token, e.g. `PHONE_NUMBER_INVALID`), flood → code 420 type
  `FLOOD_WAIT_<secs>` so existing retry (`apiManager.ts:1149-1181`) applies, or Rust waits itself
  per `plan/telegram-engine.md:47-50` — pick one, not both. Unsupported → `{code:400,
  type:'METHOD_UNSUPPORTED'}` (never 401/303/420/500, §9.4).
- **Idempotency:** `messages.sendMessage` carries client `random_id`; Rust deduplicates on
  `(account, peer, random_id)` so JS 500-retry (`apiManager.ts:1192-1205`) can't double-send.

### 10.4 MVP method table

See §7 (45 rows + the stub-defaults row). Build order: rows 1-5 + 6-12 (boot/auth stub) →
13-22 (peers/dialogs/history) → 23-35 (send/read/media) → 36-45 (reactions/pin/search) →
stub-defaults row → §9.7/9.8 error stubs for everything else (one `match` arm in Rust).