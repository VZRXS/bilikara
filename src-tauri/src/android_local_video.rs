// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Android's documents behind the runtime's `LocalSource`. The Kotlin side asks
//! the system; this file only carries names, numbers and one descriptor over.
use bilikara_runtime::native_host::{
    LocalVideos, Picked, Selection,
    local_source::{self, Cancel, Document, Failure, LocalSource, Opened, Root},
};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JClass, JLongArray, JObject, JString, JValue},
    sys::{jboolean, jlong, jstring},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    ops::ControlFlow,
    os::fd::FromRawFd,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
use tauri::Manager;

/// The words of `LocalVideoFailure` that a call from here can end with.
const FAILURES: [(&str, Failure); 7] = [
    ("cancelled", Failure::Cancelled),
    ("offline", Failure::Offline),
    ("permission_lost", Failure::PermissionLost),
    ("unseekable", Failure::Unseekable),
    ("not_downloaded", Failure::NotDownloaded),
    ("missing", Failure::Missing),
    ("read", Failure::Read),
];

fn failure(code: &str) -> Failure {
    FAILURES
        .iter()
        .find(|(name, _)| *name == code)
        .map_or(Failure::Read, |(_, failure)| *failure)
}

#[derive(Deserialize)]
struct Row {
    #[serde(default)]
    token: Option<String>,
    id: String,
    identity: String,
    name: String,
    directory: bool,
    size: Option<u64>,
    modified_ms: Option<i64>,
    issue: Option<String>,
}

impl From<Row> for Document {
    fn from(row: Row) -> Self {
        Self {
            id: row.id,
            identity: row.identity,
            name: row.name,
            directory: row.directory,
            size: row.size,
            modified_ms: row.modified_ms,
            issue: row.issue.as_deref().map(failure),
        }
    }
}

fn row(text: &str) -> Result<Document, Failure> {
    let value: Value = serde_json::from_str(text).map_err(|_| Failure::Read)?;
    if let Some(code) = value["failure"].as_str() {
        return Err(failure(code));
    }
    serde_json::from_value::<Row>(value)
        .map(Into::into)
        .map_err(|_| Failure::Read)
}

/// Calls that wait inside the system, and how to end them from outside.
#[derive(Default)]
struct Waiting {
    calls: Mutex<Vec<(jlong, Cancel)>>,
    changed: Condvar,
}

struct AndroidVideos {
    vm: JavaVM,
    class: GlobalRef,
    next: AtomicI64,
    waiting: Arc<Waiting>,
}

/// One numbered call. Its number leaves both sides when it ends.
struct Call<'a> {
    source: &'a AndroidVideos,
    id: jlong,
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        let mut calls = self
            .source
            .waiting
            .calls
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        calls.retain(|(id, _)| *id != self.id);
        drop(calls);
        self.source.signal("done", self.id);
    }
}

type JniResult<T> = jni::errors::Result<T>;

impl AndroidVideos {
    fn class(&self) -> &JClass<'_> {
        self.class.as_obj().into()
    }

    /// One frame per call: a reader thread stays attached for a whole scan.
    fn jni<T>(&self, run: impl FnOnce(&mut JNIEnv, &JClass) -> JniResult<T>) -> Result<T, Failure> {
        let mut env = self.vm.attach_current_thread().map_err(|_| Failure::Read)?;
        let class = self.class();
        let result = env.with_local_frame(16, |env| run(env, class));
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result.map_err(|_| Failure::Read)
    }

    fn signal(&self, method: &str, id: jlong) {
        let _ = self.jni(|env, class| {
            env.call_static_method(class, method, "(J)V", &[JValue::Long(id)])
                .map(drop)
        });
    }

    fn begin(&self, cancel: &Cancel) -> Result<Call<'_>, Failure> {
        if cancel.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.waiting
            .calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((id, cancel.clone()));
        self.waiting.changed.notify_one();
        Ok(Call { source: self, id })
    }

    fn text(&self, method: &str, id: jlong, args: &[&str]) -> Result<String, Failure> {
        self.jni(|env, class| {
            let words = args
                .iter()
                .map(|text| env.new_string(text))
                .collect::<JniResult<Vec<_>>>()?;
            let mut values = vec![JValue::Long(id)];
            values.extend(words.iter().map(|word| JValue::Object(word)));
            let signature = match args.len() {
                1 => "(JLjava/lang/String;)Ljava/lang/String;",
                _ => "(JLjava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            };
            let text = env
                .call_static_method(class, method, signature, &values)?
                .l()?;
            let text: String = env.get_string(&JString::from(text))?.into();
            Ok(text)
        })
    }

    fn page(&self, listing: &GlobalRef) -> Result<String, Failure> {
        self.jni(|env, class| {
            let text = env
                .call_static_method(
                    class,
                    "next",
                    "(Ljava/lang/Object;)Ljava/lang/String;",
                    &[JValue::Object(listing.as_obj())],
                )?
                .l()?;
            let text: String = env.get_string(&JString::from(text))?.into();
            Ok(text)
        })
    }

    /// Ends system calls whose reader was given up. Sleeps while there is none.
    fn watch(source: Arc<Self>) {
        let waiting = source.waiting.clone();
        loop {
            let mut calls = waiting.calls.lock().unwrap_or_else(|p| p.into_inner());
            while calls.is_empty() {
                calls = waiting
                    .changed
                    .wait(calls)
                    .unwrap_or_else(|p| p.into_inner());
            }
            let mut ended = Vec::new();
            calls.retain(|(id, cancel)| {
                let end = cancel.load(Ordering::Acquire);
                if end {
                    ended.push(*id);
                }
                !end
            });
            // Under the lock: a call that ends now says `done` afterwards, and
            // its signal does not stay behind.
            for id in ended {
                source.signal("cancel", id);
            }
            drop(calls);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

struct Listing<'a>(&'a AndroidVideos, GlobalRef);
impl Drop for Listing<'_> {
    fn drop(&mut self) {
        let _ = self.0.jni(|env, class| {
            env.call_static_method(
                class,
                "close",
                "(Ljava/lang/Object;)V",
                &[JValue::Object(self.1.as_obj())],
            )
            .map(drop)
        });
    }
}

impl LocalSource for AndroidVideos {
    fn persist(&self, token: &str) -> Result<(), Failure> {
        let retained = self.jni(|env, class| {
            let token = env.new_string(token)?;
            env.call_static_method(
                class,
                "persist",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&token)],
            )?
            .z()
        })?;
        retained.then_some(()).ok_or(Failure::PermissionLost)
    }

    fn root(&self, token: &str, cancel: &Cancel) -> Result<Root, Failure> {
        let call = self.begin(cancel)?;
        Ok(Root {
            document: row(&self.text("root", call.id, &[token])?)?,
            renewed: None,
        })
    }

    fn children(
        &self,
        token: &str,
        directory: &str,
        cancel: &Cancel,
        visit: &mut dyn FnMut(Document) -> ControlFlow<()>,
    ) -> Result<(), Failure> {
        let call = self.begin(cancel)?;
        let opened = self.jni(|env, class| {
            let (token, directory) = (env.new_string(token)?, env.new_string(directory)?);
            let answer = env
                .call_static_method(
                    class,
                    "children",
                    "(JLjava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
                    &[
                        JValue::Long(call.id),
                        JValue::Object(&token),
                        JValue::Object(&directory),
                    ],
                )?
                .l()?;
            Ok(if env.is_instance_of(&answer, "java/lang/String")? {
                let code: String = env.get_string(&JString::from(answer))?.into();
                Err(failure(&code))
            } else {
                Ok(env.new_global_ref(answer)?)
            })
        })??;
        let listing = Listing(self, opened);
        loop {
            let page = self.page(&listing.1)?;
            if page.is_empty() {
                return Ok(());
            }
            if !page.starts_with('[') {
                return Err(failure(&page));
            }
            let rows: Vec<Row> = serde_json::from_str(&page).map_err(|_| Failure::Read)?;
            for row in rows {
                if visit(row.into()).is_break() {
                    return Ok(());
                }
            }
            if cancel.load(Ordering::Acquire) {
                return Err(Failure::Cancelled);
            }
        }
    }

    fn stat(&self, token: &str, document: &str, cancel: &Cancel) -> Result<Document, Failure> {
        let call = self.begin(cancel)?;
        row(&self.text("stat", call.id, &[token, document])?)
    }

    fn open(&self, token: &str, document: &str, cancel: &Cancel) -> Result<Opened, Failure> {
        let call = self.begin(cancel)?;
        let answer = self.jni(|env, class| {
            let (token, document) = (env.new_string(token)?, env.new_string(document)?);
            let numbers = env
                .call_static_method(
                    class,
                    "open",
                    "(JLjava/lang/String;Ljava/lang/String;)Ljava/lang/Object;",
                    &[
                        JValue::Long(call.id),
                        JValue::Object(&token),
                        JValue::Object(&document),
                    ],
                )?
                .l()?;
            if env.is_instance_of(&numbers, "java/lang/String")? {
                let code: String = env.get_string(&JString::from(numbers))?.into();
                return Ok(Err(failure(&code)));
            }
            let numbers = JLongArray::from(numbers);
            // The first number owns a descriptor. Take it before anything can fail.
            let mut first = [0; 1];
            env.get_long_array_region(&numbers, 0, &mut first)?;
            let Some(fd) = i32::try_from(first[0]).ok().filter(|fd| *fd >= 0) else {
                return Ok(Err(Failure::Read));
            };
            // SAFETY: Kotlin detached this descriptor for this call alone.
            let file = unsafe { File::from_raw_fd(fd) };
            let mut rest = [0; 2];
            env.get_long_array_region(&numbers, 1, &mut rest)?;
            Ok(Ok((file, rest)))
        })?;
        let (file, [offset, length]) = answer?;
        Ok(Opened {
            file,
            offset: u64::try_from(offset).map_err(|_| Failure::Unseekable)?,
            // AssetFileDescriptor.UNKNOWN_LENGTH is negative.
            length: u64::try_from(length).ok(),
            lease: None,
        })
    }

    fn retain(&self, tokens: &[String]) {
        let _ = self.jni(|env, class| {
            let array =
                env.new_object_array(tokens.len() as i32, "java/lang/String", JObject::null())?;
            for (index, token) in tokens.iter().enumerate() {
                let token = env.new_string(token)?;
                env.set_object_array_element(&array, index as i32, &token)?;
                env.delete_local_ref(token)?;
            }
            env.call_static_method(
                class,
                "retain",
                "([Ljava/lang/String;)V",
                &[JValue::Object(&array)],
            )
            .map(drop)
        });
    }
}

/// Optional: without it the Host starts and offers no local videos.
pub(crate) fn initialize(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let _ = window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _| {
            let result = (|| -> JniResult<AndroidVideos> {
                let activity_class = env.get_object_class(activity)?;
                let loader = env
                    .call_method(
                        activity_class,
                        "getClassLoader",
                        "()Ljava/lang/ClassLoader;",
                        &[],
                    )?
                    .l()?;
                let name = env.new_string("com.bilikara.app.HostLocalVideoSource")?;
                let class = env
                    .call_method(
                        loader,
                        "loadClass",
                        "(Ljava/lang/String;)Ljava/lang/Class;",
                        &[JValue::Object(&name)],
                    )?
                    .l()?;
                let class = JClass::from(class);
                env.call_static_method(
                    &class,
                    "initialize",
                    "(Landroid/app/Activity;)V",
                    &[JValue::Object(activity)],
                )?;
                Ok(AndroidVideos {
                    vm: env.get_java_vm()?,
                    class: env.new_global_ref(class)?,
                    next: AtomicI64::new(1),
                    waiting: Arc::default(),
                })
            })();
            if result.is_err() {
                let _ = env.exception_clear();
            }
            let _ = sender.send(result.ok());
        });
    });
    let Ok(Some(source)) = receiver.recv_timeout(Duration::from_secs(5)) else {
        return;
    };
    let source = Arc::new(source);
    let watched = source.clone();
    if std::thread::Builder::new()
        .name("local-video-cancel".into())
        .spawn(move || AndroidVideos::watch(watched))
        .is_ok()
    {
        local_source::configure(source);
    }
}

static VIDEOS: RwLock<Option<LocalVideos>> = RwLock::new(None);

pub(crate) fn attach(videos: LocalVideos) {
    *VIDEOS.write().unwrap_or_else(|p| p.into_inner()) = Some(videos);
}

/// Before the Host is there, the default handle still keeps the foreground.
fn videos() -> LocalVideos {
    VIDEOS
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .unwrap_or_default()
}

fn answer(env: &JNIEnv, run: impl FnOnce() -> Result<Value, &'static str>) -> jstring {
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or(Err("unavailable"));
    let value = match result {
        Ok(data) => json!({"ok":true,"data":data}),
        Err(code) => json!({"ok":false,"code":code}),
    };
    env.new_string(value.to_string())
        .map_or(std::ptr::null_mut(), JString::into_raw)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalVideoSource_nativePick(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    tree: jboolean,
    picked: JString<'_>,
) -> jstring {
    let picked = env.get_string(&picked).map(String::from);
    answer(&env, || {
        let mut row: Row = serde_json::from_str(&picked.map_err(|_| "invalid_file")?)
            .map_err(|_| "invalid_file")?;
        if row.directory != (tree != 0) {
            return Err("invalid_file");
        }
        let kind = if tree != 0 {
            Selection::Tree
        } else {
            Selection::Files
        };
        videos().offer(
            kind,
            Picked {
                token: row.token.take().ok_or("invalid_file")?,
                document: row.into(),
            },
        )
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalVideoSource_nativeRetireOffers(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    let _ = std::panic::catch_unwind(|| videos().retire_offers());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalVideoSource_nativeSettle(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    let _ = std::panic::catch_unwind(|| videos().settle());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalVideoSource_nativeForeground(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    on: jboolean,
) {
    let _ = std::panic::catch_unwind(|| videos().foreground(on != 0));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_bilikara_app_HostLocalVideoSource_nativeOriginal(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    identity: JString<'_>,
) -> jboolean {
    let known = env
        .get_string(&identity)
        .map(String::from)
        .is_ok_and(|identity| {
            std::panic::catch_unwind(|| videos().original(&identity)).unwrap_or(true)
        });
    jboolean::from(known)
}
