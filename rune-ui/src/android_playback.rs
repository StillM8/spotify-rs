//! Android notification commands target the audio worker, never the window event loop.
use crate::local_audio::{AudioSnapshot, Command};
use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JObject, JValue},
    sys::{jboolean, jint, jlong},
};
use std::{
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};

static HOST: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
static OWNER: Mutex<Option<(u64, Sender<Command>)>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
static VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn install(vm: JavaVM, application: GlobalRef) {
    let _ = HOST.set((vm, application));
}

pub fn visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

pub struct Session(u64);

impl Session {
    pub fn register(commands: Sender<Command>) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let prior = OWNER.lock().unwrap().replace((id, commands));
        if let Some((_, prior)) = prior {
            let _ = prior.send(Command::Retire);
        }
        Self(id)
    }

    pub fn begin(&self) -> bool {
        if !OWNER
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(id, _)| *id == self.0)
        {
            return false;
        }
        invoke(|env, app| {
            env.call_method(app, "startPlayback", "(J)Z", &[JValue::Long(self.0 as i64)])?
                .z()
        })
        .unwrap_or(false)
    }

    pub fn sync(&self, state: &AudioSnapshot, position_changed: bool) {
        if !position_changed {
            return;
        }
        let mode = if state.playing {
            1
        } else if state.seekable && !state.loading {
            2
        } else {
            0
        };
        let title = if state.display_title.is_empty() {
            "Sillypee"
        } else {
            &state.display_title
        };
        let _ = invoke(|env, app| {
            let text = env.new_string(title)?;
            env.call_method(
                app,
                "syncPlayback",
                "(JILjava/lang/String;JJZF)V",
                &[
                    JValue::Long(self.0 as i64),
                    JValue::Int(mode),
                    JValue::Object(text.as_ref()),
                    JValue::Long(millis(state.position)),
                    JValue::Long(state.duration.map_or(-1, millis)),
                    JValue::Bool(state.seekable as jboolean),
                    JValue::Float(state.playback_rate.as_f32()),
                ],
            )?
            .v()
        });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut current = OWNER.lock().unwrap();
        if current.as_ref().is_some_and(|(id, _)| *id == self.0) {
            *current = None;
        }
        drop(current);
        self.sync(&AudioSnapshot::default(), true);
    }
}

fn millis(value: Duration) -> jlong {
    value.as_millis().min(i64::MAX as u128) as i64
}
fn invoke<T>(f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> jni::errors::Result<T>) -> Option<T> {
    let (vm, app) = HOST.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    let result = f(&mut env, app.as_obj());
    if result.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result.ok()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_stillm8_runemusic_preview_RuneMusicApplication_playbackCommand(
    _env: JNIEnv<'_>,
    _instance: JObject<'_>,
    owner: jlong,
    action: jint,
    position: jlong,
) {
    let command = match action {
        1 => Command::SetPlaying(true),
        2 => Command::SetPlaying(false),
        3 => Command::Stop,
        4 if position >= 0 => Command::SeekCurrent(Duration::from_millis(position as u64)),
        _ => return,
    };
    if let Some((_, sender)) = OWNER
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(id, _)| *id == owner as u64)
    {
        let _ = sender.send(command);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_stillm8_runemusic_preview_RuneMusicApplication_setPlaybackVisible(
    _env: JNIEnv<'_>,
    _instance: JObject<'_>,
    visible: jboolean,
) {
    let visible = visible == jni::sys::JNI_TRUE;
    let was_visible = VISIBLE.swap(visible, Ordering::Relaxed);
    // A suspended app does not schedule alarms or hold a new wake lock.
    // Verify the elapsed deadline when the existing window returns.
    if visible && !was_visible && let Some((_, worker)) = OWNER.lock().unwrap().as_ref() {
        let _ = worker.send(Command::RefreshSleepTimer);
    }
}
