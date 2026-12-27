// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! JNI bridge to HostCastCompositor (composited cast, L2 external video).
//! Retains only the packaged class and the JVM; each stream is a Kotlin
//! session id that Drop closes. The Runtime chooses the components and bounds
//! every wait; this file only carries its calls and their results.
use bilikara_runtime::cast_compositor::{
    self, CodecCandidate, CodecSide, Failure, FailureKind, Overlay, Request, Unit,
    frame::{Copies, Copy, Frame, Track},
    select::{Candidates, CodecPlatform, CodecStream, Poll, Selecting},
    telemetry::StreamFacts,
    wire,
};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JClass, JLongArray, JObject, JString, JValue},
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager;

struct Bridge {
    vm: JavaVM,
    class: GlobalRef,
}
impl Bridge {
    fn call<T>(
        &self,
        action: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>) -> jni::errors::Result<T>,
    ) -> Result<T, String> {
        let mut env = self
            .vm
            .attach_current_thread()
            .map_err(|_| "compositor thread attach failed".to_owned())?;
        let class: &JClass<'_> = self.class.as_obj().into();
        let result = env.with_local_frame(16, |env| action(env, class));
        result.map_err(|error| describe(&mut env, error))
    }
}

/// A Java exception's message, or the JNI error; clears the exception.
fn describe(env: &mut JNIEnv<'_>, error: jni::errors::Error) -> String {
    let Ok(throwable) = env.exception_occurred() else {
        return error.to_string();
    };
    if throwable.is_null() {
        return error.to_string();
    }
    let _ = env.exception_clear();
    env.call_method(&throwable, "toString", "()Ljava/lang/String;", &[])
        .and_then(|value| value.l())
        .and_then(|value| env.get_string(&JString::from(value)).map(String::from))
        .unwrap_or_else(|_| error.to_string())
        .chars()
        .take(300)
        .collect()
}

struct AndroidCompositor {
    bridge: Arc<Bridge>,
    /// The track of the latest request, for the facts of its stream.
    input: Mutex<Option<Track>>,
}
pub(super) fn ints<'a>(env: &mut JNIEnv<'a>, values: &[i32]) -> jni::errors::Result<JObject<'a>> {
    let array = env.new_int_array(values.len() as i32)?;
    env.set_int_array_region(&array, 0, values)?;
    Ok(array.into())
}
fn media_path(request: &Request) -> Result<String, Failure> {
    match &request.video {
        Some(video) => video.to_str().map(str::to_owned).ok_or_else(|| {
            Failure::new(
                FailureKind::Source,
                CodecSide::Decoder,
                "non-UTF-8 media path",
            )
        }),
        None => Ok(String::new()),
    }
}
impl CodecPlatform for AndroidCompositor {
    fn name(&self) -> &'static str {
        "android_mediacodec"
    }
    fn hardware(&self) -> Option<cast_compositor::Hardware> {
        let text = self.bridge.call(|env, class| {
            let value = env
                .call_static_method(class, "hardware", "()Ljava/lang/String;", &[])?
                .l()?;
            env.get_string(&JString::from(value)).map(String::from)
        });
        wire::hardware(&text.ok()?)
    }
    fn candidates(&self, request: &Request) -> Result<Candidates, Failure> {
        let path = media_path(request)?;
        let text = self
            .bridge
            .call(|env, class| {
                let path = env.new_string(&path)?;
                let value = env
                    .call_static_method(
                        class,
                        "candidates",
                        "(Ljava/lang/String;IIIIII)Ljava/lang/String;",
                        &[
                            JValue::Object(&path),
                            JValue::Int(request.source.code()),
                            JValue::Int(request.width as i32),
                            JValue::Int(request.height as i32),
                            JValue::Int(request.fps.0 as i32),
                            JValue::Int(request.fps.1 as i32),
                            JValue::Int(request.bit_rate as i32),
                        ],
                    )?
                    .l()?;
                env.get_string(&JString::from(value)).map(String::from)
            })
            .map_err(|text| Failure::parse(&text))?;
        let (list, input) = wire::candidates(&text)?;
        *self.input.lock().unwrap_or_else(|e| e.into_inner()) = input;
        Ok(list)
    }
    fn start(
        &self,
        request: &Request,
        decoder: Option<&CodecCandidate>,
        encoder: &CodecCandidate,
        board: i64,
    ) -> Result<Box<dyn CodecStream>, Failure> {
        let path = media_path(request)?;
        let id = self
            .bridge
            .call(|env, class| {
                let path = env.new_string(&path)?;
                let decoder = env.new_string(decoder.map_or("", |codec| &codec.name))?;
                let encoder = env.new_string(&encoder.name)?;
                env.call_static_method(
                    class,
                    "open",
                    "(Ljava/lang/String;IJJIIIIILjava/lang/String;Ljava/lang/String;J)J",
                    &[
                        JValue::Object(&path),
                        JValue::Int(request.source.code()),
                        JValue::Long(request.start_us),
                        JValue::Long(request.end_us),
                        JValue::Int(request.width as i32),
                        JValue::Int(request.height as i32),
                        JValue::Int(request.fps.0 as i32),
                        JValue::Int(request.fps.1 as i32),
                        JValue::Int(request.bit_rate as i32),
                        JValue::Object(&decoder),
                        JValue::Object(&encoder),
                        JValue::Long(board),
                    ],
                )?
                .j()
            })
            .map_err(|text| Failure::parse(&text))?;
        Ok(Box::new(AndroidStream {
            bridge: self.bridge.clone(),
            id,
            input: self
                .input
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .filter(|_| decoder.is_some())
                .map(|track| Track {
                    frame: Frame {
                        generation: request.generation,
                        ..track.frame
                    },
                    ..track
                }),
            // Upright: the surface transform applied the track's rotation.
            output: Track {
                frame: Frame {
                    generation: request.generation,
                    ..Frame::whole(request.width, request.height)
                },
                fps_milli: Some(request.fps.0 * 1000 / request.fps.1),
            },
            copies: Copies::default(),
        }))
    }
}

struct AndroidStream {
    bridge: Arc<Bridge>,
    id: i64,
    input: Option<Track>,
    output: Track,
    /// Made by this bridge, on top of what the pipeline reports.
    copies: Copies,
}
impl CodecStream for AndroidStream {
    fn poll(&mut self, wait: Duration) -> Result<Poll, Failure> {
        let packed = self
            .bridge
            .call(|env, class| {
                let value = env
                    .call_static_method(
                        class,
                        "next",
                        "(JI)[B",
                        &[JValue::Long(self.id), JValue::Int(wait.as_millis() as i32)],
                    )?
                    .l()?;
                if value.is_null() {
                    return Ok(None);
                }
                env.convert_byte_array(JByteArray::from(value)).map(Some)
            })
            .map_err(|text| Failure::parse(&text))?;
        let Some(packed) = packed else {
            return Ok(Poll::Pending);
        };
        if packed.len() < 17 {
            return Err(Failure::new(
                FailureKind::Backend,
                CodecSide::Pipeline,
                "short compositor unit",
            ));
        }
        let flags = packed[0];
        if flags & 2 != 0 {
            return Ok(Poll::Ended);
        }
        if flags & 4 != 0 {
            return Ok(Poll::OverlayFailed {
                whole: flags & 8 != 0,
            });
        }
        let time = |at: usize| i64::from_be_bytes(packed[at..at + 8].try_into().unwrap());
        // Out of the Java array, then without its header.
        self.copies
            .add(Copy::Encoded, 2, 2 * packed.len() as u64 - 17);
        Ok(Poll::Unit(Unit {
            data: packed[17..].to_vec(),
            key: flags & 1 != 0,
            pts_us: time(1),
            dts_us: time(9),
        }))
    }
    fn set_overlay(&mut self, overlay: Overlay<'_>) -> Result<(), String> {
        let patch = wire::Patch::new(&overlay, self.output.frame.width);
        self.copies = self.copies.plus(patch.copies(overlay.countdown));
        self.bridge.call(|env, class| {
            let rects = ints(env, &patch.rects)?;
            let pixels = JObject::from(env.byte_array_from_slice(&patch.pixels)?);
            let visible = ints(env, &patch.visible)?;
            let (times, band, bands) = match overlay.countdown {
                Some(card) => {
                    let area = card.area;
                    let sides = [area.x, area.y, area.width, area.height].map(|side| side as i32);
                    let bands = env.byte_array_from_slice(&card.bands)?;
                    let times = (card.next_us, card.step_us);
                    (times, ints(env, &sides)?, JObject::from(bands))
                }
                None => ((0, 0), JObject::null(), JObject::null()),
            };
            env.call_static_method(
                class,
                "setOverlay",
                "(J[I[B[IJJ[I[B)V",
                &[
                    JValue::Long(self.id),
                    JValue::Object(&rects),
                    JValue::Object(&pixels),
                    JValue::Object(&visible),
                    JValue::Long(times.0),
                    JValue::Long(times.1),
                    JValue::Object(&band),
                    JValue::Object(&bands),
                ],
            )?
            .v()
        })
    }
    fn recall_overlay(&mut self) -> Result<bool, String> {
        self.bridge.call(|env, class| {
            env.call_static_method(class, "recallOverlay", "(J)Z", &[JValue::Long(self.id)])?
                .z()
        })
    }
    fn facts(&mut self) -> StreamFacts {
        let values = self.bridge.call(|env, class| {
            let value = env
                .call_static_method(class, "facts", "(J)[J", &[JValue::Long(self.id)])?
                .l()?;
            let array = JLongArray::from(value);
            let mut values = vec![0; env.get_array_length(&array)? as usize];
            env.get_long_array_region(&array, 0, &mut values)?;
            Ok(values)
        });
        values.map_or_else(
            |_| StreamFacts::default(),
            |values| {
                let (input, output) = (self.input.clone(), self.output.clone());
                wire::facts(&values, input, output, self.copies)
            },
        )
    }
}
impl Drop for AndroidStream {
    fn drop(&mut self) {
        let released = self.bridge.call(|env, class| {
            env.call_static_method(class, "close", "(J)Z", &[JValue::Long(self.id)])?
                .z()
        });
        if released != Ok(true) {
            eprintln!("cast_compositor_release_incomplete");
        }
    }
}

/// Installs the MediaCodec compositor. Optional: without it the companion
/// has no H.264 encoder on Android, and composited casts fall back to L1.
pub(super) fn initialize(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        eprintln!("cast_compositor_unavailable");
        return;
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let posted = window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _| {
            let result = (|| -> jni::errors::Result<Bridge> {
                // App classes resolve only through the Activity's class loader.
                let activity_class = env.get_object_class(activity)?;
                let loader = env
                    .call_method(
                        activity_class,
                        "getClassLoader",
                        "()Ljava/lang/ClassLoader;",
                        &[],
                    )?
                    .l()?;
                let name = env.new_string("com.bilikara.app.HostCastCompositor")?;
                let class = env
                    .call_method(
                        loader,
                        "loadClass",
                        "(Ljava/lang/String;)Ljava/lang/Class;",
                        &[JValue::Object(&name)],
                    )?
                    .l()?;
                Ok(Bridge {
                    vm: env.get_java_vm()?,
                    class: env.new_global_ref(JClass::from(class))?,
                })
            })();
            if result.is_err() {
                let _ = env.exception_clear();
            }
            let _ = sender.send(result.ok());
        });
    });
    if posted.is_err() {
        eprintln!("cast_compositor_unavailable");
        return;
    }
    match receiver.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Some(bridge)) => {
            let platform = AndroidCompositor {
                bridge: Arc::new(bridge),
                input: Mutex::default(),
            };
            if cast_compositor::install(Arc::new(Selecting::new(platform))).is_err() {
                eprintln!("cast_compositor_already_installed");
            } else {
                eprintln!("cast_compositor_ready android_mediacodec");
            }
        }
        _ => eprintln!("cast_compositor_unavailable"),
    }
}
