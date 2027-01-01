use asterune_engine::AndroidApp;
use asterune_engine::remote::{self, EditKey, Typed};
use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};

pub fn install(app: &AndroidApp) {
    // SAFETY: the glue hands out the process's JavaVM, valid for its life.
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) }) else {
        tracing::warn!("No Java VM; on-screen keyboard unavailable");
        return;
    };
    let activity = app.activity_as_ptr() as usize;
    remote::on_keyboard(move |shown| {
        let Ok(mut env) = vm.attach_current_thread() else {
            return;
        };
        // SAFETY: see above; wrapping does not take ownership of the ref.
        let activity = unsafe { JObject::from_raw(activity as jni::sys::jobject) };
        if env
            .call_method(
                &activity,
                "setKeyboardShown",
                "(Z)V",
                &[JValue::Bool(u8::from(shown))],
            )
            .is_err()
        {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
    });
}

fn text(env: &mut JNIEnv, value: &JString) -> Option<String> {
    env.get_string(value).ok().map(Into::into)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_GameActivity_nativeKeyboardHeight(
    _env: JNIEnv,
    _activity: JObject,
    pixels: jni::sys::jint,
) {
    remote::set_keyboard_height(pixels.max(0) as u32);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_GameActivity_nativeCompose(
    mut env: JNIEnv,
    _activity: JObject,
    composing: JString,
) {
    if let Some(composing) = text(&mut env, &composing) {
        remote::type_text(Typed::Composing(composing));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_GameActivity_nativeCommit(
    mut env: JNIEnv,
    _activity: JObject,
    committed: JString,
) {
    if let Some(committed) = text(&mut env, &committed) {
        remote::type_text(Typed::Commit(committed));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_GameActivity_nativeKey(
    _env: JNIEnv,
    _activity: JObject,
    code: jni::sys::jint,
) {
    let key = match code {
        67 => EditKey::Backspace,
        112 => EditKey::Delete,
        66 => EditKey::Enter,
        _ => return,
    };
    remote::type_text(Typed::Key(key));
}
