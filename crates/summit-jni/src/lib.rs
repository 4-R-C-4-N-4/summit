// The JNI exports that drive this owner are compiled only for Android; host
// builds keep the owner for its lifecycle tests.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use libsummit::node::MobileControl;
use libsummit::{node::MobileApi, Node, NodeOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use summit_core::config::SummitConfig;
use tokio::sync::watch;

#[derive(Clone)]
struct Options {
    interface: String,
    index: u32,
    identity: PathBuf,
    trust: PathBuf,
    cache: PathBuf,
    receive: PathBuf,
}
struct Generation {
    id: i64,
    cancel: watch::Sender<bool>,
    status: Arc<Mutex<String>>,
    /// Populated once the node has started; lets JNI entry points dispatch
    /// through the in-process mobile control channel instead of a port.
    mobile: Arc<Mutex<Option<MobileControl>>>,
    /// The worker's tokio runtime handle, so JNI calls arriving on a Kotlin
    /// thread can drive `MobileControl` futures without their own runtime.
    runtime: Arc<Mutex<Option<tokio::runtime::Handle>>>,
    thread: JoinHandle<()>,
}
#[derive(Default)]
struct Owner {
    next: i64,
    generation: Option<Generation>,
}
static OWNER: OnceLock<Mutex<Owner>> = OnceLock::new();
fn owner() -> &'static Mutex<Owner> {
    OWNER.get_or_init(|| Mutex::new(Owner::default()))
}
fn status(s: &Arc<Mutex<String>>, value: serde_json::Value) {
    *s.lock().unwrap_or_else(|e| e.into_inner()) = value.to_string();
}

impl Owner {
    fn start<F>(&mut self, worker: F) -> Result<i64, &'static str>
    where
        F: FnOnce(
                watch::Receiver<bool>,
                Arc<Mutex<String>>,
                Arc<Mutex<Option<MobileControl>>>,
                Arc<Mutex<Option<tokio::runtime::Handle>>>,
            ) + Send
            + 'static,
    {
        if self.generation.is_some() {
            return Err("generation must be joined first");
        }
        self.next = self.next.checked_add(1).ok_or("generation IDs exhausted")?;
        let id = self.next;
        let (cancel, rx) = watch::channel(false);
        let state = Arc::new(Mutex::new(
            serde_json::json!({"state":"starting"}).to_string(),
        ));
        let state_worker = state.clone();
        let mobile = Arc::new(Mutex::new(None));
        let mobile_worker = mobile.clone();
        let runtime = Arc::new(Mutex::new(None));
        let runtime_worker = runtime.clone();
        let thread = thread::Builder::new()
            .name("summit-node".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker(
                        rx,
                        state_worker.clone(),
                        mobile_worker.clone(),
                        runtime_worker.clone(),
                    )
                }));
                if result.is_err() {
                    status(
                        &state_worker,
                        serde_json::json!({"state":"failed","error":"native worker panicked"}),
                    );
                }
                *mobile_worker.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *runtime_worker.lock().unwrap_or_else(|e| e.into_inner()) = None;
            })
            .map_err(|_| "could not spawn native worker")?;
        self.generation = Some(Generation {
            id,
            cancel,
            status: state,
            mobile,
            runtime,
            thread,
        });
        Ok(id)
    }
    fn cancel(&self, id: i64) -> bool {
        self.generation
            .as_ref()
            .filter(|g| g.id == id)
            .map(|g| {
                g.cancel.send_replace(true);
            })
            .is_some()
    }
    fn poll(&self, id: i64) -> Option<String> {
        self.generation
            .as_ref()
            .filter(|g| g.id == id)
            .map(|g| g.status.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
    /// Clone of the current generation's mobile control handle and the
    /// tokio runtime handle to drive it with. `Err` means the generation ID
    /// is unknown or stale; `Ok(None, _)` means the node hasn't reached the
    /// "running" mobile-ready state yet (or wasn't started with mobile_api).
    fn mobile_control(
        &self,
        id: i64,
    ) -> Result<(Option<MobileControl>, Option<tokio::runtime::Handle>), &'static str> {
        let generation = self
            .generation
            .as_ref()
            .filter(|g| g.id == id)
            .ok_or("unknown generation")?;
        let control = generation
            .mobile
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let handle = generation
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Ok((control, handle))
    }
}
fn run(
    opts: Options,
    mut cancel: watch::Receiver<bool>,
    state: Arc<Mutex<String>>,
    mobile_slot: Arc<Mutex<Option<MobileControl>>>,
    runtime_slot: Arc<Mutex<Option<tokio::runtime::Handle>>>,
) {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => {
            status(
                &state,
                serde_json::json!({"state":"failed","error":"runtime creation failed"}),
            );
            return;
        }
    };
    *runtime_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(rt.handle().clone());
    rt.block_on(async move {
        let startup = async {
            anyhow::ensure!(opts.index != 0 && libsummit::net::if_index(&opts.interface)? == opts.index, "interface index mismatch");
            anyhow::ensure!([&opts.identity, &opts.trust, &opts.cache, &opts.receive].iter().all(|p| p.is_absolute()), "paths must be absolute");
            let mobile = MobileApi::bind().await?;
            let mut config = SummitConfig::default();
            config.identity.keypair_path = opts.identity;
            config.services.file_transfer_settings.storage_path = opts.receive;
            let node = Node::start(NodeOptions { interface: opts.interface, expected_interface_index: Some(opts.index), config, cache_root: opts.cache, trust_path: opts.trust, mobile_api: Some(mobile) }).await?;
            Ok::<_, anyhow::Error>(node)
        };
        let result = tokio::select! { biased; _ = cancel.changed() => None, result = startup => Some(result) };
        match result {
            None => status(&state, serde_json::json!({"state":"stopped"})),
            Some(Err(_)) => status(&state, serde_json::json!({"state":"failed","error":"node startup failed"})),
            Some(Ok(node)) => {
                if *cancel.borrow() { drop(node); status(&state, serde_json::json!({"state":"stopped"})); return; }
                *mobile_slot.lock().unwrap_or_else(|e| e.into_inner()) = node.mobile_control();
                status(&state, serde_json::json!({"state":"running"}));
                let stop = node.shutdown_handle();
                let running = node.run();
                tokio::pin!(running);
                let outcome = tokio::select! { biased; _ = cancel.changed() => { stop.shutdown(); running.await }, result = &mut running => result };
                *mobile_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if *cancel.borrow() { status(&state, serde_json::json!({"state":"stopped"})); }
                else { let _ = outcome; status(&state, serde_json::json!({"state":"failed","error":"node exited unexpectedly"})); }
            }
        }
    });
}

/// Dispatch a mobile-control operation for `id`. Returns the JSON result
/// string (success or an application-level `{"error": "..."}`), or an
/// `Err` message meant to surface as `IllegalStateException` for stale
/// generations, unavailable channels, or a channel that already closed.
fn dispatch_mobile<F, Fut>(id: i64, op: F) -> Result<String, &'static str>
where
    F: FnOnce(MobileControl) -> Fut,
    Fut: std::future::Future<Output = Result<serde_json::Value, summit_api::MobileControlError>>,
{
    let (control, handle) = owner()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .mobile_control(id)?;
    let control = control.ok_or("mobile control unavailable")?;
    let handle = handle.ok_or("mobile control unavailable")?;
    match handle.block_on(op(control)) {
        Ok(value) => Ok(value.to_string()),
        Err(summit_api::MobileControlError::Closed) => Err("mobile control unavailable"),
        Err(e) => Ok(serde_json::json!({ "error": e.to_string() }).to_string()),
    }
}

// JNI's JNIEnv is a pointer to the standard function table. These indices are
// specified by JNI and kept here to avoid a platform-specific binding generator.
#[cfg(any(test, target_os = "android"))]
type JniEnv = *mut *const *const std::ffi::c_void;

/// Read entry `index` of the JNIEnv function table. `*env` is the table
/// pointer; `add` must step in whole function-pointer slots, not bytes.
#[cfg(any(test, target_os = "android"))]
unsafe fn jni_table_entry<T: Copy>(env: JniEnv, index: usize) -> T {
    let slot: *const std::ffi::c_void = (*env).add(index).read();
    std::mem::transmute_copy(&slot)
}

#[cfg(target_os = "android")]
mod jni_bridge {
    use super::*;
    use std::ffi::{c_char, c_void, CString};
    type Env = JniEnv;
    type Object = *mut c_void;
    unsafe fn entry<T: Copy>(env: Env, index: usize) -> T {
        jni_table_entry(env, index)
    }
    unsafe fn string(env: Env, value: Object) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let len: unsafe extern "system" fn(Env, Object) -> i32 = entry(env, 164);
        let get: unsafe extern "system" fn(Env, Object, *mut u8) -> *const u16 = entry(env, 165);
        let release: unsafe extern "system" fn(Env, Object, *const u16) = entry(env, 166);
        let length = len(env, value) as usize;
        let ptr = get(env, value, std::ptr::null_mut());
        if ptr.is_null() {
            return None;
        }
        let result = String::from_utf16(std::slice::from_raw_parts(ptr, length)).ok();
        release(env, value, ptr);
        result
    }

    unsafe fn throw(env: Env, message: &str) {
        let find: unsafe extern "system" fn(Env, *const c_char) -> Object = entry(env, 6);
        let throw_new: unsafe extern "system" fn(Env, Object, *const c_char) -> i32 =
            entry(env, 14);
        let class = find(env, c"java/lang/IllegalStateException".as_ptr());
        if !class.is_null() {
            let msg = CString::new(message).unwrap();
            throw_new(env, class, msg.as_ptr());
        }
    }
    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_start(
        env: Env,
        _: Object,
        interface: Object,
        index: i32,
        identity: Object,
        trust: Object,
        cache: Object,
        receive: Object,
    ) -> i64 {
        let parsed = (|| {
            Some(Options {
                interface: string(env, interface)?,
                index: u32::try_from(index).ok()?,
                identity: string(env, identity)?.into(),
                trust: string(env, trust)?.into(),
                cache: string(env, cache)?.into(),
                receive: string(env, receive)?.into(),
            })
        })();
        match parsed {
            Some(opts) => match owner()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .start(move |rx, state, mobile, runtime| run(opts, rx, state, mobile, runtime))
            {
                Ok(id) => id,
                Err(e) => {
                    throw(env, e);
                    0
                }
            },
            None => {
                throw(env, "invalid native arguments");
                0
            }
        }
    }
    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_cancel(
        env: Env,
        _: Object,
        id: i64,
    ) {
        if !owner().lock().unwrap_or_else(|e| e.into_inner()).cancel(id) {
            throw(env, "unknown generation");
        }
    }
    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_poll(
        env: Env,
        _: Object,
        id: i64,
    ) -> Object {
        match owner().lock().unwrap_or_else(|e| e.into_inner()).poll(id) {
            Some(s) => {
                let new: unsafe extern "system" fn(Env, *const c_char) -> Object = entry(env, 167);
                new(env, CString::new(s).unwrap().as_ptr())
            }
            None => {
                throw(env, "unknown generation");
                std::ptr::null_mut()
            }
        }
    }
    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_stopAndJoin(
        env: Env,
        _: Object,
        id: i64,
    ) {
        let mut owner = owner().lock().unwrap_or_else(|e| e.into_inner());
        if !owner.cancel(id) {
            throw(env, "unknown generation");
            return;
        }
        let generation = owner.generation.take().unwrap();
        if generation.thread.join().is_err() {
            throw(env, "native worker join failed");
        }
    }

    fn mobile_result(env: Env, result: Result<String, &'static str>) -> Object {
        match result {
            Ok(s) => {
                let new: unsafe extern "system" fn(Env, *const c_char) -> Object =
                    unsafe { entry(env, 167) };
                unsafe { new(env, CString::new(s).unwrap().as_ptr()) }
            }
            Err(e) => {
                unsafe { throw(env, e) };
                std::ptr::null_mut()
            }
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_listPeers(
        env: Env,
        _: Object,
        generation: i64,
    ) -> Object {
        let result = dispatch_mobile(
            generation,
            |control| async move { control.list_peers().await },
        );
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_status(
        env: Env,
        _: Object,
        generation: i64,
    ) -> Object {
        let result = dispatch_mobile(generation, |control| async move { control.status().await });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_trustList(
        env: Env,
        _: Object,
        generation: i64,
    ) -> Object {
        let result = dispatch_mobile(
            generation,
            |control| async move { control.trust_list().await },
        );
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_trustPending(
        env: Env,
        _: Object,
        generation: i64,
    ) -> Object {
        let result = dispatch_mobile(generation, |control| async move {
            control.trust_pending().await
        });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_files(
        env: Env,
        _: Object,
        generation: i64,
    ) -> Object {
        let result = dispatch_mobile(generation, |control| async move { control.files().await });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_messages(
        env: Env,
        _: Object,
        generation: i64,
        peer: Object,
    ) -> Object {
        let Some(peer) = string(env, peer) else {
            throw(env, "invalid native arguments");
            return std::ptr::null_mut();
        };
        let result = dispatch_mobile(generation, |control| async move {
            control.messages(&peer).await
        });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_trustPeer(
        env: Env,
        _: Object,
        generation: i64,
        key: Object,
    ) -> Object {
        let Some(key) = string(env, key) else {
            throw(env, "invalid native arguments");
            return std::ptr::null_mut();
        };
        let result = dispatch_mobile(generation, |control| async move {
            control.trust_peer(&key).await
        });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_blockPeer(
        env: Env,
        _: Object,
        generation: i64,
        key: Object,
    ) -> Object {
        let Some(key) = string(env, key) else {
            throw(env, "invalid native arguments");
            return std::ptr::null_mut();
        };
        let result = dispatch_mobile(generation, |control| async move {
            control.block_peer(&key).await
        });
        mobile_result(env, result)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_org_summit_mobile_NativeBridge_sendMessage(
        env: Env,
        _: Object,
        generation: i64,
        to: Object,
        text: Object,
    ) -> Object {
        let (Some(to), Some(text)) = (string(env, to), string(env, text)) else {
            throw(env, "invalid native arguments");
            return std::ptr::null_mut();
        };
        let result = dispatch_mobile(generation, |control| async move {
            control.send_message(&to, &text).await
        });
        mobile_result(env, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    // Regression: on the Galaxy S21, NativeBridge.start segfaulted at fault
    // address 0xa4 because the table lookup advanced 164 *bytes* from the
    // first (NULL) slot instead of 164 slots into the table.
    #[test]
    fn jni_table_entry_reads_whole_slots() {
        let table: Vec<*const std::ffi::c_void> = (0..240usize)
            .map(|i| {
                if i < 4 {
                    std::ptr::null()
                } else {
                    (i * 16) as *const _
                }
            })
            .collect();
        let mut table_ptr: *const *const std::ffi::c_void = table.as_ptr();
        let env: JniEnv = &mut table_ptr;
        for index in [6usize, 14, 164, 165, 166, 167] {
            let got: *const std::ffi::c_void = unsafe { jni_table_entry(env, index) };
            assert_eq!(got as usize, index * 16, "slot {index}");
        }
    }
    #[test]
    fn generation_cancel_join_and_restart() {
        let mut owner = Owner::default();
        let (ready, waiting) = mpsc::channel();
        let id = owner
            .start(move |mut cancel, state, _mobile, _runtime| {
                ready.send(()).unwrap();
                while !*cancel.borrow_and_update() {
                    std::thread::yield_now();
                }
                status(&state, serde_json::json!({"state":"stopped"}));
            })
            .unwrap();
        waiting.recv().unwrap();
        assert!(owner.start(|_, _, _, _| {}).is_err());
        assert!(!owner.cancel(id + 1));
        assert!(owner.cancel(id));
        let generation = owner.generation.take().unwrap();
        generation.thread.join().unwrap();
        assert_eq!(owner.start(|_, _, _, _| {}).unwrap(), id + 1);
        owner.generation.take().unwrap().thread.join().unwrap();
    }
    #[test]
    fn panic_is_reported_and_stale_ids_rejected() {
        let mut owner = Owner::default();
        let id = owner.start(|_, _, _, _| panic!("worker crash")).unwrap();
        while !owner.generation.as_ref().unwrap().thread.is_finished() {
            std::thread::yield_now();
        }
        assert!(owner.poll(id).unwrap().contains("failed"));
        assert!(owner.poll(id + 1).is_none());
        owner.generation.take().unwrap().thread.join().unwrap();
    }
    #[test]
    fn invalid_start_never_reports_running() {
        let mut owner = Owner::default();
        let opts = Options {
            interface: "no-such-interface".into(),
            index: 1,
            identity: "/tmp/id".into(),
            trust: "/tmp/trust".into(),
            cache: "/tmp/cache".into(),
            receive: "/tmp/receive".into(),
        };
        let id = owner
            .start(move |rx, state, mobile, runtime| run(opts, rx, state, mobile, runtime))
            .unwrap();
        while !owner.generation.as_ref().unwrap().thread.is_finished() {
            std::thread::yield_now();
        }
        assert!(owner.poll(id).unwrap().contains("failed"));
        owner.generation.take().unwrap().thread.join().unwrap();
    }
    #[test]
    fn stale_generation_rejected_after_stop_and_restart() {
        let mut owner = Owner::default();
        let (ready, waiting) = mpsc::channel();
        let id = owner
            .start(move |mut cancel, state, _mobile, _runtime| {
                ready.send(()).unwrap();
                while !*cancel.borrow_and_update() {
                    std::thread::yield_now();
                }
                status(&state, serde_json::json!({"state":"stopped"}));
            })
            .unwrap();
        waiting.recv().unwrap();

        // Mobile control is never populated by this synthetic worker, so
        // dispatching against the live, correct generation should report
        // "unavailable" rather than "unknown" (it exists, just isn't ready).
        assert!(owner.mobile_control(id).unwrap().0.is_none());

        assert!(owner.cancel(id));
        let generation = owner.generation.take().unwrap();
        generation.thread.join().unwrap();

        // Restart: a new generation gets a new id, and the old (stale) id
        // must now be rejected outright as unknown.
        let new_id = owner.start(|_, _, _, _| {}).unwrap();
        assert_ne!(new_id, id);
        assert!(matches!(
            owner.mobile_control(id),
            Err("unknown generation")
        ));
        assert!(owner.mobile_control(new_id).is_ok());
        owner.generation.take().unwrap().thread.join().unwrap();
    }
}
