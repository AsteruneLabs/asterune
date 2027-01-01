use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use asterune_bridge::peer::{Client, ClientConfig};
use asterune_bridge::wire::{BEACON_PORT, DeviceInfo};
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jstring};

static CLIENT: Mutex<Option<Arc<Client>>> = Mutex::new(None);

fn client() -> Option<Arc<Client>> {
    CLIENT.lock().ok().and_then(|slot| slot.clone())
}

fn text(env: &mut JNIEnv, value: &JString) -> Option<String> {
    env.get_string(value).ok().map(Into::into)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_BridgeNative_start(
    mut env: JNIEnv,
    _class: JClass,
    files: JString,
    device: JString,
) -> jboolean {
    let (Some(files), Some(device)) = (text(&mut env, &files), text(&mut env, &device)) else {
        return 0;
    };
    let Ok(device) = serde_json::from_str::<DeviceInfo>(&device) else {
        return 0;
    };
    let Ok(mut slot) = CLIENT.lock() else {
        return 0;
    };
    if slot.is_some() {
        return 1;
    }
    match Client::start(ClientConfig {
        files: PathBuf::from(files),
        device,
        discover: true,
        beacon_port: BEACON_PORT,
    }) {
        Ok(client) => {
            *slot = Some(Arc::new(client));
            1
        }
        Err(_) => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_BridgeNative_command(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
) -> jboolean {
    let Some(json) = text(&mut env, &json) else {
        return 0;
    };
    let accepted = client().is_some_and(|client| client.command_json(&json).is_ok());
    jboolean::from(accepted)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_BridgeNative_nextEvent(
    env: JNIEnv,
    _class: JClass,
    timeout_ms: jint,
) -> jstring {
    let Some(client) = client() else {
        return std::ptr::null_mut();
    };
    let event = client.next_event(Duration::from_millis(timeout_ms.max(0) as u64));
    let Some(event) = event else {
        return std::ptr::null_mut();
    };
    let json = serde_json::to_string(&event).unwrap_or_default();
    env.new_string(json)
        .map(|value| value.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_asterune_bridge_BridgeNative_stop(_env: JNIEnv, _class: JClass) {
    let client = CLIENT.lock().ok().and_then(|mut slot| slot.take());
    drop(client);
}
