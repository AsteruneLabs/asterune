use std::cell::RefCell;

use asterune_game_core::blobs::BlobHash;
use asterune_game_protocol::BlobId;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

#[wasm_bindgen(module = "/src/web/received.js")]
extern "C" {
    async fn find(name: &str) -> JsValue;
    #[wasm_bindgen(js_name = keep)]
    fn keep_bytes(name: &str, bytes: &[u8]);
}

thread_local! {
    static ANSWERS: RefCell<Vec<(BlobId, Option<Vec<u8>>)>> = const { RefCell::new(Vec::new()) };
}

fn name((kind, hash): BlobId) -> String {
    format!("{}.{kind}", BlobHash(hash))
}

pub(crate) fn look_for(blobs: Vec<BlobId>) {
    super::spawn(async move {
        let looking = blobs.into_iter().map(async |blob| {
            let found = find(&name(blob)).await;
            let bytes = found
                .dyn_ref::<js_sys::Uint8Array>()
                .map(js_sys::Uint8Array::to_vec)
                .filter(|bytes| BlobHash::of(bytes).0 == blob.1);
            ANSWERS.with_borrow_mut(|answers| answers.push((blob, bytes)));
        });
        super::every(looking).await;
    });
}

pub(crate) fn answers() -> Vec<(BlobId, Option<Vec<u8>>)> {
    ANSWERS.take()
}

pub(crate) fn keep(blob: BlobId, bytes: &[u8]) {
    keep_bytes(&name(blob), bytes);
}
