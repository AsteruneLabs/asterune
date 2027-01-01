use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

#[wasm_bindgen(module = "/src/web/frame.js")]
extern "C" {
    pub fn given(name: &str) -> Option<String>;
    #[wasm_bindgen(js_name = hearLines)]
    fn hear_lines(hear: &Closure<dyn Fn(String)>);
    #[wasm_bindgen(js_name = tellAround)]
    fn tell_around(message: &JsValue);
    pub(crate) fn drawn();
}

fn tell(name: &str, value: &str) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &name.into(), &value.into());
    tell_around(&message);
}

pub fn join() {
    if let Some(number) = given("run").and_then(|number| number.parse().ok()) {
        asterune_platform::be_process(number);
    }
    asterune_log::page::send_pipe_to(|line| tell("line", line));
    let hear = Closure::<dyn Fn(String)>::new(|line: String| {
        if let Some(prefix) = crate::log_pipe() {
            crate::profiler::control::receive(prefix, &line);
        }
    });
    hear_lines(&hear);
    hear.forget();
    tell("ready", "");
}

pub fn over(failure: Option<&str>) {
    tell("over", failure.unwrap_or_default());
}
