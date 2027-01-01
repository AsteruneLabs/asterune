use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(module = "/src/render/gfx/page_pipelines.js")]
extern "C" {
    #[wasm_bindgen(js_name = compilePipelinesAside)]
    pub fn compile_aside();
    #[wasm_bindgen(js_name = pipelinesAsked)]
    pub fn asked() -> u32;
    #[wasm_bindgen(js_name = pipelinesCompiled)]
    pub fn compiled() -> u32;
    #[wasm_bindgen(js_name = pipelinesReady)]
    pub fn ready(count: u32) -> bool;
}
